use super::dialect::Dialect;
use super::emit;
use super::ir::{
    ColumnIR, ConvertOptions, ConvertResult, ConvertWarning, ConvertedTableSql, TableIR, TargetColumnSpec,
    TargetTableSpec,
};
use super::mapping::{lookup_mapped_type, type_needs_length_params};
use super::rules::{
    append_length_params, is_special_template, meaningful_comment, resolve_special_template, rewrite_portable_default,
    strip_type_params,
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
        source_charset: options.source_charset.clone(),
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
            meaningful_comment(table.comment.as_deref())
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
                    meaningful_comment(column.comment.as_deref())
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
                meaningful_comment(table.comment.as_deref())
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
            &options.source_charset,
            warnings,
            &table.name,
        ),
        Some(raw) => {
            if type_needs_length_params(options.target_dialect, raw) || needs_params_hint(raw) || raw.contains('(')
            {
                append_length_params(
                    raw,
                    column,
                    options.target_dialect,
                    options.length_policy,
                    warnings,
                    &table.name,
                )
            } else {
                raw.to_string()
            }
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
        match rewrite_portable_default(value) {
            Some(rewritten) => Some(rewritten),
            None => {
                warnings.push(ConvertWarning {
                    code: "default_dropped".into(),
                    message: format!("non-portable default dropped: {value}"),
                    table: Some(table.name.clone()),
                    column: Some(column.name.clone()),
                });
                None
            }
        }
    });

    TargetColumnSpec {
        name: column.name.clone(),
        data_type,
        nullable: column.nullable,
        default_value,
        comment: if options.include_comments {
            meaningful_comment(column.comment.as_deref())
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
    convert_type_only_with_source_charset(source, target, data_type, length, precision, scale, policy, charset, charset)
}

pub fn convert_type_only_with_source_charset(
    source: Dialect,
    target: Dialect,
    data_type: &str,
    length: Option<i64>,
    precision: Option<i32>,
    scale: Option<i32>,
    policy: super::dialect::LengthPolicy,
    target_charset: &str,
    source_charset: &str,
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
        target_charset: target_charset.into(),
        source_charset: source_charset.into(),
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
    fn mysql_varchar_to_oracle_scales_encoding_coeff() {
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
        assert_eq!(ty, "VARCHAR2(300 CHAR)");
        assert!(warnings.iter().any(|w| w.code == "length_scaled"));
    }

    #[test]
    fn mysql_varchar_to_oracle_gbk_encoding_coeff() {
        let (ty, warnings) = convert_type_only(
            Dialect::Mysql,
            Dialect::Oracle,
            "varchar",
            Some(100),
            None,
            None,
            LengthPolicy::Char,
            "gbk",
        );
        assert_eq!(ty, "VARCHAR2(200 CHAR)");
        assert!(warnings.iter().any(|w| w.code == "length_scaled"));
    }

    #[test]
    fn mysql_varchar_to_oracle_promotes_when_scaled_over_limit() {
        let (ty, warnings) = convert_type_only(
            Dialect::Mysql,
            Dialect::Oracle,
            "varchar",
            Some(2000),
            None,
            None,
            LengthPolicy::Char,
            "utf8",
        );
        assert_eq!(ty, "CLOB");
        assert!(warnings.iter().any(|w| w.code == "length_promoted"));
    }

    #[test]
    fn mysql_varchar_to_postgres_does_not_scale() {
        let (ty, warnings) = convert_type_only(
            Dialect::Mysql,
            Dialect::Postgresql,
            "varchar",
            Some(100),
            None,
            None,
            LengthPolicy::Char,
            "utf8",
        );
        assert_eq!(ty, "CHARACTER VARYING(100)");
        assert!(!warnings.iter().any(|w| w.code == "length_scaled"));
    }

    #[test]
    fn oracle_pair_coeff_gbk_to_utf8() {
        let (ty, warnings) = convert_type_only_with_source_charset(
            Dialect::Oracle,
            Dialect::Oracle,
            "varchar2",
            Some(100),
            None,
            None,
            LengthPolicy::Char,
            "utf8",
            "gbk",
        );
        assert_eq!(ty, "VARCHAR2(150 CHAR)");
        assert!(warnings.iter().any(|w| w.code == "length_scaled"));
    }

    #[test]
    fn dameng_bigint_to_postgres() {
        let (ty, warnings) = convert_type_only(
            Dialect::Dm,
            Dialect::Postgresql,
            "bigint",
            None,
            None,
            None,
            LengthPolicy::Char,
            "utf8",
        );
        assert_eq!(ty, "BIGINT");
        assert!(!warnings.iter().any(|w| w.code == "unmapped_type"));
    }

    #[test]
    fn dameng_numeric_to_postgres() {
        let (ty, _) = convert_type_only(
            Dialect::Oracle,
            Dialect::Postgresql,
            "numeric",
            None,
            Some(18),
            Some(2),
            LengthPolicy::Char,
            "utf8",
        );
        assert_eq!(ty, "NUMERIC(18,2)");
    }

    #[test]
    fn mysql_numeric_to_postgres() {
        let (ty, warnings) = convert_type_only(
            Dialect::Mysql,
            Dialect::Postgresql,
            "numeric",
            None,
            Some(10),
            Some(2),
            LengthPolicy::Char,
            "utf8",
        );
        assert_eq!(ty, "NUMERIC(10,2)");
        assert!(!warnings.iter().any(|w| w.code == "unmapped_type"));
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
    fn length_defaulted_warning_when_missing() {
        let (ty, warnings) = convert_type_only(
            Dialect::Mysql,
            Dialect::Postgresql,
            "varchar",
            None,
            None,
            None,
            LengthPolicy::Char,
            "utf8",
        );
        assert_eq!(ty, "CHARACTER VARYING(255)");
        assert!(warnings.iter().any(|w| w.code == "length_defaulted"));
    }

    #[test]
    fn nullish_comments_are_omitted() {
        let table = TableIR {
            name: "t".into(),
            schema: Some("s".into()),
            comment: Some("NULL".into()),
            columns: vec![
                ColumnIR {
                    name: "id".into(),
                    data_type: "bigint".into(),
                    character_maximum_length: None,
                    numeric_precision: None,
                    numeric_scale: None,
                    nullable: false,
                    default_value: None,
                    comment: Some("null".into()),
                    primary_key: true,
                },
                ColumnIR {
                    name: "note".into(),
                    data_type: "varchar".into(),
                    character_maximum_length: Some(20),
                    numeric_precision: None,
                    numeric_scale: None,
                    nullable: true,
                    default_value: None,
                    comment: Some("  ".into()),
                    primary_key: false,
                },
            ],
        };
        let options = ConvertOptions {
            source_dialect: Dialect::Oracle,
            target_dialect: Dialect::Postgresql,
            length_policy: LengthPolicy::Char,
            target_charset: "utf8".into(),
            source_charset: "utf8".into(),
            include_comments: true,
            quote_identifiers: true,
            target_schema: Some("gdzq_dc".into()),
        };
        let result = convert_tables(&[table], &options);
        assert!(!result.sql.to_ascii_uppercase().contains("COMMENT ON"));
        assert!(!result.source_sql.to_ascii_uppercase().contains("COMMENT ON"));
        assert!(!result.sql.contains("IS 'NULL'"));
    }

    #[test]
    fn real_comments_are_emitted() {
        let table = TableIR {
            name: "t".into(),
            schema: Some("s".into()),
            comment: Some("表备注".into()),
            columns: vec![ColumnIR {
                name: "id".into(),
                data_type: "bigint".into(),
                character_maximum_length: None,
                numeric_precision: None,
                numeric_scale: None,
                nullable: false,
                default_value: None,
                comment: Some("主键".into()),
                primary_key: true,
            }],
        };
        let options = ConvertOptions {
            source_dialect: Dialect::Oracle,
            target_dialect: Dialect::Postgresql,
            length_policy: LengthPolicy::Char,
            target_charset: "utf8".into(),
            source_charset: "utf8".into(),
            include_comments: true,
            quote_identifiers: true,
            target_schema: None,
        };
        let result = convert_tables(&[table], &options);
        assert!(result.sql.contains("COMMENT ON TABLE"));
        assert!(result.sql.contains("COMMENT ON COLUMN"));
        assert!(result.sql.contains("表备注"));
        assert!(result.sql.contains("主键"));
    }

    #[test]
    fn portable_clock_defaults_are_rewritten() {
        let table = TableIR {
            name: "t".into(),
            schema: None,
            comment: None,
            columns: vec![ColumnIR {
                name: "created_at".into(),
                data_type: "timestamp".into(),
                character_maximum_length: None,
                numeric_precision: None,
                numeric_scale: None,
                nullable: true,
                default_value: Some("SYSDATE".into()),
                comment: None,
                primary_key: false,
            }],
        };
        let options = ConvertOptions {
            source_dialect: Dialect::Oracle,
            target_dialect: Dialect::Postgresql,
            length_policy: LengthPolicy::Char,
            target_charset: "utf8".into(),
            source_charset: "utf8".into(),
            include_comments: false,
            quote_identifiers: true,
            target_schema: None,
        };
        let (spec, warnings) = convert_table(&table, &options);
        assert_eq!(spec.columns[0].default_value.as_deref(), Some("CURRENT_TIMESTAMP"));
        assert!(!warnings.iter().any(|w| w.code == "default_dropped"));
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
            source_charset: "utf8".into(),
            include_comments: true,
            quote_identifiers: true,
            target_schema: Some("ARISK".into()),
        };
        let result = convert_tables(&[table], &options);
        let sql = result.sql.to_ascii_uppercase();
        assert!(sql.contains("CREATE TABLE"));
        assert!(sql.contains("PRIMARY KEY"));
        assert!(sql.contains("COMMENT ON"));
        assert!(sql.contains("VARCHAR2(108 CHAR)"));
        let source = result.source_sql.to_ascii_uppercase();
        assert!(source.contains("CREATE TABLE"));
        assert!(source.contains("VARCHAR(36)") || source.contains("`ID`"));
        assert!(!source.contains("VARCHAR2"));
    }
}
