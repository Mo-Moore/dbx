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
        .map(|column| column_line(column, dialect, quote, options.include_comments))
        .collect();
    if let Some(pk) = primary_key_clause(table, dialect, quote) {
        lines.push(pk);
    }

    let mut ddl = format!("CREATE TABLE IF NOT EXISTS {qualified} (\n{}\n)", lines.join(",\n"));
    if options.include_comments {
        if let Some(comment) = meaningful_comment(table.comment.as_deref()) {
            ddl.push_str(&format!(" COMMENT='{}'", escape_literal(&comment)));
        }
    }
    ddl.push(';');
    vec![ddl]
}
