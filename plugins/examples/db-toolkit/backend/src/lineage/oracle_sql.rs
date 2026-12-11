use super::types::{sql_string_literal, DepRow, WriteTarget};

/// Upstream TABLE/VIEW for a PROCEDURE (arisk FETCH_UPSTREAM_TABLES_SQL with ALL_).
pub fn upstream_tables_sql(owner: &str, name: &str) -> String {
    format!(
        "SELECT d.referenced_owner AS schema_name,\n\
         d.referenced_name AS table_name,\n\
         d.referenced_type AS object_type,\n\
         c.comments AS table_comment\n\
         FROM all_dependencies d\n\
         LEFT JOIN all_tab_comments c\n\
           ON c.owner = d.referenced_owner\n\
          AND c.table_name = d.referenced_name\n\
         WHERE d.owner = {owner}\n\
           AND d.name = {name}\n\
           AND d.type = 'PROCEDURE'\n\
           AND d.referenced_type IN ('TABLE', 'VIEW')\n\
         ORDER BY d.referenced_owner, d.referenced_name",
        owner = sql_string_literal(owner),
        name = sql_string_literal(name),
    )
}

/// Upstream TABLE/VIEW for a VIEW (arisk FETCH_VIEW_DEPS_SQL with ALL_).
pub fn view_deps_sql(owner: &str, name: &str) -> String {
    format!(
        "SELECT d.referenced_owner AS schema_name,\n\
         d.referenced_name AS table_name,\n\
         d.referenced_type AS object_type,\n\
         c.comments AS table_comment\n\
         FROM all_dependencies d\n\
         LEFT JOIN all_tab_comments c\n\
           ON c.owner = d.referenced_owner\n\
          AND c.table_name = d.referenced_name\n\
         WHERE d.owner = {owner}\n\
           AND d.name = {name}\n\
           AND d.type = 'VIEW'\n\
           AND d.referenced_type IN ('TABLE', 'VIEW')\n\
         ORDER BY d.referenced_owner, d.referenced_name",
        owner = sql_string_literal(owner),
        name = sql_string_literal(name),
    )
}

/// Downstream PROCEDURE/VIEW consumers of a TABLE/VIEW.
pub fn downstream_consumers_sql(owner: &str, name: &str) -> String {
    format!(
        "SELECT d.owner AS schema_name,\n\
         d.name AS object_name,\n\
         d.type AS object_type\n\
         FROM all_dependencies d\n\
         WHERE d.referenced_owner = {owner}\n\
           AND d.referenced_name = {name}\n\
           AND d.referenced_type IN ('TABLE', 'VIEW')\n\
           AND d.type IN ('PROCEDURE', 'VIEW')\n\
         ORDER BY d.owner, d.name",
        owner = sql_string_literal(owner),
        name = sql_string_literal(name),
    )
}

pub fn object_type_sql(owner: &str, name: &str) -> String {
    format!(
        "SELECT object_type FROM all_objects\n\
         WHERE owner = {owner} AND object_name = {name}\n\
           AND object_type IN ('TABLE', 'VIEW')\n\
           AND ROWNUM = 1",
        owner = sql_string_literal(owner),
        name = sql_string_literal(name),
    )
}

pub fn procedure_exists_sql(owner: &str, name: &str) -> String {
    format!(
        "SELECT COUNT(1) AS cnt FROM all_objects\n\
         WHERE owner = {owner} AND object_name = {name} AND object_type = 'PROCEDURE'",
        owner = sql_string_literal(owner),
        name = sql_string_literal(name),
    )
}

/// List procedures in a schema (for UI object picker when routines tool is unavailable).
pub fn list_procedures_sql(owner: &str) -> String {
    format!(
        "SELECT object_name AS name, 'PROCEDURE' AS object_type\n\
         FROM all_objects\n\
         WHERE owner = {owner} AND object_type = 'PROCEDURE'\n\
         ORDER BY object_name",
        owner = sql_string_literal(owner),
    )
}

/// List tables/views in a schema via dictionary (fallback when bullet parsing fails).
pub fn list_relation_objects_sql(owner: &str, object_type: &str) -> String {
    let object_type = object_type.trim().to_ascii_uppercase();
    format!(
        "SELECT object_name AS name, object_type\n\
         FROM all_objects\n\
         WHERE owner = {owner} AND object_type = {object_type}\n\
         ORDER BY object_name",
        owner = sql_string_literal(owner),
        object_type = sql_string_literal(&object_type),
    )
}

/// Schema / owner candidates visible to the current user.
pub fn list_schemas_sql() -> String {
    "SELECT username AS name FROM all_users ORDER BY username".to_string()
}

pub fn derive_write_target(procedure_name: &str) -> Option<WriteTarget> {
    let upper = procedure_name.trim().to_ascii_uppercase();
    if upper.starts_with("SP_") && upper.len() > 3 {
        Some(WriteTarget { schema_name: String::new(), table_name: upper[3..].to_string() })
    } else {
        None
    }
}

pub fn parse_dep_rows(columns: &[String], rows: &[Vec<String>]) -> Vec<DepRow> {
    let schema_idx = column_index(columns, &["SCHEMA_NAME", "schema_name"]);
    let name_idx = column_index(columns, &["TABLE_NAME", "table_name", "OBJECT_NAME", "object_name", "NAME", "name"]);
    let type_idx = column_index(columns, &["OBJECT_TYPE", "object_type", "TYPE", "type"]);
    let comment_idx = column_index(columns, &["TABLE_COMMENT", "table_comment", "COMMENTS", "comments"]);
    let mut out = Vec::new();
    for row in rows {
        let schema = cell(row, schema_idx).to_ascii_uppercase();
        let name = cell(row, name_idx).to_ascii_uppercase();
        if name.is_empty() {
            continue;
        }
        let object_type = {
            let raw = cell(row, type_idx).to_ascii_uppercase();
            if raw.is_empty() { "TABLE".into() } else { raw }
        };
        out.push(DepRow {
            schema_name: schema,
            object_name: name,
            object_type,
            table_comment: cell(row, comment_idx),
        });
    }
    out
}

fn column_index(columns: &[String], candidates: &[&str]) -> Option<usize> {
    columns.iter().position(|column| {
        let upper = column.trim().to_ascii_uppercase();
        candidates.iter().any(|candidate| upper == candidate.to_ascii_uppercase())
    })
}

fn cell(row: &[String], index: Option<usize>) -> String {
    index.and_then(|i| row.get(i)).map(|value| value.trim().to_string()).unwrap_or_default()
}
