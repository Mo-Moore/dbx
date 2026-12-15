mod ddl;
mod lineage;
mod mcp_client;

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use dbx_plugin_sdk::{PluginEmitter, PluginError, PluginHandler, PluginMetadata, PluginServer, RequestContext};
use serde_json::{json, Value};

use ddl::{convert_tables, inspect_tables, ConvertOptions, Dialect, LengthPolicy, TableIR};
use lineage::oracle_sql::{list_procedures_sql, list_relation_objects_sql, list_schemas_sql};
use lineage::{build_lineage_graph, LineageRequest, Scope};
use mcp_client::{McpClient, McpConfig, McpQueryExecutor};

struct LineagePlugin {
    client: Mutex<Option<McpClient>>,
}

impl Default for LineagePlugin {
    fn default() -> Self {
        let plugin = Self { client: Mutex::new(None) };
        if let Some(config) = load_saved_config() {
            if let Ok(mut guard) = plugin.client.lock() {
                let mut client = McpClient::new(config);
                let _ = client.connect();
                *guard = Some(client);
            }
        }
        plugin
    }
}

impl PluginHandler for LineagePlugin {
    fn handle(
        &self,
        _context: RequestContext,
        method: &str,
        params: Value,
        _emitter: &PluginEmitter,
    ) -> Result<Value, PluginError> {
        match method {
            "mcp/configure" => self.configure(params),
            "mcp/getConfig" => self.get_config(),
            "mcp/test" => self.with_client(|client| client.test()),
            "mcp/listConnections" => self.with_client(|client| client.list_connections()),
            "mcp/listDatabases" => {
                let connection_id = require_str(&params, "connectionId")?;
                self.with_client(|client| client.list_databases(connection_id))
            }
            "mcp/listSchemas" => {
                let connection_id = require_str(&params, "connectionId")?;
                let database = optional_str(&params, "database");
                self.with_client(|client| {
                    // Oracle-oriented dictionary query; MySQL/etc. often fail or return empty.
                    let schemas = match client.execute_query(connection_id, database, &list_schemas_sql(), 1000) {
                        Ok((columns, rows)) => {
                            let name_idx = columns.iter().position(|c| {
                                c.eq_ignore_ascii_case("name") || c.eq_ignore_ascii_case("username")
                            });
                            rows.into_iter()
                                .filter_map(|row| name_idx.and_then(|i| row.get(i)).cloned())
                                .filter(|name| !name.is_empty())
                                .collect::<Vec<_>>()
                        }
                        Err(_) => Vec::new(),
                    };
                    let schemas = if schemas.is_empty() {
                        match database {
                            Some(db) if !db.is_empty() => vec![db.to_string()],
                            _ => schemas,
                        }
                    } else {
                        schemas
                    };
                    Ok(json!({ "schemas": schemas }))
                })
            }
            "mcp/listTables" => {
                let connection_id = require_str(&params, "connectionId")?;
                let database = optional_str(&params, "database");
                let schema = optional_str(&params, "schema");
                let object_type = optional_str(&params, "objectType");
                match self.with_client(|client| client.list_tables(connection_id, database, schema)) {
                    Ok(value) => {
                        let tables = value.get("tables").and_then(Value::as_array).cloned().unwrap_or_default();
                        if !tables.is_empty() {
                            return Ok(value);
                        }
                        // Empty MCP list → try Oracle dictionary fallback when schema is known.
                        list_objects_via_sql(self, connection_id, database, schema, object_type.unwrap_or("TABLE"))
                    }
                    Err(error) => {
                        match list_objects_via_sql(self, connection_id, database, schema, object_type.unwrap_or("TABLE")) {
                            Ok(value) => Ok(value),
                            Err(_) => Err(error),
                        }
                    }
                }
            }
            "mcp/listRoutines" => {
                let connection_id = require_str(&params, "connectionId")?;
                let database = optional_str(&params, "database");
                let schema = optional_str(&params, "schema");
                let routine_type = optional_str(&params, "routineType").or(Some("PROCEDURE"));
                match self.with_client(|client| client.list_routines(connection_id, database, schema, routine_type)) {
                    Ok(value) => {
                        let routines = value.get("routines").and_then(Value::as_array).cloned().unwrap_or_default();
                        if !routines.is_empty() {
                            return Ok(value);
                        }
                        list_routines_via_sql(self, connection_id, database, schema)
                    }
                    Err(_) => list_routines_via_sql(self, connection_id, database, schema),
                }
            }
            "mcp/detectCharset" => self.detect_charset(params),
            "lineage/query" => self.query_lineage(params),
            "ddl/dialects" => Ok(json!({
                "dialects": Dialect::all_ui().iter().map(|d| json!({
                    "id": d.id(),
                    "name": d.display_name(),
                    "mappingKey": d.mapping_key(),
                })).collect::<Vec<_>>(),
                "pairs": ddl::known_pair_keys(),
                "lengthPolicies": ["char"],
            })),
            "ddl/inspect" => self.ddl_inspect(params),
            "ddl/convert" => self.ddl_convert(params),
            "ddl/execute" => self.ddl_execute(params),
            _ => Err(PluginError::method_not_found(method)),
        }
    }
}

impl LineagePlugin {
    fn configure(&self, params: Value) -> Result<Value, PluginError> {
        let url = require_str(&params, "url")?.trim().to_string();
        let mut token = optional_str(&params, "token").unwrap_or("").to_string();
        if token.is_empty() {
            token = load_saved_config().map(|config| config.token).unwrap_or_default();
        }
        if url.is_empty() || token.is_empty() {
            return Err(PluginError::new(-32602, "url and token are required (token can be omitted only when already saved)"));
        }
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(PluginError::new(-32602, "url must be http:// or https://"));
        }
        let config = McpConfig { url, token };
        save_config(&config)?;
        let mut client = McpClient::new(config);
        client.connect().map_err(|error| PluginError::new(-32000, error))?;
        let mut guard = self.client.lock().map_err(|_| PluginError::new(-32000, "client lock poisoned"))?;
        *guard = Some(client);
        Ok(json!({ "ok": true }))
    }

    fn get_config(&self) -> Result<Value, PluginError> {
        let guard = self.client.lock().map_err(|_| PluginError::new(-32000, "client lock poisoned"))?;
        if let Some(client) = guard.as_ref() {
            let config = client.config();
            return Ok(json!({
                "configured": true,
                "url": config.url,
                "tokenConfigured": !config.token.is_empty(),
            }));
        }
        if let Some(config) = load_saved_config() {
            return Ok(json!({
                "configured": true,
                "url": config.url,
                "tokenConfigured": !config.token.is_empty(),
            }));
        }
        Ok(json!({
            "configured": false,
            "url": "http://127.0.0.1:5225/mcp",
            "tokenConfigured": false,
        }))
    }

    fn ddl_inspect(&self, params: Value) -> Result<Value, PluginError> {
        let connection_id = require_str(&params, "connectionId")?;
        let database = optional_str(&params, "database");
        let schema = require_str(&params, "schema")?;
        let source_dialect = Dialect::parse(require_str(&params, "sourceDialect")?)
            .map_err(|error| PluginError::new(-32602, error))?;
        let tables = params
            .get("tables")
            .and_then(Value::as_array)
            .ok_or_else(|| PluginError::new(-32602, "tables array is required"))?
            .iter()
            .filter_map(|value| value.as_str().map(str::to_string))
            .filter(|name| !name.trim().is_empty())
            .collect::<Vec<_>>();
        if tables.is_empty() {
            return Err(PluginError::new(-32602, "tables must not be empty"));
        }
        self.with_client(|client| {
            let inspected = inspect_tables(client, connection_id, database, schema, &tables, source_dialect)?;
            Ok(json!({ "tables": inspected }))
        })
    }

    fn ddl_convert(&self, params: Value) -> Result<Value, PluginError> {
        let source_dialect = Dialect::parse(require_str(&params, "sourceDialect")?)
            .map_err(|error| PluginError::new(-32602, error))?;
        let target_dialect = Dialect::parse(require_str(&params, "targetDialect")?)
            .map_err(|error| PluginError::new(-32602, error))?;
        // lengthPolicy is accepted for compatibility but always resolves to CHAR main path.
        let length_policy = params
            .get("lengthPolicy")
            .and_then(Value::as_str)
            .map(LengthPolicy::parse)
            .unwrap_or_default();
        let target_charset = optional_str(&params, "targetCharset")
            .unwrap_or("utf8")
            .to_string();
        let source_charset = optional_str(&params, "sourceCharset")
            .unwrap_or(target_charset.as_str())
            .to_string();
        let include_comments = params.get("includeComments").and_then(Value::as_bool).unwrap_or(true);
        let quote_identifiers = params.get("quoteIdentifiers").and_then(Value::as_bool).unwrap_or(true);
        let target_schema = optional_str(&params, "targetSchema").map(str::to_string);

        let tables: Vec<TableIR> = if let Some(raw_tables) = params.get("tables").and_then(Value::as_array) {
            // Allow direct IR input (offline / tests) when objects include columns.
            if raw_tables.first().and_then(|t| t.get("columns")).is_some() {
                serde_json::from_value(json!(raw_tables)).map_err(|error| PluginError::new(-32602, error.to_string()))?
            } else {
                let connection_id = require_str(&params, "connectionId")?.to_string();
                let database = optional_str(&params, "database").map(str::to_string);
                let schema = require_str(&params, "schema")?.to_string();
                let names = raw_tables
                    .iter()
                    .filter_map(|value| value.as_str().map(str::to_string))
                    .collect::<Vec<_>>();
                if names.is_empty() {
                    return Err(PluginError::new(-32602, "tables must not be empty"));
                }
                let mut guard = self.client.lock().map_err(|_| PluginError::new(-32000, "client lock poisoned"))?;
                let client = guard
                    .as_mut()
                    .ok_or_else(|| PluginError::new(-32010, "MCP is not configured. Save URL and token first."))?;
                inspect_tables(
                    client,
                    &connection_id,
                    database.as_deref(),
                    &schema,
                    &names,
                    source_dialect,
                )
                .map_err(|error| PluginError::new(-32000, error))?
            }
        } else {
            return Err(PluginError::new(-32602, "tables is required"));
        };

        let options = ConvertOptions {
            source_dialect,
            target_dialect,
            length_policy,
            target_charset,
            source_charset,
            include_comments,
            quote_identifiers,
            target_schema,
        };
        let result = convert_tables(&tables, &options);
        serde_json::to_value(result).map_err(|error| PluginError::new(-32000, error.to_string()))
    }

    fn ddl_execute(&self, params: Value) -> Result<Value, PluginError> {
        let connection_id = require_str(&params, "connectionId")?;
        let database = optional_str(&params, "database");
        let sql = require_str(&params, "sql")?;
        if sql.trim().is_empty() {
            return Err(PluginError::new(-32602, "sql must not be empty"));
        }
        self.with_client(|client| client.execute_batch(connection_id, database, sql))
    }

    fn detect_charset(&self, params: Value) -> Result<Value, PluginError> {
        let connection_id = require_str(&params, "connectionId")?;
        let database = optional_str(&params, "database");
        let dialect_hint = optional_str(&params, "dialect")
            .or_else(|| optional_str(&params, "dbType"))
            .unwrap_or("");
        let dialect = Dialect::parse(dialect_hint).ok();

        self.with_client(|client| {
            let queries = charset_detect_sqls(dialect.as_ref(), dialect_hint);
            let mut raw = String::new();
            let mut source = "heuristic";
            for sql in queries {
                match client.execute_query(connection_id, database, sql, 10) {
                    Ok((_columns, rows)) => {
                        if let Some(value) = first_cell(&rows) {
                            if !value.trim().is_empty() {
                                raw = value;
                                source = "query";
                                break;
                            }
                        }
                    }
                    Err(_) => continue,
                }
            }
            let charset = if raw.is_empty() {
                heuristic_charset(dialect.as_ref(), dialect_hint)
            } else {
                normalize_charset(&raw)
            };
            Ok(json!({
                "charset": charset,
                "raw": if raw.is_empty() { Value::Null } else { json!(raw) },
                "source": source,
                "lengthPolicy": "char",
            }))
        })
    }

    fn query_lineage(&self, params: Value) -> Result<Value, PluginError> {
        let connection_id = require_str(&params, "connectionId")?.to_string();
        let database = optional_str(&params, "database").map(ToOwned::to_owned);
        let owner = require_str(&params, "owner")?;
        let name = require_str(&params, "name")?;
        let object_type = optional_str(&params, "objectType").unwrap_or("PROCEDURE");
        let level = params.get("level").and_then(Value::as_u64).unwrap_or(3) as u32;
        let scope = Scope::parse(optional_str(&params, "scope").unwrap_or("both"));

        let mut guard = self.client.lock().map_err(|_| PluginError::new(-32000, "client lock poisoned"))?;
        let client = guard.as_mut().ok_or_else(|| PluginError::new(-32010, "MCP is not configured"))?;
        let mut executor = McpQueryExecutor {
            client,
            connection_id,
            database,
        };
        let graph = build_lineage_graph(
            &mut executor,
            LineageRequest {
                owner: owner.to_string(),
                name: name.to_string(),
                object_type: object_type.to_string(),
                level,
                scope,
            },
        )
        .map_err(|error| PluginError::new(-32000, error))?;
        serde_json::to_value(graph).map_err(|error| PluginError::new(-32000, error.to_string()))
    }

    fn with_client<F>(&self, f: F) -> Result<Value, PluginError>
    where
        F: FnOnce(&mut McpClient) -> Result<Value, String>,
    {
        let mut guard = self.client.lock().map_err(|_| PluginError::new(-32000, "client lock poisoned"))?;
        let client = guard.as_mut().ok_or_else(|| PluginError::new(-32010, "MCP is not configured. Save URL and token first."))?;
        f(client).map_err(|error| PluginError::new(-32000, error))
    }
}

fn list_routines_via_sql(
    plugin: &LineagePlugin,
    connection_id: &str,
    database: Option<&str>,
    schema: Option<&str>,
) -> Result<Value, PluginError> {
    let owner = schema
        .or(database)
        .ok_or_else(|| PluginError::new(-32602, "schema or database is required for procedure listing"))?;
    let owner = lineage::normalize_ident(owner).map_err(|error| PluginError::new(-32602, error))?;
    plugin.with_client(|client| {
        let (columns, rows) =
            client.execute_query(connection_id, database, &list_procedures_sql(&owner), 1000)?;
        Ok(json!({ "routines": rows_to_objects(&columns, &rows, &owner, "PROCEDURE") }))
    })
}

fn list_objects_via_sql(
    plugin: &LineagePlugin,
    connection_id: &str,
    database: Option<&str>,
    schema: Option<&str>,
    object_type: &str,
) -> Result<Value, PluginError> {
    let owner = schema
        .or(database)
        .ok_or_else(|| PluginError::new(-32602, "schema or database is required for object listing"))?;
    let owner = lineage::normalize_ident(owner).map_err(|error| PluginError::new(-32602, error))?;
    let object_type = object_type.trim().to_ascii_uppercase();
    plugin.with_client(|client| {
        let (columns, rows) = client.execute_query(
            connection_id,
            database,
            &list_relation_objects_sql(&owner, &object_type),
            1000,
        )?;
        Ok(json!({ "tables": rows_to_objects(&columns, &rows, &owner, &object_type) }))
    })
}

fn rows_to_objects(columns: &[String], rows: &[Vec<String>], schema: &str, default_type: &str) -> Vec<Value> {
    let name_idx = columns.iter().position(|c| c.eq_ignore_ascii_case("name") || c.eq_ignore_ascii_case("object_name"));
    let type_idx = columns.iter().position(|c| c.eq_ignore_ascii_case("object_type") || c.eq_ignore_ascii_case("type"));
    rows.iter()
        .filter_map(|row| {
            let name = name_idx.and_then(|i| row.get(i)).cloned()?;
            if name.trim().is_empty() {
                return None;
            }
            let object_type = type_idx
                .and_then(|i| row.get(i))
                .cloned()
                .unwrap_or_else(|| default_type.to_string());
            Some(json!({
                "name": name,
                "objectType": object_type,
                "schema": schema,
            }))
        })
        .collect()
}

fn charset_detect_sqls<'a>(dialect: Option<&Dialect>, hint: &str) -> Vec<&'a str> {
    let hint_l = hint.to_ascii_lowercase();
    let mut sqls = Vec::new();
    match dialect {
        Some(Dialect::Mysql) | Some(Dialect::Argodb) => {
            sqls.push("SELECT @@character_set_database AS charset");
            sqls.push("SELECT @@character_set_server AS charset");
        }
        Some(Dialect::Oracle) | Some(Dialect::Dm) => {
            sqls.push("SELECT VALUE AS charset FROM NLS_DATABASE_PARAMETERS WHERE PARAMETER = 'NLS_CHARACTERSET'");
        }
        Some(Dialect::Postgresql) => {
            sqls.push("SHOW server_encoding");
            sqls.push("SELECT current_setting('server_encoding') AS charset");
        }
        Some(Dialect::Sqlserver) => {
            sqls.push("SELECT CAST(SERVERPROPERTY('Collation') AS nvarchar(128)) AS charset");
        }
        Some(Dialect::Db2) => {
            sqls.push("SELECT VALUE FROM SYSIBMADM.DBCFG WHERE NAME = 'codeset'");
        }
        None => {}
    }
    if sqls.is_empty() {
        if hint_l.contains("mysql")
            || hint_l.contains("mariadb")
            || hint_l.contains("tidb")
            || hint_l.contains("argo")
            || hint_l.contains("hive")
        {
            sqls.push("SELECT @@character_set_database AS charset");
        } else if hint_l.contains("oracle")
            || hint_l.contains("dameng")
            || hint_l == "dm"
            || hint_l.contains("oceanbase")
        {
            sqls.push("SELECT VALUE AS charset FROM NLS_DATABASE_PARAMETERS WHERE PARAMETER = 'NLS_CHARACTERSET'");
        } else if hint_l.contains("postgres") || hint_l.contains("kingbase") || hint_l.contains("gauss") {
            sqls.push("SHOW server_encoding");
        } else {
            // Try common probes; first success wins.
            sqls.push("SELECT @@character_set_database AS charset");
            sqls.push("SELECT VALUE AS charset FROM NLS_DATABASE_PARAMETERS WHERE PARAMETER = 'NLS_CHARACTERSET'");
            sqls.push("SHOW server_encoding");
        }
    }
    sqls
}

fn first_cell(rows: &[Vec<String>]) -> Option<String> {
    rows.first()?.first().cloned()
}

fn normalize_charset(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.contains("gbk")
        || lower.contains("gb2312")
        || lower.contains("gb18030")
        || lower.contains("zhs16gbk")
        || lower.contains("chinese_prc")
        || lower.contains("cp936")
    {
        "gbk".into()
    } else {
        "utf8".into()
    }
}

fn heuristic_charset(dialect: Option<&Dialect>, hint: &str) -> String {
    match dialect {
        Some(Dialect::Oracle) | Some(Dialect::Dm) => "gbk".into(),
        Some(_) => "utf8".into(),
        None => {
            let hint_l = hint.to_ascii_lowercase();
            if hint_l.contains("oracle")
                || hint_l.contains("dameng")
                || hint_l == "dm"
                || hint_l.contains("oceanbase")
            {
                "gbk".into()
            } else {
                "utf8".into()
            }
        }
    }
}

fn require_str<'a>(params: &'a Value, key: &str) -> Result<&'a str, PluginError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| PluginError::new(-32602, format!("Missing {key}")))
}

fn optional_str<'a>(params: &'a Value, key: &str) -> Option<&'a str> {
    params.get(key).and_then(Value::as_str).map(str::trim).filter(|value| !value.is_empty())
}

fn data_dir() -> Result<PathBuf, PluginError> {
    let dir = std::env::var("DBX_PLUGIN_DATA_DIR")
        .map_err(|_| PluginError::new(-32000, "DBX_PLUGIN_DATA_DIR is not set"))?;
    let path = PathBuf::from(dir);
    fs::create_dir_all(&path).map_err(|error| PluginError::new(-32000, format!("create data dir: {error}")))?;
    Ok(path)
}

fn config_path() -> Result<PathBuf, PluginError> {
    Ok(data_dir()?.join("mcp-config.json"))
}

fn load_saved_config() -> Option<McpConfig> {
    let path = config_path().ok()?;
    let raw = fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&raw).ok()?;
    let url = value.get("url")?.as_str()?.trim().to_string();
    let token = value.get("token")?.as_str()?.trim().to_string();
    if url.is_empty() || token.is_empty() {
        return None;
    }
    Some(McpConfig { url, token })
}

fn save_config(config: &McpConfig) -> Result<(), PluginError> {
    let path = config_path()?;
    let body = json!({ "url": config.url, "token": config.token });
    fs::write(path, format!("{}\n", body)).map_err(|error| PluginError::new(-32000, format!("save config: {error}")))
}

fn main() -> std::io::Result<()> {
    let metadata = PluginMetadata::new("dbx.example.db-toolkit", env!("CARGO_PKG_VERSION"));
    PluginServer::new(metadata, LineagePlugin::default()).serve()
}
