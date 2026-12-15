# DB Toolkit (example plugin)

A **database derivative toolkit** for DBX Desktop: object lineage and cross-database **DDL structure conversion**, without changing DBX core code.

The sandboxed UI talks to a Rust sidecar. The sidecar is an MCP client against Desktop **Streamable HTTP MCP** (`http://127.0.0.1:5225/mcp` by default), then runs SQL through `dbx_execute_query`.

- **Lineage**: Rust port of arisk’s `buildFullLineageGraph` (BFS + `reads` / `writes` / `view_depends`), using `ALL_DEPENDENCIES`.
- **DDL Convert**: DataAssets `TypeMapping` / `TypeProperties` rules (all dialect pairs), with DBX-style `CREATE TABLE` (NOT NULL / PK / comments). Length uses a CHAR main path (`(n CHAR)` on Oracle/Dameng); DataAssets `编码系数` / `系数转换` templates still scale when marked. Preview / export / one-click execute on the target connection (no indexes/FKs). Batch statement failures from MCP are surfaced in the confirm dialog (not reported as success).

## Prerequisites

1. DBX Desktop is running.
2. **Settings → MCP → HTTP Service** is enabled; copy the URL and Bearer token from that page.
3. MCP tool allowlist includes (or is empty / unrestricted):
   - `dbx_list_connections`
   - `dbx_list_databases`
   - `dbx_list_tables`
   - `dbx_list_routines` (optional; falls back to `ALL_OBJECTS`)
   - `dbx_execute_query`
   - `dbx_execute_batch` (required for DDL one-click execute)
4. Connections used by a tool are in the MCP connection allowlist.
5. For lineage: the DB user can read `ALL_DEPENDENCIES`, `ALL_TAB_COMMENTS`, and `ALL_OBJECTS`.
6. For DDL convert: the source user can read information_schema / catalog metadata for the selected dialect.

**Never commit a Bearer token.** Tokens are stored only under the plugin data directory (`DBX_PLUGIN_DATA_DIR`). Rotate the token in Desktop settings if it was pasted into chat or logs.

## Build an unsigned package

From the DBX repository root:

```bash
node plugins/examples/db-toolkit/package.mjs
```

Output:

```text
plugins/examples/db-toolkit/dist/
  dbx.example.db-toolkit-1.0.10-<target>.dbxp
  dbx.example.db-toolkit-1.0.10-<target>.artifact.json
```

In DBX **Plugin Center**:

1. Turn on **允许安装未签名开发包** / **Allow unsigned development packages** (manual `.dbxp` only; marketplace stays signed).
2. Install `dist/dbx.example.db-toolkit-1.0.10-<target>.dbxp`.

Without that switch you get: `Plugin package must have a trusted Ed25519 signature`.

If you previously installed `dbx.example.object-lineage`, uninstall it first (plugin id changed).

Package smoke (builds the `.dbxp` and checks the file exists):

```bash
node plugins/examples/db-toolkit/smoke.mjs
```

## Use

1. Open **DB Toolkit** / **数据库工具箱** (command palette or plugin workbench).
2. Open **Settings** (top right) → paste MCP URL + Bearer token → **Save** → **Test**.

### Lineage

1. Pick an Oracle / OceanBase-Oracle connection → database → schema → object type → **Refresh objects**.
2. Set **level** (1–10) and **scope** (`both` / `upstream` / `downstream`).
3. Click **Query lineage** → switch Graph / Table views.

### DDL Convert

1. Open the **DDL Convert** / **DDL 转换** tab.
2. Pick source connection, source dialect, database, schema → **Refresh tables** → select tables.
3. Pick target dialect (Dameng uses Oracle mapping + `(n CHAR)` emit). Optional: target schema, target charset (for coefficient templates), comments / quoting.
4. Click **Convert** → preview SQL, review warnings, **Copy** / **Export .sql**, or **Execute** on the target connection (confirm dialog; failures stay open with an execution log).

Supported mapping pairs (from embedded `assets/ddl/TypeMapping.json`): MySQL / Oracle / PostgreSQL / SQL Server / DB2 / ArgoDB (all directions). Dameng is a target emit variant of Oracle.

### Sidecar RPC

| Method | Purpose |
|--------|---------|
| `mcp/configure` | Persist URL + token |
| `mcp/getConfig` | URL + whether token is saved (token never returned) |
| `mcp/test` | `tools/list` handshake |
| `mcp/listConnections` | `dbx_list_connections` |
| `mcp/listDatabases` | `dbx_list_databases` |
| `mcp/listSchemas` | Schema list via SQL helper |
| `mcp/listTables` | `dbx_list_tables` |
| `mcp/listRoutines` | `dbx_list_routines` or SQL fallback |
| `lineage/query` | Build `{ nodes, edges, truncated, warnings }` |
| `ddl/dialects` | Dialects, pair keys, length policies |
| `ddl/inspect` | Read table IR via MCP |
| `ddl/convert` | Convert IR or inspect+convert → SQL preview |
| `ddl/execute` | Run target DDL via `dbx_execute_batch` (statement failures returned as errors) |

### Write targets

V1 uses the arisk **`SP_{TABLE}`** naming convention only (no `DM.DATA_MGR_PROCEDURE_LIST` catalog).

## Differences vs arisk

| Item | arisk | This plugin |
|------|-------|-------------|
| Connection source | App-configured proc DB | MCP lists host connections |
| Entry | Proc registry UI | In-plugin connection + object pickers |
| Persist | `ARISK_PROC_LINEAGE*` saved mode | Live only |
| Write targets | Catalog + `SP_` | `SP_` only |
| Extra nodes | Biz system / index / app page | None |
| Render | AntV G6 | SVG + HTML table |
| Dict views | `DBA_DEPENDENCIES` | `ALL_DEPENDENCIES` |

## Files

```text
db-toolkit/
├── manifest.json
├── assets/
│   ├── plugin.svg
│   └── ddl/                 # TypeMapping.json + TypeProperties.json
├── backend/                 # Rust sidecar (MCP + lineage + ddl convert)
│   └── src/ddl/             # IR, mapping, rules, emitters, inspect
├── ui/
│   ├── index.html           # shell (header, tabs, MCP modal)
│   ├── css/                 # shell styles
│   ├── js/                  # boot, i18n, host, MCP settings
│   └── tools/
│       ├── lineage/
│       └── ddl-convert/
├── package.mjs
├── smoke.mjs
└── README.md
```
