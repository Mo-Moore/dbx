use super::dialect::{Dialect, LengthPolicy};
use super::ir::{ColumnIR, ConvertWarning};

/// Special DataAssets template tokens that need runtime length resolution.
pub fn is_special_template(mapped: &str) -> bool {
    mapped.contains("N*")
        || mapped.contains('/')
        || mapped.contains("编码系数")
        || mapped.contains("系数转换")
}

pub fn charset_coefficient(charset: &str) -> i64 {
    let lower = charset.to_ascii_lowercase();
    if lower.contains("gbk") || lower.contains("gb2312") {
        2
    } else {
        // utf8 / utf8mb4 / default
        3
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

/// Resolve templates such as `VARCHAR2(N*编码系数)/CLOB` under the chosen length policy.
pub fn resolve_special_template(
    mapped: &str,
    column: &ColumnIR,
    target: Dialect,
    policy: LengthPolicy,
    target_charset: &str,
    warnings: &mut Vec<ConvertWarning>,
    table: &str,
) -> String {
    let upper = mapped.to_ascii_uppercase();
    let is_char = upper.starts_with("CHAR");
    let promotes_to_clob = upper.contains("/CLOB");
    let promotes_to_text = upper.contains("/TEXT");

    let source_len = source_string_length(column).unwrap_or(255);
    let (length, unit_suffix) = match policy {
        LengthPolicy::Char if target.is_oracle_family() => {
            let base = if upper.contains("VARCHAR2") {
                "VARCHAR2"
            } else if upper.contains("NVARCHAR2") {
                "NVARCHAR2"
            } else if upper.contains("VARCHAR") {
                "VARCHAR"
            } else if is_char {
                "CHAR"
            } else {
                "VARCHAR2"
            };
            let limit = if is_char { 2000 } else { 4000 };
            if source_len > limit && (promotes_to_clob || promotes_to_text) {
                warnings.push(ConvertWarning {
                    code: "length_promoted".into(),
                    message: format!(
                        "length {source_len} exceeds {limit}; promoted to {}",
                        if promotes_to_clob { "CLOB" } else { "TEXT" }
                    ),
                    table: Some(table.into()),
                    column: Some(column.name.clone()),
                });
                return if promotes_to_clob {
                    "CLOB".into()
                } else {
                    target.fallback_text_type().into()
                };
            }
            return format!("{base}({source_len} CHAR)");
        }
        LengthPolicy::Char => {
            let base = mapped_base_without_template(mapped);
            if promotes_to_clob && source_len > 4000 {
                return "CLOB".into();
            }
            if promotes_to_text && source_len > 8000 {
                return target.fallback_text_type().into();
            }
            return format!("{base}({source_len})");
        }
        LengthPolicy::ByteCoefficient => {
            let coeff = charset_coefficient(target_charset);
            let expanded = source_len.saturating_mul(coeff);
            let limit = if is_char { 2000 } else { 4000 };
            if expanded > limit && (promotes_to_clob || promotes_to_text) {
                warnings.push(ConvertWarning {
                    code: "length_promoted".into(),
                    message: format!(
                        "length {source_len}×{coeff}={expanded} exceeds {limit}; promoted to {}",
                        if promotes_to_clob { "CLOB" } else { "TEXT" }
                    ),
                    table: Some(table.into()),
                    column: Some(column.name.clone()),
                });
                return if promotes_to_clob {
                    "CLOB".into()
                } else {
                    target.fallback_text_type().into()
                };
            }
            (expanded, "")
        }
    };

    let base = mapped_base_without_template(mapped);
    if unit_suffix.is_empty() {
        format!("{base}({length})")
    } else {
        format!("{base}({length}{unit_suffix})")
    }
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
    policy: LengthPolicy,
) -> String {
    if mapped_type.contains('(') {
        // Already parameterized in the mapping (e.g. NUMBER(20,0)).
        if policy == LengthPolicy::Char && target.is_oracle_family() {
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
            if policy == LengthPolicy::Char && target.is_oracle_family() {
                return format!("{mapped_type}({len} CHAR)");
            }
            return format!("{mapped_type}({len})");
        }
        if policy == LengthPolicy::Char && target.is_oracle_family() {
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
    if inner.contains(',') || inner.to_ascii_uppercase().contains("CHAR") || inner.to_ascii_uppercase().contains("BYTE")
    {
        return mapped_type.to_string();
    }
    if !inner.bytes().all(|b| b.is_ascii_digit()) {
        return mapped_type.to_string();
    }
    format!("{}({} CHAR){}", &mapped_type[..start], inner, &mapped_type[end + 1..])
}

pub fn is_portable_default(default_value: &str) -> bool {
    let trimmed = default_value.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("nextval(")
        || lower.contains("currval(")
        || lower.contains("sequence")
        || lower.contains("identity")
        || lower.contains("auto_increment")
        || lower.contains("newid(")
        || lower.contains("guid")
        || lower.contains("uuid_generate")
        || lower.contains("sys_guid")
    {
        return false;
    }
    true
}
