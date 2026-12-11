use crate::ddl::ir::{ConvertOptions, TargetTableSpec};

use super::{column_line, escape_literal, primary_key_clause, qualify_table, quote_ident};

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

    let mut statements = vec![format!(
        "CREATE TABLE IF NOT EXISTS {qualified} (\n{}\n);",
        lines.join(",\n")
    )];

    if options.include_comments {
        if let Some(comment) = table.comment.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
            statements.push(format!(
                "COMMENT ON TABLE {qualified} IS '{}';",
                escape_literal(comment)
            ));
        }
        for column in &table.columns {
            if let Some(comment) = column.comment.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
                let col = quote_ident(&column.name, dialect, quote);
                statements.push(format!(
                    "COMMENT ON COLUMN {qualified}.{col} IS '{}';",
                    escape_literal(comment)
                ));
            }
        }
    }

    statements
}
