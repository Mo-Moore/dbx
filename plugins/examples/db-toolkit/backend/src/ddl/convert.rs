use super::dialect::Dialect;
use super::emit;
use super::ir::{
    ColumnIR, ConvertOptions, ConvertResult, ConvertWarning, ConvertedTableSql, TableIR, TargetColumnSpec,
    TargetTableSpec,
};
use super::mapping::{lookup_mapped_type, type_needs_length_params};
use super::rules::{
    append_length_params, is_portable_default, is_special_template, resolve_special_template, strip_type_params,
};

pub fn convert_tables(tables: &[TableIR], options: &ConvertOptions) -> ConvertResult {
    let mut all_warnings = Vec::new();
    let mut converted = Vec::new();
    let mut sql_parts = Vec::new();
    let mut source_sql_parts = Vec::new();
    let source_emit_options = ConvertOptions {
        source_dialect: options.source_dialect,
        target_dialect: options.source_dialect,
        length_policy: options.length_policy,
        target_charset: options.target_charset.clone(),
        include_comments: options.include_comments,
        quote_identifiers: options.quote_identifiers,
        target_schema: None,
    };

    for table in tables {
        let source_spec = source_table_spec(table, options);
        let source_statements = emit::emit_table(&source_spec, &source_emit_options);
        source_sql_parts.extend(source_statements);

        let (spec, mut warnings) = convert_table(table, options);
        let statements = emit::emit_table(&spec, options);
        let target_name = match (&spec.schema, options.quote_identifiers) {
            (Some(schema), _) => format!("{schema}.{}", spec.name),
            (None, _) => spec.name.clone(),
        };
        sql_parts.extend(statements.iter().cloned());
        all_warnings.append(&mut warnings);
        converted.push(ConvertedTableSql {
            source_table: table.name.clone(),
            target_table: target_name,
            statements,
            warnings: Vec::new(),
        });
    }

    // Attach per-table warnings back onto table entries for UI convenience.
    for warning in &all_warnings {
        if let Some(table_name) = &warning.table {
            if let Some(entry) = converted.iter_mut().find(|t| t.source_table == *table_name) {
                entry.warnings.push(warning.clone());
            }
        }
    }

    ConvertResult {
        sql: sql_parts.join("\n"),
        source_sql: source_sql_parts.join("\n"),
        tables: converted,
        warnings: all_warnings,
    }
}

/// Build a target spec that preserves source types / schema (no TypeMapping).
fn source_table_spec(table: &TableIR, options: &ConvertOptions) -> TargetTableSpec {
    TargetTableSpec {
        name: table.name.clone(),
        schema: table.schema.clone().filter(|s| !s.trim().is_empty()),
        comment: if options.include_comments {
            table.comment.clone()
        } else {
            None
        },
        columns: table
            .columns
            .iter()
            .map(|column| TargetColumnSpec {
                name: column.name.clone(),
                data_type: column.data_type.clone(),
                nullable: column.nullable,
                default_value: column.default_value.clone(),
                comment: if options.include_comments {
                    column.comment.clone()
                } else {
                    None
                },
                primary_key: column.primary_key,
            })
            .collect(),
    }
}

pub fn convert_table(table: &TableIR, options: &ConvertOptions) -> (TargetTableSpec, Vec<ConvertWarning>) {
    let mut warnings = Vec::new();
    let mut columns = Vec::with_capacity(table.columns.len());
    for column in &table.columns {
        columns.push(convert_column(table, column, options, &mut warnings));
    }
    let schema = options
        .target_schema
        .clone()
        .or_else(|| table.schema.clone())
        .filter(|s| !s.trim().is_empty());
    (
        TargetTableSpec {
            name: table.name.clone(),
            schema,
            comment: if options.include_comments {
                table.comment.clone()
            } else {
                None
            },
            columns,
        },
        warnings,
    )
}

fn convert_column(
    table: &TableIR,
    column: &ColumnIR,
    options: &ConvertOptions,
    warnings: &mut Vec<ConvertWarning>,
) -> TargetColumnSpec {
    let base = strip_type_params(&column.data_type);
    let mapped = lookup_mapped_type(options.source_dialect, options.target_dialect, &base);

    let data_type = match mapped {
        Some(raw) if is_special_template(raw) => resolve_special_template(
            raw,
            column,
            options.target_dialect,
            options.length_policy,
            &options.target_charset,
            warnings,
            &table.name,
        ),
        Some(raw) => {
            let with_params = if type_needs_length_params(options.target_dialect, raw) || needs_params_hint(raw) {
                append_length_params(raw, column, options.target_dialect, options.length_policy)
            } else if raw.contains('(') {
                append_length_params(raw, column, options.target_dialect, options.length_policy)
            } else {
                raw.to_string()
            };
            with_params
        }
        None => {
            warnings.push(ConvertWarning {
                code: "unmapped_type".into(),
                message: format!(
                    "unmapped type `{base}` for {} → {}; using {}",
                    options.source_dialect.display_name(),
                    options.target_dialect.display_name(),
                    options.target_dialect.fallback_text_type()
                ),
                table: Some(table.name.clone()),
                column: Some(column.name.clone()),
            });
            options.target_dialect.fallback_text_type().to_string()
        }
    };

    let default_value = column.default_value.as_ref().and_then(|value| {
        if is_portable_default(value) {
            Some(value.clone())
        } else {
            warnings.push(ConvertWarning {
                code: "default_dropped".into(),
                message: format!("non-portable default dropped: {value}"),
                table: Some(table.name.clone()),
                column: Some(column.name.clone()),
            });
            None
        }
    });

    TargetColumnSpec {
        name: column.name.clone(),
        data_type,
        nullable: column.nullable,
        default_value,
        comment: if options.include_comments {
            column.comment.clone()
        } else {
            None
        },
        primary_key: column.primary_key,
    }
}

fn needs_params_hint(mapped: &str) -> bool {
    let base = mapped.split('(').next().unwrap_or(mapped).trim().to_ascii_lowercase();
    matches!(
        base.as_str(),
        "char"
            | "nchar"
            | "varchar"
            | "nvarchar"
            | "varchar2"
            | "nvarchar2"
            | "decimal"
            | "numeric"
            | "number"
            | "dec"
    ) && !mapped.contains('(')
}

/// Convert a single column type string for tests / tooling.
pub fn convert_type_only(
    source: Dialect,
    target: Dialect,
    data_type: &str,
    length: Option<i64>,
    precision: Option<i32>,
    scale: Option<i32>,
    policy: super::dialect::LengthPolicy,
    charset: &str,
) -> (String, Vec<ConvertWarning>) {
    let table = TableIR {
        name: "t".into(),
        schema: None,
        comment: None,
        columns: vec![ColumnIR {
            name: "c".into(),
            data_type: data_type.into(),
            character_maximum_length: length,
            numeric_precision: precision,
            numeric_scale: scale,
            nullable: true,
            default_value: None,
            comment: None,
            primary_key: false,
        }],
    };
    let options = ConvertOptions {
        source_dialect: source,
        target_dialect: target,
        length_policy: policy,
        target_charset: charset.into(),
        include_comments: false,
        quote_identifiers: true,
        target_schema: None,
    };
    let (spec, warnings) = convert_table(&table, &options);
    (spec.columns[0].data_type.clone(), warnings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ddl::dialect::LengthPolicy;

    #[test]
    fn mysql_varchar_to_oracle_char_policy() {
        let (ty, warnings) = convert_type_only(
            Dialect::Mysql,
            Dialect::Oracle,
            "varchar",
            Some(100),
            None,
            None,
            LengthPolicy::Char,
            "utf8",
        );
        assert_eq!(ty, "VARCHAR2(100 CHAR)");
        assert!(warnings.is_empty());
    }

    #[test]
    fn mysql_varchar_to_oracle_byte_coefficient_promotes() {
        let (ty, warnings) = convert_type_only(
            Dialect::Mysql,
            Dialect::Oracle,
            "varchar",
            Some(2000),
            None,
            None,
            LengthPolicy::ByteCoefficient,
            "utf8",
        );
        assert_eq!(ty, "CLOB");
        assert!(warnings.iter().any(|w| w.code == "length_promoted"));
    }

    #[test]
    fn mysql_bigint_to_oracle() {
        let (ty, _) = convert_type_only(
            Dialect::Mysql,
            Dialect::Oracle,
            "bigint",
            None,
            None,
            None,
            LengthPolicy::Char,
            "utf8",
        );
        assert_eq!(ty, "NUMBER(20,0)");
    }

    #[test]
    fn mysql_datetime_to_oracle_keeps_timestamp_precision() {
        let (ty, warnings) = convert_type_only(
            Dialect::Mysql,
            Dialect::Oracle,
            "datetime",
            None,
            None,
            None,
            LengthPolicy::Char,
            "utf8",
        );
        assert_eq!(ty, "TIMESTAMP(6)");
        assert!(!ty.contains("CHAR"));
        assert!(warnings.is_empty());
    }

    #[test]
    fn unmapped_type_falls_back_with_warning() {
        let (ty, warnings) = convert_type_only(
            Dialect::Mysql,
            Dialect::Oracle,
            "geometry",
            None,
            None,
            None,
            LengthPolicy::Char,
            "utf8",
        );
        assert_eq!(ty, "CLOB");
        assert!(warnings.iter().any(|w| w.code == "unmapped_type" || w.code.contains("unmap")));
    }

    #[test]
    fn emit_includes_pk_and_comment() {
        let table = TableIR {
            name: "airag_app".into(),
            schema: Some("gd_ebdat".into()),
            comment: Some("app".into()),
            columns: vec![
                ColumnIR {
                    name: "id".into(),
                    data_type: "varchar(36)".into(),
                    character_maximum_length: Some(36),
                    numeric_precision: None,
                    numeric_scale: None,
                    nullable: false,
                    default_value: None,
                    comment: Some("pk".into()),
                    primary_key: true,
                },
                ColumnIR {
                    name: "name".into(),
                    data_type: "varchar(100)".into(),
                    character_maximum_length: Some(100),
                    numeric_precision: None,
                    numeric_scale: None,
                    nullable: true,
                    default_value: None,
                    comment: Some("name".into()),
                    primary_key: false,
                },
            ],
        };
        let options = ConvertOptions {
            source_dialect: Dialect::Mysql,
            target_dialect: Dialect::Oracle,
            length_policy: LengthPolicy::Char,
            target_charset: "utf8".into(),
            include_comments: true,
            quote_identifiers: true,
            target_schema: Some("ARISK".into()),
        };
        let result = convert_tables(&[table], &options);
        let sql = result.sql.to_ascii_uppercase();
        assert!(sql.contains("CREATE TABLE"));
        assert!(sql.contains("PRIMARY KEY"));
        assert!(sql.contains("COMMENT ON"));
        assert!(sql.contains("VARCHAR2(36 CHAR)"));
        let source = result.source_sql.to_ascii_uppercase();
        assert!(source.contains("CREATE TABLE"));
        assert!(source.contains("VARCHAR(36)") || source.contains("`ID`"));
        assert!(!source.contains("VARCHAR2"));
    }

}
