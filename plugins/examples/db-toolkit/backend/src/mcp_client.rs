use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};

use crate::lineage::graph::QueryExecutor;

#[derive(Clone)]
pub struct McpConfig {
    pub url: String,
    pub token: String,
}

pub struct McpClient {
    config: McpConfig,
    session_id: Option<String>,
    next_id: AtomicU64,
    agent: ureq::Agent,
}

impl McpClient {
    pub fn new(config: McpConfig) -> Self {
        Self {
            config,
            session_id: None,
            next_id: AtomicU64::new(1),
            agent: ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(60)).build(),
        }
    }

    pub fn config(&self) -> &McpConfig {
        &self.config
    }

    pub fn connect(&mut self) -> Result<(), String> {
        self.session_id = None;
        let init = self.post_rpc(
            json!({
                "jsonrpc": "2.0",
                "id": self.next_rpc_id(),
                "method": "initialize",
                "params": {
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": { "name": "dbx-db-toolkit", "version": "1.0.0" }
                }
            }),
            true,
        )?;
        if init.get("error").is_some() {
            return Err(format!("MCP initialize failed: {}", init["error"]));
        }
        // notifications/initialized (no id)
        let _ = self.post_notification(json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized"
        }));
        Ok(())
    }

    pub fn test(&mut self) -> Result<Value, String> {
        self.ensure_session()?;
        let result = self.call_method("tools/list", json!({}))?;
        let tool_count = result
            .get("tools")
            .and_then(Value::as_array)
            .map(|tools| tools.len())
            .unwrap_or(0);
        Ok(json!({ "ok": true, "toolCount": tool_count }))
    }

    pub fn list_connections(&mut self) -> Result<Value, String> {
        self.ensure_session()?;
        let result = self.call_named_tool("dbx_list_connections", json!({}))?;
        let text = extract_text(&result)?;
        let rows = parse_markdown_table(&text);
        let connections: Vec<Value> = rows
            .into_iter()
            .filter_map(|row| {
                let id = row.get("ID")?.clone();
                let name = row.get("Name").cloned().unwrap_or_default();
                let db_type = row.get("Type").cloned().unwrap_or_default();
                let host = row.get("Host").cloned().unwrap_or_default();
                let port = row.get("Port").cloned().unwrap_or_default();
                let database = row.get("Database").cloned().unwrap_or_default();
                let group_path = row.get("Group Path").cloned().unwrap_or_default();
                Some(json!({
                    "id": id,
                    "name": name,
                    "dbType": db_type,
                    "host": host,
                    "port": port,
                    "database": database,
                    "groupPath": group_path,
                }))
            })
            .collect();
        Ok(json!({ "connections": connections }))
    }

    pub fn list_databases(&mut self, connection_id: &str) -> Result<Value, String> {
        self.ensure_session()?;
        let result = self.call_named_tool(
            "dbx_list_databases",
            json!({ "connection_id": connection_id }),
        )?;
        let text = extract_text(&result)?;
        let databases = parse_name_list(&text);
        Ok(json!({ "databases": databases }))
    }

    pub fn list_tables(
        &mut self,
        connection_id: &str,
        database: Option<&str>,
        schema: Option<&str>,
    ) -> Result<Value, String> {
        self.ensure_session()?;
        let mut args = json!({ "connection_id": connection_id });
        if let Some(database) = database.filter(|value| !value.is_empty()) {
            args["database"] = json!(database);
        }
        if let Some(schema) = schema.filter(|value| !value.is_empty()) {
            args["schema"] = json!(schema);
        }
        let result = self.call_named_tool("dbx_list_tables", args)?;
        if result.get("isError").and_then(Value::as_bool).unwrap_or(false) {
            return Err(extract_text(&result).unwrap_or_else(|_| "dbx_list_tables failed".into()));
        }
        let text = extract_text(&result)?;
        let tables = parse_object_rows(&text, "TABLE");
        Ok(json!({ "tables": tables }))
    }

    pub fn list_routines(
        &mut self,
        connection_id: &str,
        database: Option<&str>,
        schema: Option<&str>,
        routine_type: Option<&str>,
    ) -> Result<Value, String> {
        self.ensure_session()?;
        let mut args = json!({ "connection_id": connection_id });
        if let Some(database) = database.filter(|value| !value.is_empty()) {
            args["database"] = json!(database);
        }
        if let Some(schema) = schema.filter(|value| !value.is_empty()) {
            args["schema"] = json!(schema);
        }
        if let Some(routine_type) = routine_type.filter(|value| !value.is_empty()) {
            args["routine_type"] = json!(routine_type);
        }
        let result = self.call_named_tool("dbx_list_routines", args)?;
        if result.get("isError").and_then(Value::as_bool).unwrap_or(false) {
            return Err(extract_text(&result).unwrap_or_else(|_| "dbx_list_routines failed".into()));
        }
        let text = extract_text(&result)?;
        let routines = parse_object_rows(&text, "PROCEDURE");
        Ok(json!({ "routines": routines }))
    }

    pub fn execute_query(
        &mut self,
        connection_id: &str,
        database: Option<&str>,
        sql: &str,
        max_rows: u64,
    ) -> Result<(Vec<String>, Vec<Vec<String>>), String> {
        self.ensure_session()?;
        let mut args = json!({
            "connection_id": connection_id,
            "sql": sql,
            "max_rows": max_rows,
            "cell_char_limit": 4000,
        });
        if let Some(database) = database.filter(|value| !value.is_empty()) {
            args["database"] = json!(database);
        }
        let result = self.call_named_tool("dbx_execute_query", args)?;
        if result.get("isError").and_then(Value::as_bool).unwrap_or(false) {
            return Err(extract_text(&result).unwrap_or_else(|_| "query failed".into()));
        }
        let text = extract_text(&result)?;
        Ok(parse_query_markdown(&text))
    }

    pub fn execute_batch(
        &mut self,
        connection_id: &str,
        database: Option<&str>,
        sql: &str,
    ) -> Result<Value, String> {
        self.ensure_session()?;
        let mut args = json!({
            "connection_id": connection_id,
            "sql": sql,
        });
        if let Some(database) = database.filter(|value| !value.is_empty()) {
            args["database"] = json!(database);
        }
        let result = self.call_named_tool("dbx_execute_batch", args)?;
        if result.get("isError").and_then(Value::as_bool).unwrap_or(false) {
            return Err(extract_text(&result).unwrap_or_else(|_| "batch execution failed".into()));
        }
        let text = extract_text(&result).unwrap_or_default();
        let structured_results = batch_structured_results(&result);
        if let Some(failures) = batch_execution_failures(structured_results.as_ref(), &text) {
            return Err(failures);
        }
        Ok(json!({
            "ok": true,
            "message": text,
            "results": structured_results.unwrap_or(Value::Null),
        }))
    }

    fn ensure_session(&mut self) -> Result<(), String> {
        if self.session_id.is_some() {
            return Ok(());
        }
        self.connect()
    }

    fn call_named_tool(&mut self, name: &str, arguments: Value) -> Result<Value, String> {
        self.call_method(
            "tools/call",
            json!({
                "name": name,
                "arguments": arguments
            }),
        )
    }

    fn call_method(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let response = self.post_rpc(
            json!({
                "jsonrpc": "2.0",
                "id": self.next_rpc_id(),
                "method": method,
                "params": params
            }),
            false,
        )?;
        if let Some(error) = response.get("error") {
            return Err(format!("MCP {method} error: {error}"));
        }
        Ok(response.get("result").cloned().unwrap_or(Value::Null))
    }

    fn next_rpc_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn post_notification(&mut self, body: Value) -> Result<(), String> {
        let _ = self.post_raw(&body, false)?;
        Ok(())
    }

    fn post_rpc(&mut self, body: Value, capture_session: bool) -> Result<Value, String> {
        let (status, _headers, body_text) = self.post_raw(&body, capture_session)?;
        if !(200..300).contains(&status) {
            return Err(format!("MCP HTTP {status}: {body_text}"));
        }
        parse_rpc_body(&body_text)
    }

    fn post_raw(&mut self, body: &Value, capture_session: bool) -> Result<(u16, Vec<(String, String)>, String), String> {
        let mut request = self
            .agent
            .post(&self.config.url)
            .set("Content-Type", "application/json")
            .set("Accept", "application/json, text/event-stream")
            .set("Authorization", &format!("Bearer {}", self.config.token))
            .set("MCP-Protocol-Version", "2025-06-18");
        if let Some(session_id) = &self.session_id {
            request = request.set("Mcp-Session-Id", session_id);
        }
        let response = request.send_json(body.clone()).map_err(|error| format!("MCP request failed: {error}"))?;
        let status = response.status();
        let headers: Vec<(String, String)> = response
            .headers_names()
            .into_iter()
            .filter_map(|name| {
                let value = response.header(&name)?.to_string();
                Some((name, value))
            })
            .collect();
        if capture_session {
            if let Some((_, value)) = headers.iter().find(|(name, _)| name.eq_ignore_ascii_case("mcp-session-id")) {
                self.session_id = Some(value.clone());
            }
        }
        let mut body_text = String::new();
        response
            .into_reader()
            .read_to_string(&mut body_text)
            .map_err(|error| format!("failed to read MCP response: {error}"))?;
        Ok((status, headers, body_text))
    }
}

pub struct McpQueryExecutor<'a> {
    pub client: &'a mut McpClient,
    pub connection_id: String,
    pub database: Option<String>,
}

impl QueryExecutor for McpQueryExecutor<'_> {
    fn query_rows(&mut self, sql: &str) -> Result<(Vec<String>, Vec<Vec<String>>), String> {
        self.client.execute_query(&self.connection_id, self.database.as_deref(), sql, 1000)
    }
}

fn extract_text(result: &Value) -> Result<String, String> {
    if let Some(content) = result.get("content").and_then(Value::as_array) {
        let mut parts = Vec::new();
        for item in content {
            if item.get("type").and_then(Value::as_str) == Some("text") {
                if let Some(text) = item.get("text").and_then(Value::as_str) {
                    parts.push(text.to_string());
                }
            }
        }
        if !parts.is_empty() {
            return Ok(parts.join("\n"));
        }
    }
    if let Some(text) = result.as_str() {
        return Ok(text.to_string());
    }
    Err(format!("MCP tool result had no text content: {result}"))
}

/// Prefer MCP `structuredContent.results` (camelCase) with a snake_case fallback.
fn batch_structured_results(result: &Value) -> Option<Value> {
    result
        .get("structuredContent")
        .or_else(|| result.get("structured_content"))
        .and_then(|value| value.get("results"))
        .filter(|value| value.is_array())
        .cloned()
}

/// `dbx_execute_batch` returns top-level `isError=false` even when individual
/// statements failed (#7548). Callers must inspect structured per-statement
/// results (or the markdown fallback) and treat those as errors.
fn batch_execution_failures(structured_results: Option<&Value>, markdown: &str) -> Option<String> {
    if let Some(results) = structured_results.and_then(Value::as_array) {
        let mut failures = Vec::new();
        for (index, item) in results.iter().enumerate() {
            let failed = item
                .get("execution_error")
                .or_else(|| item.get("executionError"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if !failed {
                continue;
            }
            let statement = item
                .get("statement_index")
                .or_else(|| item.get("statementIndex"))
                .and_then(Value::as_u64)
                .map(|value| value + 1)
                .unwrap_or((index as u64) + 1);
            let message = item
                .get("error_message")
                .or_else(|| item.get("errorMessage"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .unwrap_or("Statement failed");
            failures.push(format!("Statement {statement}: {message}"));
        }
        if !failures.is_empty() {
            return Some(failures.join("\n"));
        }
        return None;
    }
    parse_batch_markdown_failures(markdown)
}

fn parse_batch_markdown_failures(markdown: &str) -> Option<String> {
    let mut failures = Vec::new();
    let mut current_heading: Option<String> = None;
    let mut lines = markdown.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("### ") {
            current_heading = Some(rest.trim().to_string());
            continue;
        }
        if !trimmed.eq_ignore_ascii_case("**Status:** failed") && !trimmed.eq_ignore_ascii_case("**Status**: failed")
        {
            continue;
        }
        let mut message = String::new();
        while let Some(next) = lines.peek() {
            let next_trimmed = next.trim();
            if next_trimmed.starts_with("### ") {
                break;
            }
            let _ = lines.next();
            if next_trimmed.is_empty() {
                if !message.is_empty() {
                    break;
                }
                continue;
            }
            if !message.is_empty() {
                message.push('\n');
            }
            message.push_str(next_trimmed);
        }
        let heading = current_heading.as_deref().unwrap_or("Statement");
        if message.is_empty() {
            failures.push(format!("{heading}: Statement failed"));
        } else {
            failures.push(format!("{heading}: {message}"));
        }
    }
    if failures.is_empty() {
        None
    } else {
        Some(failures.join("\n"))
    }
}

fn parse_rpc_body(body: &str) -> Result<Value, String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Ok(Value::Null);
    }
    if trimmed.starts_with('{') {
        return serde_json::from_str(trimmed).map_err(|error| format!("invalid MCP JSON: {error}"));
    }
    // text/event-stream: take last data: JSON payload
    let mut last = None;
    for line in trimmed.lines() {
        let line = line.trim();
        if let Some(data) = line.strip_prefix("data:") {
            let data = data.trim();
            if data.is_empty() || data == "[DONE]" {
                continue;
            }
            if let Ok(value) = serde_json::from_str::<Value>(data) {
                last = Some(value);
            }
        }
    }
    last.ok_or_else(|| format!("unable to parse MCP SSE body: {trimmed}"))
}

fn parse_markdown_table(text: &str) -> Vec<HashMapCase> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with('|'))
        .collect();
    if lines.len() < 2 {
        return Vec::new();
    }
    let headers = split_row(lines[0]);
    let mut rows = Vec::new();
    for line in lines.iter().skip(2) {
        if line.contains("---") {
            continue;
        }
        let cells = split_row(line);
        if cells.is_empty() {
            continue;
        }
        let mut map = HashMapCase::default();
        for (index, header) in headers.iter().enumerate() {
            map.insert(header.clone(), cells.get(index).cloned().unwrap_or_default());
        }
        rows.push(map);
    }
    rows
}

fn parse_query_markdown(text: &str) -> (Vec<String>, Vec<Vec<String>>) {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with('|'))
        .collect();
    if lines.len() < 2 {
        return (Vec::new(), Vec::new());
    }
    let columns = split_row(lines[0]);
    let mut rows = Vec::new();
    for line in lines.iter().skip(1) {
        if line.contains("---") {
            continue;
        }
        let cells = split_row(line);
        if cells.is_empty() {
            continue;
        }
        let mut row = cells;
        while row.len() < columns.len() {
            row.push(String::new());
        }
        rows.push(row);
    }
    (columns, rows)
}

fn parse_name_list(text: &str) -> Vec<String> {
    let table = parse_markdown_table(text);
    if !table.is_empty() {
        return table
            .into_iter()
            .filter_map(|row| {
                row.get("Name")
                    .or_else(|| row.get("Database"))
                    .or_else(|| row.get("SCHEMA"))
                    .or_else(|| row.values().next())
                    .cloned()
            })
            .filter(|value| !value.is_empty())
            .collect();
    }
    // dbx_list_databases: "- name"
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#') && !line.starts_with('|'))
        .filter(|line| !line.eq_ignore_ascii_case("No databases are available through this MCP connection."))
        .map(|line| line.strip_prefix('-').map(str::trim).unwrap_or(line).to_string())
        .filter(|value| !value.is_empty())
        .collect()
}

fn parse_object_rows(text: &str, default_type: &str) -> Vec<Value> {
    let table = parse_markdown_table(text);
    if !table.is_empty() {
        return table
            .into_iter()
            .filter_map(|row| {
                // dbx_list_routines headers: Routine | Type | Schema | ...
                let name = row
                    .get("Routine")
                    .or_else(|| row.get("Name"))
                    .or_else(|| row.get("Table"))
                    .or_else(|| row.get("Object"))
                    .cloned()?;
                if name.is_empty() {
                    return None;
                }
                let object_type = row
                    .get("Type")
                    .or_else(|| row.get("Object Type"))
                    .cloned()
                    .unwrap_or_else(|| default_type.to_string());
                let schema = row.get("Schema").cloned().unwrap_or_default();
                Some(json!({
                    "name": name,
                    "objectType": object_type,
                    "schema": schema,
                }))
            })
            .collect();
    }
    // dbx_list_tables: "- name (TABLE|VIEW) -- optional comment"
    parse_table_bullet_list(text, default_type)
}

fn parse_table_bullet_list(text: &str, default_type: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.eq_ignore_ascii_case("No tables found.") {
            continue;
        }
        let body = line.strip_prefix('-').map(str::trim).unwrap_or(line);
        let (name_type, _comment) = body.split_once(" -- ").unwrap_or((body, ""));
        let name_type = name_type.trim();
        let (name, object_type) = if let Some((name, rest)) = name_type.rsplit_once(" (") {
            let object_type = rest.trim().trim_end_matches(')').trim();
            (name.trim(), if object_type.is_empty() { default_type } else { object_type })
        } else {
            (name_type, default_type)
        };
        if name.is_empty() {
            continue;
        }
        out.push(json!({
            "name": name,
            "objectType": object_type.to_ascii_uppercase(),
            "schema": "",
        }));
    }
    out
}

fn split_row(line: &str) -> Vec<String> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(|cell| cell.trim().replace("\\|", "|"))
        .collect()
}

#[derive(Default, Clone)]
struct HashMapCase {
    inner: std::collections::HashMap<String, String>,
}

impl HashMapCase {
    fn insert(&mut self, key: String, value: String) {
        self.inner.insert(key, value);
    }

    fn get(&self, key: &str) -> Option<&String> {
        self.inner.get(key).or_else(|| {
            self.inner.iter().find_map(|(k, v)| if k.eq_ignore_ascii_case(key) { Some(v) } else { None })
        })
    }

    fn values(&self) -> impl Iterator<Item = &String> {
        self.inner.values()
    }
}

#[cfg(test)]
mod tests {
    use super::{batch_execution_failures, batch_structured_results};
    use serde_json::json;

    #[test]
    fn structured_statement_failures_are_detected() {
        let result = json!({
            "isError": false,
            "content": [{ "type": "text", "text": "### Statement 1\n**Status:** failed\n\nORA-00955\n" }],
            "structuredContent": {
                "results": [
                    {
                        "execution_error": true,
                        "statement_index": 0,
                        "error_message": "ORA-00955: name is already used by an existing object"
                    },
                    {
                        "execution_error": false,
                        "statement_index": 1
                    }
                ]
            }
        });
        let structured = batch_structured_results(&result);
        let failures = batch_execution_failures(structured.as_ref(), "").expect("failures");
        assert!(failures.contains("Statement 1:"));
        assert!(failures.contains("ORA-00955"));
    }

    #[test]
    fn structured_success_has_no_failures() {
        let result = json!({
            "isError": false,
            "structuredContent": {
                "results": [
                    { "execution_error": false, "statement_index": 0 }
                ]
            }
        });
        let structured = batch_structured_results(&result);
        assert!(batch_execution_failures(structured.as_ref(), "").is_none());
    }

    #[test]
    fn markdown_fallback_detects_failed_status() {
        let markdown = "### Statement 1\n**Status:** failed\n\nORA-00942: table or view does not exist\n\n### Statement 2\nQuery executed. 0 rows affected.\n";
        let failures = batch_execution_failures(None, markdown).expect("failures");
        assert!(failures.contains("Statement 1:"));
        assert!(failures.contains("ORA-00942"));
        assert!(!failures.contains("Statement 2"));
    }
}
