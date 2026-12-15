use crate::ddl::dialect::Dialect;
use crate::ddl::ir::{ConvertOptions, TargetColumnSpec, TargetTableSpec};
use crate::ddl::rules::meaningful_comment;

mod argodb;
mod db2;
mod mysql;
mod oracle;
mod postgres;
mod sqlserver;

pub fn emit_table(table: &TargetTableSpec, options: &ConvertOptions) -> Vec<String> {
    match options.target_dialect {
        Dialect::Mysql => mysql::emit(table, options),
        Dialect::Oracle | Dialect::Dm => oracle::emit(table, options),
        Dialect::Postgresql => postgres::emit(table, options),
        Dialect::Sqlserver => sqlserver::emit(table, options),
        Dialect::Db2 => db2::emit(table, options),
        Dialect::Argodb => argodb::emit(table, options),
    }
}

pub(crate) fn quote_ident(name: &str, dialect: Dialect, quote: bool) -> String {
    if !quote {
        return name.to_string();
    }
    match dialect {
        Dialect::Mysql | Dialect::Argodb => format!("`{}`", name.replace('`', "``")),
        Dialect::Sqlserver => format!("[{}]", name.replace(']', "]]")),
        Dialect::Oracle | Dialect::Dm | Dialect::Postgresql | Dialect::Db2 => {
            format!("\"{}\"", name.replace('"', "\"\""))
        }
    }
}

pub(crate) fn qualify_table(table: &TargetTableSpec, dialect: Dialect, quote: bool) -> String {
    let name = quote_ident(&table.name, dialect, quote);
    match &table.schema {
        Some(schema) if !schema.is_empty() => format!("{}.{}", quote_ident(schema, dialect, quote), name),
        _ => name,
    }
}

pub(crate) fn escape_literal(value: &str) -> String {
    value.replace('\'', "''")
}

pub(crate) fn format_default(value: &str) -> String {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.eq_ignore_ascii_case("null")
        || lower == "current_timestamp"
        || lower == "current_date"
        || lower == "current_time"
        || lower.starts_with("current_timestamp")
        || (trimmed.starts_with('\'') && trimmed.ends_with('\''))
        || trimmed.parse::<f64>().is_ok()
    {
        return trimmed.to_string();
    }
    format!("'{}'", escape_literal(trimmed))
}

pub(crate) fn column_line(
    column: &TargetColumnSpec,
    dialect: Dialect,
    quote: bool,
    inline_comment: bool,
) -> String {
    let mut line = format!(
        "  {} {}",
        quote_ident(&column.name, dialect, quote),
        column.data_type
    );
    if let Some(default) = column.default_value.as_deref() {
        line.push_str(" DEFAULT ");
        line.push_str(&format_default(default));
    }
    if !column.nullable {
        line.push_str(" NOT NULL");
    }
    if inline_comment {
        if let Some(comment) = meaningful_comment(column.comment.as_deref()) {
            line.push_str(&format!(" COMMENT '{}'", escape_literal(&comment)));
        }
    }
    line
}

pub(crate) fn primary_key_clause(table: &TargetTableSpec, dialect: Dialect, quote: bool) -> Option<String> {
    let pks: Vec<String> = table
        .columns
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| quote_ident(&c.name, dialect, quote))
        .collect();
    if pks.is_empty() {
        None
    } else {
        Some(format!("  PRIMARY KEY ({})", pks.join(", ")))
    }
}
