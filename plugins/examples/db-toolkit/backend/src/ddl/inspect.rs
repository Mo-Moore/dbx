use crate::ddl::dialect::Dialect;
use crate::ddl::ir::{ColumnIR, TableIR};
use crate::ddl::rules::meaningful_comment;
use crate::mcp_client::McpClient;

pub fn inspect_tables(
    client: &mut McpClient,
    connection_id: &str,
    database: Option<&str>,
    schema: &str,
    tables: &[String],
    source_dialect: Dialect,
) -> Result<Vec<TableIR>, String> {
    let mut out = Vec::with_capacity(tables.len());
    for table_name in tables {
        out.push(inspect_table(
            client,
            connection_id,
            database,
            schema,
            table_name,
            source_dialect,
        )?);
    }
    Ok(out)
}

pub fn inspect_table(
    client: &mut McpClient,
    connection_id: &str,
    database: Option<&str>,
    schema: &str,
    table_name: &str,
    source_dialect: Dialect,
) -> Result<TableIR, String> {
    let (columns_sql, pk_sql, comment_sql) = match source_dialect {
        Dialect::Mysql => mysql_sql(schema, table_name),
        Dialect::Oracle | Dialect::Dm => oracle_sql(schema, table_name),
        Dialect::Postgresql => postgres_sql(schema, table_name),
        Dialect::Sqlserver => sqlserver_sql(schema, table_name),
        Dialect::Db2 => db2_sql(schema, table_name),
        Dialect::Argodb => argodb_sql(schema, table_name),
    };

    let (col_headers, col_rows) = client.execute_query(connection_id, database, &columns_sql, 5000)?;
    if col_rows.is_empty() {
        return Err(format!(
            "no columns found for {schema}.{table_name} (dialect {})",
            source_dialect.display_name()
        ));
    }

    let pk_names = {
        let (headers, rows) = client.execute_query(connection_id, database, &pk_sql, 500)?;
        collect_named_column(&headers, &rows, &["column_name", "COLUMN_NAME", "colname"])
    };

    let table_comment = if let Some(sql) = comment_sql {
        let (headers, rows) = client.execute_query(connection_id, database, &sql, 10)?;
        meaningful_comment(
            collect_named_column(&headers, &rows, &["table_comment", "TABLE_COMMENT", "comments", "COMMENTS"])
                .into_iter()
                .next()
                .as_deref(),
        )
    } else {
        None
    };

    let mut columns = Vec::with_capacity(col_rows.len());
    for row in &col_rows {
        let name = cell(&col_headers, row, &["column_name", "COLUMN_NAME", "colname"])
            .ok_or_else(|| format!("missing column_name for {schema}.{table_name}"))?;
        let data_type = cell(
            &col_headers,
            row,
            &["data_type", "DATA_TYPE", "typename", "type_name", "full_type"],
        )
        .unwrap_or_else(|| "VARCHAR".into());
        let full_type = cell(&col_headers, row, &["column_type", "COLUMN_TYPE", "full_type"])
            .unwrap_or_else(|| data_type.clone());
        let nullable = cell(&col_headers, row, &["is_nullable", "IS_NULLABLE", "nullable", "NULLABLE"])
            .map(|v| {
                let u = v.to_ascii_uppercase();
                u == "YES" || u == "Y" || u == "1" || u == "TRUE"
            })
            .unwrap_or(true);
        let character_maximum_length = cell(
            &col_headers,
            row,
            &[
                "character_maximum_length",
                "CHARACTER_MAXIMUM_LENGTH",
                "char_length",
                "CHAR_LENGTH",
                "length",
                "LENGTH",
            ],
        )
        .and_then(|v| v.parse().ok());
        let numeric_precision = cell(
            &col_headers,
            row,
            &["numeric_precision", "NUMERIC_PRECISION", "data_precision", "DATA_PRECISION", "precision"],
        )
        .and_then(|v| v.parse().ok());
        let numeric_scale = cell(
            &col_headers,
            row,
            &["numeric_scale", "NUMERIC_SCALE", "data_scale", "DATA_SCALE", "scale"],
        )
        .and_then(|v| v.parse().ok());
        let default_value = cell(
            &col_headers,
            row,
            &["column_default", "COLUMN_DEFAULT", "data_default", "DATA_DEFAULT", "default"],
        )
        .filter(|v| !v.trim().is_empty() && !v.eq_ignore_ascii_case("null"));
        let comment = meaningful_comment(
            cell(
                &col_headers,
                row,
                &["column_comment", "COLUMN_COMMENT", "comments", "COMMENTS", "remark"],
            )
            .as_deref(),
        );

        let primary_key = pk_names.iter().any(|pk| pk.eq_ignore_ascii_case(&name));
        columns.push(ColumnIR {
            name,
            data_type: full_type,
            character_maximum_length,
            numeric_precision,
            numeric_scale,
            nullable,
            default_value,
            comment,
            primary_key,
        });
    }

    Ok(TableIR {
        name: table_name.to_string(),
        schema: Some(schema.to_string()),
        comment: table_comment,
        columns,
    })
}

fn cell(headers: &[String], row: &[String], names: &[&str]) -> Option<String> {
    for name in names {
        if let Some(idx) = headers.iter().position(|h| h.eq_ignore_ascii_case(name)) {
            if let Some(value) = row.get(idx) {
                return Some(value.clone());
            }
        }
    }
    None
}

fn collect_named_column(headers: &[String], rows: &[Vec<String>], names: &[&str]) -> Vec<String> {
    rows.iter().filter_map(|row| cell(headers, row, names)).filter(|v| !v.trim().is_empty()).collect()
}

fn lit(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn mysql_sql(schema: &str, table: &str) -> (String, String, Option<String>) {
    let schema_l = lit(schema);
    let table_l = lit(table);
    let columns = format!(
        "SELECT COLUMN_NAME, COLUMN_TYPE AS full_type, DATA_TYPE, CHARACTER_MAXIMUM_LENGTH, \
         NUMERIC_PRECISION, NUMERIC_SCALE, IS_NULLABLE, COLUMN_DEFAULT, COLUMN_COMMENT \
         FROM information_schema.COLUMNS \
         WHERE TABLE_SCHEMA = {schema_l} AND TABLE_NAME = {table_l} \
         ORDER BY ORDINAL_POSITION"
    );
    let pk = format!(
        "SELECT COLUMN_NAME FROM information_schema.KEY_COLUMN_USAGE \
         WHERE TABLE_SCHEMA = {schema_l} AND TABLE_NAME = {table_l} AND CONSTRAINT_NAME = 'PRIMARY' \
         ORDER BY ORDINAL_POSITION"
    );
    let comment = format!(
        "SELECT TABLE_COMMENT FROM information_schema.TABLES \
         WHERE TABLE_SCHEMA = {schema_l} AND TABLE_NAME = {table_l}"
    );
    (columns, pk, Some(comment))
}

fn oracle_sql(schema: &str, table: &str) -> (String, String, Option<String>) {
    let schema_l = lit(&schema.to_ascii_uppercase());
    let table_l = lit(&table.to_ascii_uppercase());
    let columns = format!(
        "SELECT c.COLUMN_NAME, c.DATA_TYPE AS full_type, c.DATA_TYPE, c.CHAR_LENGTH AS CHARACTER_MAXIMUM_LENGTH, \
         c.DATA_PRECISION AS NUMERIC_PRECISION, c.DATA_SCALE AS NUMERIC_SCALE, c.NULLABLE AS IS_NULLABLE, \
         c.DATA_DEFAULT AS COLUMN_DEFAULT, cc.COMMENTS AS COLUMN_COMMENT \
         FROM ALL_TAB_COLUMNS c \
         LEFT JOIN ALL_COL_COMMENTS cc \
           ON cc.OWNER = c.OWNER AND cc.TABLE_NAME = c.TABLE_NAME AND cc.COLUMN_NAME = c.COLUMN_NAME \
         WHERE c.OWNER = {schema_l} AND c.TABLE_NAME = {table_l} \
         ORDER BY c.COLUMN_ID"
    );
    let pk = format!(
        "SELECT cols.COLUMN_NAME \
         FROM ALL_CONSTRAINTS cons \
         JOIN ALL_CONS_COLUMNS cols \
           ON cons.OWNER = cols.OWNER AND cons.CONSTRAINT_NAME = cols.CONSTRAINT_NAME \
         WHERE cons.CONSTRAINT_TYPE = 'P' AND cons.OWNER = {schema_l} AND cons.TABLE_NAME = {table_l} \
         ORDER BY cols.POSITION"
    );
    let comment = format!(
        "SELECT COMMENTS AS TABLE_COMMENT FROM ALL_TAB_COMMENTS \
         WHERE OWNER = {schema_l} AND TABLE_NAME = {table_l} AND TABLE_TYPE = 'TABLE'"
    );
    (columns, pk, Some(comment))
}

fn postgres_sql(schema: &str, table: &str) -> (String, String, Option<String>) {
    let schema_l = lit(schema);
    let table_l = lit(table);
    let columns = format!(
        "SELECT a.attname AS column_name, \
            pg_catalog.format_type(a.atttypid, a.atttypmod) AS full_type, \
            CASE WHEN a.attnotnull THEN 'NO' ELSE 'YES' END AS is_nullable, \
            pg_get_expr(ad.adbin, ad.adrelid) AS column_default, \
            col_description(a.attrelid, a.attnum) AS column_comment, \
            CASE WHEN t.typcategory = 'S' THEN GREATEST(a.atttypmod - 4, 0) ELSE NULL END AS character_maximum_length, \
            information_schema._pg_numeric_precision(a.atttypid, a.atttypmod) AS numeric_precision, \
            information_schema._pg_numeric_scale(a.atttypid, a.atttypmod) AS numeric_scale \
         FROM pg_catalog.pg_attribute a \
         JOIN pg_catalog.pg_class c ON a.attrelid = c.oid \
         JOIN pg_catalog.pg_namespace n ON c.relnamespace = n.oid \
         JOIN pg_catalog.pg_type t ON a.atttypid = t.oid \
         LEFT JOIN pg_catalog.pg_attrdef ad ON a.attrelid = ad.adrelid AND a.attnum = ad.adnum \
         WHERE n.nspname = {schema_l} AND c.relname = {table_l} AND a.attnum > 0 AND NOT a.attisdropped \
         ORDER BY a.attnum"
    );
    // Simpler fallback without _pg_numeric_* if unavailable — use format_type only path in practice.
    let columns_fallback = format!(
        "SELECT column_name, data_type AS full_type, character_maximum_length, numeric_precision, numeric_scale, \
                is_nullable, column_default, \
                col_description((quote_ident({schema_l})||'.'||quote_ident({table_l}))::regclass, ordinal_position) AS column_comment \
         FROM information_schema.columns \
         WHERE table_schema = {schema_l} AND table_name = {table_l} \
         ORDER BY ordinal_position"
    );
    let _ = columns; // prefer information_schema for MCP portability
    let columns = columns_fallback;
    let pk = format!(
        "SELECT kcu.column_name \
         FROM information_schema.table_constraints tc \
         JOIN information_schema.key_column_usage kcu \
           ON tc.constraint_name = kcu.constraint_name AND tc.table_schema = kcu.table_schema \
         WHERE tc.constraint_type = 'PRIMARY KEY' AND tc.table_schema = {schema_l} AND tc.table_name = {table_l} \
         ORDER BY kcu.ordinal_position"
    );
    let comment = format!(
        "SELECT obj_description((quote_ident({schema_l})||'.'||quote_ident({table_l}))::regclass, 'pg_class') AS table_comment"
    );
    (columns, pk, Some(comment))
}

fn sqlserver_sql(schema: &str, table: &str) -> (String, String, Option<String>) {
    let schema_l = lit(schema);
    let table_l = lit(table);
    let columns = format!(
        "SELECT c.COLUMN_NAME, c.DATA_TYPE AS full_type, c.CHARACTER_MAXIMUM_LENGTH, c.NUMERIC_PRECISION, \
                c.NUMERIC_SCALE, c.IS_NULLABLE, c.COLUMN_DEFAULT, \
                CONVERT(nvarchar(4000), ep.value) AS COLUMN_COMMENT \
         FROM INFORMATION_SCHEMA.COLUMNS c \
         LEFT JOIN sys.columns sc ON sc.object_id = OBJECT_ID(QUOTENAME({schema_l})+'.'+QUOTENAME({table_l})) AND sc.name = c.COLUMN_NAME \
         LEFT JOIN sys.extended_properties ep ON ep.major_id = sc.object_id AND ep.minor_id = sc.column_id AND ep.name = 'MS_Description' \
         WHERE c.TABLE_SCHEMA = {schema_l} AND c.TABLE_NAME = {table_l} \
         ORDER BY c.ORDINAL_POSITION"
    );
    let pk = format!(
        "SELECT kcu.COLUMN_NAME \
         FROM INFORMATION_SCHEMA.TABLE_CONSTRAINTS tc \
         JOIN INFORMATION_SCHEMA.KEY_COLUMN_USAGE kcu \
           ON tc.CONSTRAINT_NAME = kcu.CONSTRAINT_NAME AND tc.TABLE_SCHEMA = kcu.TABLE_SCHEMA \
         WHERE tc.CONSTRAINT_TYPE = 'PRIMARY KEY' AND tc.TABLE_SCHEMA = {schema_l} AND tc.TABLE_NAME = {table_l} \
         ORDER BY kcu.ORDINAL_POSITION"
    );
    let comment = format!(
        "SELECT CONVERT(nvarchar(4000), ep.value) AS TABLE_COMMENT \
         FROM sys.extended_properties ep \
         WHERE ep.major_id = OBJECT_ID(QUOTENAME({schema_l})+'.'+QUOTENAME({table_l})) AND ep.minor_id = 0 AND ep.name = 'MS_Description'"
    );
    (columns, pk, Some(comment))
}

fn db2_sql(schema: &str, table: &str) -> (String, String, Option<String>) {
    let schema_l = lit(&schema.to_ascii_uppercase());
    let table_l = lit(&table.to_ascii_uppercase());
    let columns = format!(
        "SELECT COLNAME AS COLUMN_NAME, TYPENAME AS full_type, LENGTH AS CHARACTER_MAXIMUM_LENGTH, \
                LENGTH AS NUMERIC_PRECISION, SCALE AS NUMERIC_SCALE, \
                CASE WHEN NULLS = 'Y' THEN 'YES' ELSE 'NO' END AS IS_NULLABLE, \
                DEFAULT AS COLUMN_DEFAULT, REMARKS AS COLUMN_COMMENT \
         FROM SYSCAT.COLUMNS \
         WHERE TABSCHEMA = {schema_l} AND TABNAME = {table_l} \
         ORDER BY COLNO"
    );
    let pk = format!(
        "SELECT COLNAME AS COLUMN_NAME FROM SYSCAT.KEYCOLUSE \
         WHERE TABSCHEMA = {schema_l} AND TABNAME = {table_l} \
         ORDER BY COLSEQ"
    );
    let comment = format!(
        "SELECT REMARKS AS TABLE_COMMENT FROM SYSCAT.TABLES \
         WHERE TABSCHEMA = {schema_l} AND TABNAME = {table_l}"
    );
    (columns, pk, Some(comment))
}

fn argodb_sql(schema: &str, table: &str) -> (String, String, Option<String>) {
    // Hive / ArgoDB: approximate via DESCRIBE-like information_schema when available.
    let schema_l = lit(schema);
    let table_l = lit(table);
    let columns = format!(
        "SELECT COLUMN_NAME, TYPE_NAME AS full_type, CHARACTER_MAXIMUM_LENGTH, NUMERIC_PRECISION, NUMERIC_SCALE, \
                IS_NULLABLE, COLUMN_DEFAULT, REMARKS AS COLUMN_COMMENT \
         FROM information_schema.COLUMNS \
         WHERE TABLE_SCHEMA = {schema_l} AND TABLE_NAME = {table_l} \
         ORDER BY ORDINAL_POSITION"
    );
    let pk = format!(
        "SELECT COLUMN_NAME FROM information_schema.KEY_COLUMN_USAGE \
         WHERE TABLE_SCHEMA = {schema_l} AND TABLE_NAME = {table_l} \
         ORDER BY ORDINAL_POSITION"
    );
    (columns, pk, None)
}
