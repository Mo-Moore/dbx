use crate::ddl::ir::{ConvertOptions, TargetTableSpec};

use crate::ddl::rules::meaningful_comment;

use super::{column_line, escape_literal, primary_key_clause, qualify_table};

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

    let mut statements = vec![format!("CREATE TABLE {qualified} (\n{}\n);", lines.join(",\n"))];

    if options.include_comments {
        if let Some(comment) = meaningful_comment(table.comment.as_deref()) {
            statements.push(format!(
                "EXEC sp_addextendedproperty @name=N'MS_Description', @value=N'{}', @level0type=N'SCHEMA', @level0name=N'{}', @level1type=N'TABLE', @level1name=N'{}';",
                escape_literal(&comment),
                table.schema.as_deref().unwrap_or("dbo"),
                table.name
            ));
        }
        for column in &table.columns {
            if let Some(comment) = meaningful_comment(column.comment.as_deref()) {
                statements.push(format!(
                    "EXEC sp_addextendedproperty @name=N'MS_Description', @value=N'{}', @level0type=N'SCHEMA', @level0name=N'{}', @level1type=N'TABLE', @level1name=N'{}', @level2type=N'COLUMN', @level2name=N'{}';",
                    escape_literal(&comment),
                    table.schema.as_deref().unwrap_or("dbo"),
                    table.name,
                    column.name
                ));
            }
        }
    }

    statements
}
