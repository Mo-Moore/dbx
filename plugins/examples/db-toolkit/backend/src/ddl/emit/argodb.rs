use crate::ddl::ir::{ConvertOptions, TargetTableSpec};

use super::{column_line, primary_key_clause, qualify_table};

/// ArgoDB/Hive-like CREATE TABLE (columns + optional PK; comments omitted in V1 DDL body).
pub fn emit(table: &TargetTableSpec, options: &ConvertOptions) -> Vec<String> {
    let dialect = options.target_dialect;
    let quote = options.quote_identifiers;
    let qualified = qualify_table(table, dialect, quote);

    let mut lines: Vec<String> = table
        .columns
        .iter()
        .map(|column| column_line(column, dialect, quote, false))
        .collect();
    if let Some(pk) = primary_key_clause(table, dialect, quote) {
        lines.push(pk);
    }

    vec![format!(
        "CREATE TABLE IF NOT EXISTS {qualified} (\n{}\n);",
        lines.join(",\n")
    )]
}
