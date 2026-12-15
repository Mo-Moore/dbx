use super::dialect::{Dialect, LengthPolicy};
use super::ir::{ColumnIR, ConvertWarning};

/// Special DataAssets template tokens that need runtime length resolution.
pub fn is_special_template(mapped: &str) -> bool {
    mapped.contains("N*")
        || mapped.contains('/')
        || mapped.contains("编码系数")
        || mapped.contains("系数转换")
}

/// Drop empty / SQL-null placeholder comments (MCP often serializes NULL as `"NULL"`).
pub fn meaningful_comment(value: Option<&str>) -> Option<String> {
    value.and_then(|raw| {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("null") {
            None
        } else {
            Some(trimmed.to_string())
        }
    })
}

/// Target-charset coefficient for DataAssets `编码系数` templates (GBK×2 / UTF8×3).
pub fn charset_coefficient(charset: &str) -> i64 {
    let lower = charset.to_ascii_lowercase();
    if lower.contains("gbk") || lower.contains("gb2312") {
        2
    } else {
        // utf8 / utf8mb4 / default
        3
    }
}

/// Source→target pair coefficient for DataAssets `系数转换` templates.
pub fn pair_coefficient(source_charset: &str, target_charset: &str) -> f64 {
    let src = source_charset.to_ascii_lowercase();
    let tgt = target_charset.to_ascii_lowercase();
    if (src.contains("gbk") || src.contains("gb2312")) && tgt.contains("utf8") {
        1.5
    } else {
        1.0
    }
}

fn source_string_length(column: &ColumnIR) -> Option<i64> {
    if let Some(length) = column.character_maximum_length.filter(|v| *v > 0) {
        return Some(length);
    }
    parse_length_from_type(&column.data_type)
}

fn parse_length_from_type(data_type: &str) -> Option<i64> {
    let start = data_type.find('(')?;
    let end = data_type[start + 1..].find(')')? + start + 1;
    let inner = data_type[start + 1..end].trim();
    let first = inner.split(',').next()?.trim();
    let digits: String = first.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok().filter(|v| *v > 0)
}

fn template_needs_encoding_coeff(mapped: &str) -> bool {
    mapped.contains("编码系数")
}

fn template_needs_pair_coeff(mapped: &str) -> bool {
    mapped.contains("系数转换")
}

fn scale_length_for_template(
    mapped: &str,
    source_len: i64,
    source_charset: &str,
    target_charset: &str,
    warnings: &mut Vec<ConvertWarning>,
    table: &str,
    column: &str,
) -> i64 {
    if template_needs_encoding_coeff(mapped) {
        let coeff = charset_coefficient(target_charset);
        let expanded = source_len.saturating_mul(coeff);
        if expanded != source_len {
            warnings.push(ConvertWarning {
                code: "length_scaled".into(),
                message: format!("length {source_len}×{coeff}={expanded} (编码系数 / {target_charset})"),
                table: Some(table.into()),
                column: Some(column.into()),
            });
        }
        return expanded;
    }
    if template_needs_pair_coeff(mapped) {
        let coeff = pair_coefficient(source_charset, target_charset);
        let expanded = ((source_len as f64) * coeff).floor() as i64;
        if (expanded - source_len).abs() > 0 {
            warnings.push(ConvertWarning {
                code: "length_scaled".into(),
                message: format!(
                    "length {source_len}×{coeff}={expanded} (系数转换 / {source_charset}→{target_charset})"
                ),
                table: Some(table.into()),
                column: Some(column.into()),
            });
        }
        return expanded.max(1);
    }
    source_len
}

fn oracle_string_base(mapped: &str) -> &'static str {
    let upper = mapped.to_ascii_uppercase();
    if upper.contains("NVARCHAR2") {
        "NVARCHAR2"
    } else if upper.contains("VARCHAR2") {
        "VARCHAR2"
    } else if upper.contains("VARCHAR") {
        "VARCHAR"
    } else if upper.starts_with("NCHAR") || upper.contains("(NCHAR") {
        "NCHAR"
    } else if upper.starts_with("CHAR") || upper.contains("CHAR(N*") {
        "CHAR"
    } else {
        "VARCHAR2"
    }
}

fn is_fixed_char_template(mapped: &str) -> bool {
    let upper = mapped.to_ascii_uppercase();
    let base = mapped_base_without_template(mapped).to_ascii_uppercase();
    (base == "CHAR" || base == "NCHAR") && !upper.contains("VARCHAR")
}

/// Resolve templates such as `VARCHAR2(N*编码系数)/CLOB`.
///
/// CHAR is the main path (Oracle family emits `(n CHAR)`). Coefficient scaling
/// applies only when the TypeMapping template contains `编码系数` / `系数转换`
/// (DataAssets semantics). `policy` is accepted for API compatibility but ignored.
pub fn resolve_special_template(
    mapped: &str,
    column: &ColumnIR,
    target: Dialect,
    _policy: LengthPolicy,
    target_charset: &str,
    source_charset: &str,
    warnings: &mut Vec<ConvertWarning>,
    table: &str,
) -> String {
    let promotes_to_clob = mapped.to_ascii_uppercase().contains("/CLOB");
    let promotes_to_text = mapped.to_ascii_uppercase().contains("/TEXT");
    let fixed_char = is_fixed_char_template(mapped);

    let (source_len, defaulted) = match source_string_length(column) {
        Some(len) => (len, false),
        None => (255, true),
    };
    if defaulted {
        warnings.push(ConvertWarning {
            code: "length_defaulted".into(),
            message: "string length missing; defaulted to 255".into(),
            table: Some(table.into()),
            column: Some(column.name.clone()),
        });
    }

    let length = scale_length_for_template(
        mapped,
        source_len,
        source_charset,
        target_charset,
        warnings,
        table,
        &column.name,
    );

    let limit = if fixed_char { 2000 } else { 4000 };
    if length > limit && (promotes_to_clob || promotes_to_text) {
        warnings.push(ConvertWarning {
            code: "length_promoted".into(),
            message: format!(
                "length {length} exceeds {limit}; promoted to {}",
                if promotes_to_clob { "CLOB" } else { "TEXT" }
            ),
            table: Some(table.into()),
            column: Some(column.name.clone()),
        });
        return if promotes_to_clob {
            if target.is_oracle_family() || matches!(target, Dialect::Db2) {
                "CLOB".into()
            } else {
                target.fallback_text_type().into()
            }
        } else {
            target.fallback_text_type().into()
        };
    }

    if target.is_oracle_family() {
        let base = oracle_string_base(mapped);
        return format!("{base}({length} CHAR)");
    }

    let base = mapped_base_without_template(mapped);
    if promotes_to_clob && length > 4000 {
        return "CLOB".into();
    }
    if promotes_to_text && length > 8000 {
        return target.fallback_text_type().into();
    }
    format!("{base}({length})")
}

fn mapped_base_without_template(mapped: &str) -> String {
    let trimmed = mapped.split('/').next().unwrap_or(mapped).trim();
    let without_paren = trimmed.split('(').next().unwrap_or(trimmed).trim();
    without_paren.to_string()
}

pub fn strip_type_params(data_type: &str) -> String {
    let base = data_type.split('(').next().unwrap_or(data_type).trim();
    // Keep multi-word PG names before reducing.
    let normalized = match base.to_ascii_lowercase().as_str() {
        "character varying" => "VARCHAR".into(),
        "double precision" => "DOUBLE".into(),
        "timestamp without time zone" | "timestamp with time zone" => {
            if base.to_ascii_lowercase().contains("with time zone") {
                "TIMESTAMPTZ".into()
            } else {
                "TIMESTAMP".into()
            }
        }
        "bit varying" => "BIT".into(),
        other => other.to_ascii_uppercase(),
    };
    // Drop unsigned / zerofill noise for MySQL.
    normalized
        .split_whitespace()
        .next()
        .unwrap_or(&normalized)
        .to_string()
}

pub fn append_length_params(
    mapped_type: &str,
    column: &ColumnIR,
    target: Dialect,
    _policy: LengthPolicy,
    warnings: &mut Vec<ConvertWarning>,
    table: &str,
) -> String {
    if mapped_type.contains('(') {
        // Already parameterized in the mapping (e.g. NUMBER(20,0)).
        if target.is_oracle_family() {
            return pin_oracle_char_unit(mapped_type);
        }
        return mapped_type.to_string();
    }

    let lower = mapped_type.to_ascii_lowercase();
    let is_string = matches!(
        lower.as_str(),
        "char"
            | "nchar"
            | "varchar"
            | "nvarchar"
            | "varchar2"
            | "nvarchar2"
            | "character"
            | "character varying"
            | "bpchar"
    );
    let is_numeric = matches!(
        lower.as_str(),
        "decimal" | "numeric" | "number" | "dec" | "float"
    );

    if is_string {
        if let Some(len) = source_string_length(column) {
            if target.is_oracle_family() {
                return format!("{mapped_type}({len} CHAR)");
            }
            return format!("{mapped_type}({len})");
        }
        warnings.push(ConvertWarning {
            code: "length_defaulted".into(),
            message: "string length missing; defaulted to 255".into(),
            table: Some(table.into()),
            column: Some(column.name.clone()),
        });
        if target.is_oracle_family() {
            return format!("{mapped_type}(255 CHAR)");
        }
        return format!("{mapped_type}(255)");
    }

    if is_numeric {
        if let Some(precision) = column.numeric_precision.filter(|p| *p > 0) {
            let scale = column.numeric_scale.unwrap_or(0).max(0);
            return format!("{mapped_type}({precision},{scale})");
        }
        if let Some((p, s)) = parse_precision_scale(&column.data_type) {
            return format!("{mapped_type}({p},{s})");
        }
    }

    mapped_type.to_string()
}

fn parse_precision_scale(data_type: &str) -> Option<(i32, i32)> {
    let start = data_type.find('(')?;
    let end = data_type[start + 1..].find(')')? + start + 1;
    let inner = data_type[start + 1..end].trim();
    let mut parts = inner.split(',').map(str::trim);
    let precision = parts.next()?.parse().ok()?;
    let scale = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    Some((precision, scale))
}

fn is_oracle_character_type_base(mapped_type: &str) -> bool {
    let base = mapped_type
        .split('(')
        .next()
        .unwrap_or(mapped_type)
        .trim()
        .to_ascii_lowercase();
    matches!(
        base.as_str(),
        "char"
            | "nchar"
            | "varchar"
            | "nvarchar"
            | "varchar2"
            | "nvarchar2"
            | "character"
            | "character varying"
            | "bpchar"
    )
}

/// Pin Oracle length semantics to CHAR for string types only.
/// Must not rewrite precision types such as `TIMESTAMP(6)` → `TIMESTAMP(6 CHAR)`.
fn pin_oracle_char_unit(mapped_type: &str) -> String {
    if !is_oracle_character_type_base(mapped_type) {
        return mapped_type.to_string();
    }
    let Some(start) = mapped_type.find('(') else {
        return mapped_type.to_string();
    };
    let Some(end_rel) = mapped_type[start + 1..].find(')') else {
        return mapped_type.to_string();
    };
    let end = start + 1 + end_rel;
    let inner = mapped_type[start + 1..end].trim();
    if inner.contains(',')
        || inner.to_ascii_uppercase().contains("CHAR")
        || inner.to_ascii_uppercase().contains("BYTE")
    {
        return mapped_type.to_string();
    }
    if !inner.bytes().all(|b| b.is_ascii_digit()) {
        return mapped_type.to_string();
    }
    format!("{}({} CHAR){}", &mapped_type[..start], inner, &mapped_type[end + 1..])
}

fn is_non_portable_default(default_value: &str) -> bool {
    let lower = default_value.to_ascii_lowercase();
    lower.contains("nextval(")
        || lower.contains("currval(")
        || lower.contains("sequence")
        || lower.contains("identity")
        || lower.contains("auto_increment")
        || lower.contains("newid(")
        || lower.contains("guid")
        || lower.contains("uuid_generate")
        || lower.contains("sys_guid")
}

fn normalize_clock_default(default_value: &str) -> Option<&'static str> {
    let trimmed = default_value.trim();
    let lower = trimmed.to_ascii_lowercase();
    let bare = lower.trim_end_matches("()").trim();
    match bare {
        "sysdate" | "systimestamp" | "now" | "getdate" | "getutcdate" | "current_timestamp" | "current timestamp" => {
            Some("CURRENT_TIMESTAMP")
        }
        "current_date" | "current date" | "trunc(sysdate)" => Some("CURRENT_DATE"),
        "current_time" | "current time" => Some("CURRENT_TIME"),
        _ => None,
    }
}

/// Keep portable defaults; rewrite common clock functions to target-neutral forms.
pub fn rewrite_portable_default(default_value: &str) -> Option<String> {
    let trimmed = default_value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_non_portable_default(trimmed) {
        return None;
    }
    if let Some(clock) = normalize_clock_default(trimmed) {
        return Some(clock.to_string());
    }
    Some(trimmed.to_string())
}
