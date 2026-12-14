import { invoke } from "../../js/host.js";
import { createSearchableSelect, fillSearchableSelect } from "../../js/searchable-select.js";

function escapeHtml(value) {
  return String(value ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function fillDatalist(datalist, items) {
  datalist.innerHTML = "";
  for (const item of items) {
    const option = document.createElement("option");
    option.value = item;
    datalist.appendChild(option);
  }
}

function guessDialectFromConnection(conn) {
  const raw = String(conn?.dbType || conn?.type || conn?.dialect || "").toLowerCase();
  if (!raw) return "";

  // More specific tokens first to avoid misclassification.
  if (raw.includes("oceanbase-mysql") || raw.includes("oceanbase_mysql")) return "MYSQL";
  if (
    raw.includes("mysql") ||
    raw.includes("mariadb") ||
    raw.includes("tidb") ||
    raw.includes("goldendb") ||
    raw.includes("doris") ||
    raw.includes("starrocks") ||
    raw.includes("databend")
  ) {
    return "MYSQL";
  }
  if (raw.includes("dameng") || raw === "dm") return "DM";
  if (
    raw.includes("oracle") ||
    raw.includes("oceanbase") ||
    raw.includes("yashandb") ||
    raw.includes("oscar") ||
    raw.includes("sundb")
  ) {
    return "ORACLE";
  }
  if (
    raw.includes("postgres") ||
    raw.includes("kingbase") ||
    raw.includes("gauss") ||
    raw.includes("opengauss") ||
    raw.includes("highgo") ||
    raw.includes("uxdb") ||
    raw.includes("vastbase") ||
    raw.includes("redshift") ||
    raw.includes("greenplum") ||
    raw.includes("xugu") ||
    raw.includes("gbase8c")
  ) {
    return "POSTGRESQL";
  }
  if (raw.includes("sqlserver") || raw.includes("mssql")) return "SQLSERVER";
  if (raw.includes("db2") || raw.includes("gbase8s") || raw.includes("informix")) return "DB2";
  if (
    raw.includes("argo") ||
    raw.includes("hive") ||
    raw.includes("kyuubi") ||
    raw.includes("impala") ||
    raw.includes("spark") ||
    raw.includes("transwarp") ||
    raw.includes("kylin")
  ) {
    return "ARGODB";
  }
  return "";
}

function isMysqlFamilyDialect(dialectId) {
  const id = String(dialectId || "").toUpperCase();
  return id === "MYSQL" || id === "MARIADB" || id === "TIDB" || id === "ARGODB";
}

function parseTableNames(raw) {
  const parts = String(raw || "")
    .split(/[\n,;/]+/)
    .map((part) => part.trim())
    .filter(Boolean);
  const names = [];
  const seen = new Set();
  for (const part of parts) {
    const bare = part.includes(".") ? part.slice(part.lastIndexOf(".") + 1).trim() : part;
    if (!bare || seen.has(bare)) continue;
    seen.add(bare);
    names.push(bare);
  }
  return names;
}

function tablesToText(names) {
  return names.join("\n");
}

function tableNameKey(name) {
  return String(name || "").replace(/^["`\[]+|["`\]]+$/g, "").toLowerCase();
}

export function createDdlConvertView(root, ctx) {
  const { getCopy, setStatus, applyLocale } = ctx;
  let connections = [];
  let dialects = [];
  let lastSourceSql = "";
  let lastTargetSql = "";
  let syncingTables = false;
  let modalPreviousFocus = null;
  let pendingExecute = null;

  root.innerHTML = `
    <div class="ddl-layout">
      <section class="ddl-form ddl-form--source">
        <header class="ddl-card-title" data-i18n="ddlSourceSection">源</header>
        <div class="ddl-card-body">
          <div class="ddl-field-grid">
            <div class="field">
              <label for="ddl-connection" data-i18n="connection">连接</label>
              <div id="ddl-connection-mount"></div>
            </div>
            <div class="field">
              <label for="ddl-source-dialect" data-i18n="ddlSourceDialect">源方言</label>
              <div id="ddl-source-dialect-mount"></div>
            </div>
            <div class="field">
              <label for="ddl-database" data-i18n="database">数据库</label>
              <div id="ddl-database-mount"></div>
            </div>
            <div class="field">
              <label for="ddl-schema" data-i18n="schema">Schema</label>
              <input id="ddl-schema" list="ddl-schema-list" spellcheck="false" autocomplete="off" data-i18n-placeholder="ddlSchemaPlaceholder" />
              <datalist id="ddl-schema-list"></datalist>
            </div>
          </div>
          <div class="field ddl-tables-field">
            <div class="ddl-tables-label-row">
              <label for="ddl-tables-input" data-i18n="ddlTables">表</label>
              <span id="ddl-table-count" class="ddl-table-count" data-count="0">0</span>
            </div>
            <textarea id="ddl-tables-input" rows="5" spellcheck="false" data-i18n-placeholder="ddlTablesPlaceholder"></textarea>
            <div class="ddl-table-actions">
              <button id="ddl-refresh-tables" class="secondary" type="button" data-i18n="ddlRefreshTables">刷新表</button>
              <button id="ddl-select-all" class="secondary" type="button" data-i18n="ddlSelectAll">全选</button>
              <button id="ddl-apply-checked" class="secondary" type="button" data-i18n="ddlApplyChecked">填入输入框</button>
            </div>
            <div id="ddl-table-list" class="ddl-table-list" data-empty="1"></div>
          </div>
        </div>
      </section>

      <section class="ddl-form ddl-form--target">
        <header class="ddl-card-title" data-i18n="ddlTargetSection">目标</header>
        <div class="ddl-card-body">
          <div class="ddl-field-grid">
            <div class="field">
              <label for="ddl-target-connection" data-i18n="ddlTargetConnection">目标连接</label>
              <div id="ddl-target-connection-mount"></div>
            </div>
            <div class="field">
              <label for="ddl-target-dialect" data-i18n="ddlTargetDialect">目标方言</label>
              <div id="ddl-target-dialect-mount"></div>
            </div>
            <div class="field">
              <label for="ddl-target-schema" data-i18n="ddlTargetSchema">目标 Schema（可选）</label>
              <input id="ddl-target-schema" spellcheck="false" data-i18n-placeholder="ddlTargetSchemaPlaceholder" />
            </div>
            <div class="field ddl-field-spacer" aria-hidden="true"></div>
            <div class="field">
              <label for="ddl-length-policy" data-i18n="ddlLengthPolicy">长度策略</label>
              <div id="ddl-length-policy-mount"></div>
            </div>
            <div class="field">
              <label for="ddl-charset" data-i18n="ddlCharset">目标字符集（字节系数）</label>
              <div id="ddl-charset-mount"></div>
            </div>
          </div>
          <div class="ddl-checks">
            <label class="ddl-check">
              <input id="ddl-include-comments" type="checkbox" checked />
              <span data-i18n="ddlIncludeComments">生成注释</span>
            </label>
            <label class="ddl-check">
              <input id="ddl-quote-ids" type="checkbox" checked />
              <span data-i18n="ddlQuoteIds">引用标识符</span>
            </label>
          </div>
          <div class="ddl-convert-wrap">
            <button id="ddl-convert" class="ddl-convert-btn" type="button" data-i18n="ddlConvert">转换</button>
          </div>
          <div id="ddl-warnings" class="ddl-warnings" data-has-warnings="0">
            <h3 data-i18n="ddlWarnings">警告</h3>
            <ul id="ddl-warning-list"><li data-i18n="ddlNoWarnings">暂无</li></ul>
          </div>
        </div>
      </section>

      <section class="ddl-preview ddl-preview--source">
        <div class="ddl-toolbar">
          <strong data-i18n="ddlSourceSql">源库 DDL</strong>
          <div class="spacer"></div>
          <button id="ddl-copy-source" class="secondary" type="button" data-i18n="ddlCopy">复制</button>
          <button id="ddl-download-source" class="secondary" type="button" data-i18n="ddlDownload">导出 .sql</button>
        </div>
        <pre id="ddl-source-sql" class="ddl-sql" data-empty="1" data-i18n="ddlSqlEmpty">输入或选择表后点击转换。</pre>
      </section>

      <section class="ddl-preview ddl-preview--target">
        <div class="ddl-toolbar">
          <strong data-i18n="ddlTargetSql">目标库 DDL</strong>
          <div class="spacer"></div>
          <button id="ddl-copy-target" class="secondary" type="button" data-i18n="ddlCopy">复制</button>
          <button id="ddl-download-target" class="secondary" type="button" data-i18n="ddlDownload">导出 .sql</button>
          <button id="ddl-execute" class="ddl-execute-btn" type="button" data-i18n="ddlExecute">一键执行</button>
        </div>
        <pre id="ddl-target-sql" class="ddl-sql" data-empty="1" data-i18n="ddlSqlEmpty">输入或选择表后点击转换。</pre>
      </section>
    </div>

    <div id="ddl-execute-modal" class="ddl-modal-root" hidden>
      <div class="ddl-modal-backdrop" data-ddl-modal-dismiss></div>
      <div class="ddl-modal" role="dialog" aria-modal="true" aria-labelledby="ddl-execute-modal-title">
        <div class="ddl-modal-header">
          <h2 id="ddl-execute-modal-title" data-i18n="ddlExecuteConfirmTitle">确认执行</h2>
        </div>
        <div class="ddl-modal-body">
          <p id="ddl-execute-modal-summary" class="ddl-modal-summary"></p>
          <p id="ddl-execute-modal-alert" class="ddl-modal-alert" hidden></p>
          <ul id="ddl-execute-modal-existing" class="ddl-modal-existing" hidden></ul>
          <div id="ddl-execute-modal-log-wrap" class="ddl-modal-log-wrap" hidden>
            <strong class="ddl-modal-log-label" data-i18n="ddlExecuteLog">执行日志</strong>
            <pre id="ddl-execute-modal-log" class="ddl-modal-log"></pre>
          </div>
        </div>
        <div class="ddl-modal-footer">
          <button id="ddl-execute-cancel" class="secondary" type="button" data-i18n="ddlExecuteCancel">取消</button>
          <button id="ddl-execute-confirm" class="ddl-modal-confirm" type="button" data-i18n="ddlExecuteConfirm">确认执行</button>
        </div>
      </div>
    </div>
  `;

  const connection = createSearchableSelect(root.querySelector("#ddl-connection-mount"), { id: "ddl-connection" });
  const sourceDialect = createSearchableSelect(root.querySelector("#ddl-source-dialect-mount"), { id: "ddl-source-dialect" });
  const database = createSearchableSelect(root.querySelector("#ddl-database-mount"), { id: "ddl-database" });
  const targetConnection = createSearchableSelect(root.querySelector("#ddl-target-connection-mount"), {
    id: "ddl-target-connection",
  });
  const targetDialect = createSearchableSelect(root.querySelector("#ddl-target-dialect-mount"), { id: "ddl-target-dialect" });
  const lengthPolicy = createSearchableSelect(root.querySelector("#ddl-length-policy-mount"), { id: "ddl-length-policy" });
  const charset = createSearchableSelect(root.querySelector("#ddl-charset-mount"), { id: "ddl-charset" });

  const els = {
    connection,
    sourceDialect,
    database,
    schema: root.querySelector("#ddl-schema"),
    schemaList: root.querySelector("#ddl-schema-list"),
    tablesInput: root.querySelector("#ddl-tables-input"),
    tableCount: root.querySelector("#ddl-table-count"),
    refreshTables: root.querySelector("#ddl-refresh-tables"),
    selectAll: root.querySelector("#ddl-select-all"),
    applyChecked: root.querySelector("#ddl-apply-checked"),
    tableList: root.querySelector("#ddl-table-list"),
    targetConnection,
    targetDialect,
    targetSchema: root.querySelector("#ddl-target-schema"),
    lengthPolicy,
    charset,
    includeComments: root.querySelector("#ddl-include-comments"),
    quoteIds: root.querySelector("#ddl-quote-ids"),
    convert: root.querySelector("#ddl-convert"),
    copySource: root.querySelector("#ddl-copy-source"),
    downloadSource: root.querySelector("#ddl-download-source"),
    copyTarget: root.querySelector("#ddl-copy-target"),
    downloadTarget: root.querySelector("#ddl-download-target"),
    execute: root.querySelector("#ddl-execute"),
    sourceSql: root.querySelector("#ddl-source-sql"),
    targetSql: root.querySelector("#ddl-target-sql"),
    warnings: root.querySelector("#ddl-warnings"),
    warningList: root.querySelector("#ddl-warning-list"),
    modal: root.querySelector("#ddl-execute-modal"),
    modalSummary: root.querySelector("#ddl-execute-modal-summary"),
    modalAlert: root.querySelector("#ddl-execute-modal-alert"),
    modalExisting: root.querySelector("#ddl-execute-modal-existing"),
    modalLogWrap: root.querySelector("#ddl-execute-modal-log-wrap"),
    modalLog: root.querySelector("#ddl-execute-modal-log"),
    modalCancel: root.querySelector("#ddl-execute-cancel"),
    modalConfirm: root.querySelector("#ddl-execute-confirm"),
  };

  function currentSchema() {
    return String(els.schema.value || "").trim();
  }

  function selectedTablesFromChecklist() {
    return [...els.tableList.querySelectorAll('input[type="checkbox"]:checked')].map((input) => input.value);
  }

  function selectedTables() {
    const fromInput = parseTableNames(els.tablesInput.value);
    if (fromInput.length) return fromInput;
    return selectedTablesFromChecklist();
  }

  function updateTableCount() {
    const copy = getCopy();
    const count = selectedTables().length;
    els.tableCount.dataset.count = String(count);
    els.tableCount.textContent = typeof copy.ddlTableCount === "function" ? copy.ddlTableCount(count) : String(count);
  }

  function setSqlPane(el, sql, emptyText) {
    const text = sql || emptyText;
    el.textContent = text;
    el.dataset.empty = sql ? "0" : "1";
  }

  function renderWarnings(warnings) {
    const copy = getCopy();
    els.warningList.innerHTML = "";
    const list = Array.isArray(warnings) ? warnings : [];
    els.warnings.dataset.hasWarnings = list.length ? "1" : "0";
    if (!list.length) {
      const li = document.createElement("li");
      li.textContent = copy.ddlNoWarnings;
      els.warningList.appendChild(li);
      return;
    }
    for (const warning of list) {
      const li = document.createElement("li");
      const scope = [warning.table, warning.column].filter(Boolean).join(".");
      li.textContent = scope ? `${scope}: ${warning.message}` : warning.message;
      els.warningList.appendChild(li);
    }
  }

  function renderTableListEmpty() {
    const copy = getCopy();
    els.tableList.dataset.empty = "1";
    els.tableList.innerHTML = `<div class="ddl-table-empty">${escapeHtml(copy.ddlTableListHint || copy.noObjects)}</div>`;
  }

  function renderTableList(tables) {
    const copy = getCopy();
    els.tableList.innerHTML = "";
    if (!tables.length) {
      els.tableList.dataset.empty = "1";
      els.tableList.innerHTML = `<div class="ddl-table-empty">${escapeHtml(copy.noObjects)}</div>`;
      return;
    }
    els.tableList.dataset.empty = "0";
    const selected = new Set(parseTableNames(els.tablesInput.value));
    for (const table of tables) {
      const name = typeof table === "string" ? table : table.name || table.tableName || table.id || "";
      if (!name) continue;
      const label = document.createElement("label");
      const checked = selected.has(name) ? " checked" : "";
      label.innerHTML = `<input type="checkbox" value="${escapeHtml(name)}"${checked} /><span>${escapeHtml(name)}</span>`;
      els.tableList.appendChild(label);
    }
  }

  function writeTablesToInput(names) {
    syncingTables = true;
    els.tablesInput.value = tablesToText(names);
    syncingTables = false;
    updateTableCount();
  }

  function syncChecklistFromInput() {
    if (syncingTables) return;
    const selected = new Set(parseTableNames(els.tablesInput.value));
    els.tableList.querySelectorAll('input[type="checkbox"]').forEach((input) => {
      input.checked = selected.has(input.value);
    });
    updateTableCount();
  }

  function syncInputFromChecklist() {
    writeTablesToInput(selectedTablesFromChecklist());
  }

  function syncStaticSelects() {
    const copy = getCopy();
    fillSearchableSelect(
      els.lengthPolicy,
      [
        { value: "char", label: copy.ddlLengthChar },
        { value: "byte-coefficient", label: copy.ddlLengthByte },
      ],
      (item) => item.value,
      (item) => item.label,
      copy.ddlLengthPolicy,
    );
    if (!els.lengthPolicy.value) els.lengthPolicy.value = "char";

    fillSearchableSelect(
      els.charset,
      [
        { value: "utf8", label: "utf8" },
        { value: "gbk", label: "gbk" },
      ],
      (item) => item.value,
      (item) => item.label,
      copy.ddlCharset,
    );
    if (!els.charset.value) els.charset.value = "utf8";
  }

  async function loadDialects() {
    const result = await invoke("ddl/dialects");
    dialects = Array.isArray(result?.dialects) ? result.dialects : [];
    const copy = getCopy();
    fillSearchableSelect(els.sourceDialect, dialects, (d) => d.id, (d) => d.name, copy.ddlSelectDialect);
    fillSearchableSelect(els.targetDialect, dialects, (d) => d.id, (d) => d.name, copy.ddlSelectDialect);
    if (!els.targetDialect.value && dialects.some((d) => d.id === "ORACLE")) {
      els.targetDialect.value = "ORACLE";
    }
  }

  async function loadConnections() {
    const copy = getCopy();
    setStatus(copy.loadingConnections);
    const result = await invoke("mcp/listConnections");
    const all = Array.isArray(result?.connections) ? result.connections : Array.isArray(result) ? result : [];
    connections = all;
    fillSearchableSelect(
      els.connection,
      connections,
      (item) => item.id,
      (item) => item.name || item.id,
      copy.selectConnection,
    );
    fillSearchableSelect(
      els.targetConnection,
      connections,
      (item) => item.id,
      (item) => item.name || item.id,
      copy.ddlSelectTargetConnection || copy.selectConnection,
    );
    setStatus(copy.ddlLoadedConnections(connections.length));
  }

  function applyCharsetAndPolicy(charsetValue, lengthPolicyValue) {
    const charsetNext = charsetValue === "gbk" ? "gbk" : "utf8";
    els.charset.value = charsetNext;
    const policy =
      lengthPolicyValue || (charsetNext === "gbk" ? "byte-coefficient" : "char");
    if (policy === "byte-coefficient" || policy === "char") {
      els.lengthPolicy.value = policy;
    }
  }

  async function matchTargetFromConnection() {
    const copy = getCopy();
    const conn = connections.find((item) => item.id === els.targetConnection.value);
    if (!conn) {
      els.targetSchema.value = "";
      return;
    }
    const guessed = guessDialectFromConnection(conn);
    if (guessed && dialects.some((d) => d.id === guessed)) {
      els.targetDialect.value = guessed;
    } else {
      els.targetDialect.value = "";
    }
    const dialect = els.targetDialect.value || guessed || "";
    const dbHint = String(conn.database || "").trim();
    if (dbHint) {
      els.targetSchema.value = dbHint;
    }

    if (!dialect) {
      setStatus(copy.ddlDialectUnrecognized || copy.ddlSelectDialect, "warn");
    } else {
      setStatus(copy.ddlMatchingTarget || copy.ddlReady);
    }
    try {
      if (!dbHint) {
        const schemaResult = await invoke("mcp/listSchemas", {
          connectionId: els.targetConnection.value,
          database: null,
        });
        const schemas = Array.isArray(schemaResult?.schemas)
          ? schemaResult.schemas.map(String).filter(Boolean)
          : [];
        if (schemas.length === 1) {
          els.targetSchema.value = schemas[0];
        }
      }
      const detected = await invoke("mcp/detectCharset", {
        connectionId: els.targetConnection.value,
        database: dbHint || els.targetSchema.value || null,
        dialect,
        dbType: conn.dbType || conn.type || "",
      });
      applyCharsetAndPolicy(detected?.charset, detected?.lengthPolicy);
      setStatus(copy.ddlTargetMatched || copy.ddlReady);
    } catch (error) {
      const fallbackCharset =
        dialect === "ORACLE" || dialect === "DM" ? "gbk" : "utf8";
      applyCharsetAndPolicy(fallbackCharset, null);
      setStatus(error.message || String(error), "warn");
    }
  }

  async function loadDatabases() {
    const copy = getCopy();
    if (!els.connection.value) return;
    setStatus(copy.loadingDatabases);
    const result = await invoke("mcp/listDatabases", { connectionId: els.connection.value });
    const databases = Array.isArray(result?.databases) ? result.databases : [];
    fillSearchableSelect(
      els.database,
      databases,
      (item) => (typeof item === "string" ? item : item.name || item.id),
      (item) => (typeof item === "string" ? item : item.name || item.id),
      copy.selectDatabase,
    );
    setStatus(copy.ddlReady);
  }

  function maybeFallbackMysqlSchema(schemas) {
    const db = String(els.database.value || "").trim();
    if (schemas.length) return schemas;
    if (!db) return schemas;
    if (isMysqlFamilyDialect(els.sourceDialect.value)) return [db];
    return schemas;
  }

  async function loadSchemas() {
    const copy = getCopy();
    if (!els.connection.value) return;
    const previous = currentSchema();
    setStatus(copy.loadingSchemas);
    const result = await invoke("mcp/listSchemas", {
      connectionId: els.connection.value,
      database: els.database.value || null,
    });
    let schemas = Array.isArray(result?.schemas) ? result.schemas.map(String).filter(Boolean) : [];
    schemas = maybeFallbackMysqlSchema(schemas);
    fillDatalist(els.schemaList, schemas);
    if (previous && (schemas.includes(previous) || previous === els.database.value)) {
      els.schema.value = previous;
    } else if (schemas.length === 1) {
      els.schema.value = schemas[0];
    } else if (!previous && isMysqlFamilyDialect(els.sourceDialect.value) && els.database.value) {
      els.schema.value = els.database.value;
    }
    setStatus(copy.ddlReady);
  }

  async function refreshTables() {
    const copy = getCopy();
    if (!els.connection.value) {
      setStatus(copy.needConnection, "error");
      return;
    }
    const schema = currentSchema();
    if (!schema) {
      setStatus(copy.ddlNeedSchema, "error");
      return;
    }
    setStatus(copy.loadingObjects);
    const result = await invoke("mcp/listTables", {
      connectionId: els.connection.value,
      database: els.database.value || null,
      schema,
      objectType: "TABLE",
    });
    const tables = Array.isArray(result?.tables) ? result.tables : [];
    renderTableList(tables);
    updateTableCount();
    setStatus(copy.loadedObjects(tables.length, "TABLE"));
  }

  async function convert() {
    const copy = getCopy();
    const tables = selectedTables();
    if (!els.connection.value) {
      setStatus(copy.needConnection, "error");
      return;
    }
    if (!els.sourceDialect.value || !els.targetDialect.value) {
      setStatus(copy.ddlNeedDialects, "error");
      return;
    }
    const schema = currentSchema();
    if (!schema) {
      setStatus(copy.ddlNeedSchema, "error");
      return;
    }
    if (!tables.length) {
      setStatus(copy.ddlNeedTables, "error");
      return;
    }
    els.convert.disabled = true;
    setStatus(copy.ddlConverting);
    try {
      const result = await invoke(
        "ddl/convert",
        {
          connectionId: els.connection.value,
          database: els.database.value || null,
          schema,
          tables,
          sourceDialect: els.sourceDialect.value,
          targetDialect: els.targetDialect.value,
          targetSchema: els.targetSchema.value || null,
          lengthPolicy: els.lengthPolicy.value,
          targetCharset: els.charset.value,
          includeComments: els.includeComments.checked,
          quoteIdentifiers: els.quoteIds.checked,
        },
        180000,
      );
      lastSourceSql = result?.sourceSql || "";
      lastTargetSql = result?.sql || "";
      setSqlPane(els.sourceSql, lastSourceSql, copy.ddlSqlEmpty);
      setSqlPane(els.targetSql, lastTargetSql, copy.ddlSqlEmpty);
      renderWarnings(result?.warnings || []);
      const warnCount = Array.isArray(result?.warnings) ? result.warnings.length : 0;
      setStatus(copy.ddlConverted(tables.length, warnCount));
    } finally {
      els.convert.disabled = false;
    }
  }

  async function copyText(sql) {
    const copy = getCopy();
    if (!sql) {
      setStatus(copy.ddlSqlEmpty, "error");
      return;
    }
    await navigator.clipboard.writeText(sql);
    setStatus(copy.ddlCopied);
  }

  function downloadText(sql, side) {
    const copy = getCopy();
    if (!sql) {
      setStatus(copy.ddlSqlEmpty, "error");
      return;
    }
    const dialect = side === "source" ? els.sourceDialect.value : els.targetDialect.value;
    const blob = new Blob([sql], { type: "text/plain;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `ddl-${side}-${dialect || "sql"}.sql`;
    a.click();
    URL.revokeObjectURL(url);
    setStatus(copy.ddlDownloaded);
  }

  function targetConnectionMeta() {
    return connections.find((item) => item.id === els.targetConnection.value) || null;
  }

  function targetDatabaseForExecute() {
    const conn = targetConnectionMeta();
    const fromConn = String(conn?.database || "").trim();
    if (fromConn) return fromConn;
    const schema = String(els.targetSchema.value || "").trim();
    if (schema && isMysqlFamilyDialect(els.targetDialect.value)) return schema;
    return schema || null;
  }

  function clearExecuteLog() {
    els.modalLog.textContent = "";
    els.modalLogWrap.hidden = true;
  }

  function setExecuteLog(text, { error = false } = {}) {
    const value = String(text || "").trim();
    if (!value) {
      clearExecuteLog();
      return;
    }
    els.modalLogWrap.hidden = false;
    els.modalLog.textContent = value;
    els.modalLogWrap.classList.toggle("is-error", !!error);
    const label = els.modalLogWrap.querySelector(".ddl-modal-log-label");
    if (label) label.textContent = getCopy().ddlExecuteLog;
  }

  function closeExecuteModal() {
    if (els.modal.hidden) return;
    els.modal.hidden = true;
    pendingExecute = null;
    clearExecuteLog();
    if (modalPreviousFocus && typeof modalPreviousFocus.focus === "function") {
      modalPreviousFocus.focus();
    }
    modalPreviousFocus = null;
  }

  function openExecuteModal({ tables, existing, connectionName, schema }) {
    const copy = getCopy();
    const blocked = existing.length > 0;
    pendingExecute = { tables, existing, blocked };
    clearExecuteLog();
    els.modalSummary.innerHTML = (copy.ddlExecuteConfirmBody || "")
      .replace("{connection}", `<strong>${escapeHtml(connectionName)}</strong>`)
      .replace("{schema}", `<strong>${escapeHtml(schema || "—")}</strong>`)
      .replace("{count}", `<strong>${tables.length}</strong>`);

    if (blocked) {
      els.modalAlert.hidden = false;
      els.modalAlert.textContent = copy.ddlExecuteBlocked;
      els.modalExisting.hidden = false;
      els.modalExisting.innerHTML = existing.map((name) => `<li>${escapeHtml(name)}</li>`).join("");
    } else {
      els.modalAlert.hidden = true;
      els.modalAlert.textContent = "";
      els.modalExisting.hidden = true;
      els.modalExisting.innerHTML = "";
    }

    els.modalConfirm.disabled = blocked;
    els.modalConfirm.textContent = copy.ddlExecuteConfirm;
    els.modalCancel.textContent = copy.ddlExecuteCancel;
    root.querySelector("#ddl-execute-modal-title").textContent = copy.ddlExecuteConfirmTitle;

    modalPreviousFocus = document.activeElement;
    els.modal.hidden = false;
    (blocked ? els.modalCancel : els.modalConfirm).focus();
  }

  async function checkExistingTables(tables) {
    const schema = String(els.targetSchema.value || "").trim();
    const database = targetDatabaseForExecute();
    const result = await invoke("mcp/listTables", {
      connectionId: els.targetConnection.value,
      database: database || null,
      schema: schema || null,
      objectType: "TABLE",
    });
    const remote = Array.isArray(result?.tables) ? result.tables : [];
    const remoteKeys = new Set(
      remote
        .map((table) => (typeof table === "string" ? table : table.name || table.tableName || table.id || ""))
        .filter(Boolean)
        .map(tableNameKey),
    );
    const existing = [];
    const missing = [];
    for (const name of tables) {
      if (remoteKeys.has(tableNameKey(name))) existing.push(name);
      else missing.push(name);
    }
    return { existing, missing };
  }

  async function prepareExecute() {
    const copy = getCopy();
    if (!lastTargetSql) {
      setStatus(copy.ddlSqlEmpty, "error");
      return;
    }
    if (!els.targetConnection.value) {
      setStatus(copy.ddlNeedTargetConnection || copy.needConnection, "error");
      return;
    }
    const tables = selectedTables();
    if (!tables.length) {
      setStatus(copy.ddlNeedTables, "error");
      return;
    }
    els.execute.disabled = true;
    setStatus(copy.ddlCheckingTables || copy.ddlReady);
    try {
      const { existing } = await checkExistingTables(tables);
      const conn = targetConnectionMeta();
      openExecuteModal({
        tables,
        existing,
        connectionName: conn?.name || els.targetConnection.value,
        schema: String(els.targetSchema.value || "").trim(),
      });
      setStatus(copy.ddlReady);
    } finally {
      els.execute.disabled = false;
    }
  }

  async function confirmExecute() {
    const copy = getCopy();
    if (!pendingExecute || pendingExecute.blocked) return;
    if (!lastTargetSql || !els.targetConnection.value) return;
    const tableCount = pendingExecute.tables?.length || selectedTables().length;
    els.modalConfirm.disabled = true;
    els.execute.disabled = true;
    setExecuteLog(copy.ddlExecuting);
    setStatus(copy.ddlExecuting);
    try {
      const result = await invoke(
        "ddl/execute",
        {
          connectionId: els.targetConnection.value,
          database: targetDatabaseForExecute(),
          sql: lastTargetSql,
        },
        180000,
      );
      closeExecuteModal();
      setStatus(copy.ddlExecuted(tableCount));
    } catch (error) {
      const message = error?.message || String(error);
      setExecuteLog(message, { error: true });
      els.modalConfirm.disabled = false;
      setStatus(copy.ddlExecuteFailed ? `${copy.ddlExecuteFailed}: ${message}` : message, "error");
    } finally {
      els.execute.disabled = false;
    }
  }

  function onModalKeydown(event) {
    if (els.modal.hidden) return;
    if (event.key === "Escape") {
      event.preventDefault();
      closeExecuteModal();
    }
  }

  els.connection.addEventListener("change", async () => {
    const copy = getCopy();
    const conn = connections.find((item) => item.id === els.connection.value);
    const guessed = guessDialectFromConnection(conn);
    if (guessed && dialects.some((d) => d.id === guessed)) {
      els.sourceDialect.value = guessed;
    } else {
      els.sourceDialect.value = "";
      if (els.connection.value) {
        setStatus(copy.ddlDialectUnrecognized || copy.ddlSelectDialect, "warn");
      }
    }
    els.database.setOptions([], copy.selectDatabase);
    els.schema.value = "";
    fillDatalist(els.schemaList, []);
    renderTableListEmpty();
    updateTableCount();
    try {
      await loadDatabases();
      await loadSchemas();
    } catch (error) {
      setStatus(error.message || String(error), "error");
    }
  });
  els.targetConnection.addEventListener("change", () => {
    matchTargetFromConnection().catch((error) => setStatus(error.message || String(error), "error"));
  });
  els.database.addEventListener("change", () => {
    if (isMysqlFamilyDialect(els.sourceDialect.value) && els.database.value && !currentSchema()) {
      els.schema.value = els.database.value;
    }
    loadSchemas().catch((error) => setStatus(error.message || String(error), "error"));
  });
  els.sourceDialect.addEventListener("change", () => {
    if (isMysqlFamilyDialect(els.sourceDialect.value) && els.database.value && !currentSchema()) {
      els.schema.value = els.database.value;
    }
  });
  els.refreshTables.addEventListener("click", () => {
    refreshTables().catch((error) => setStatus(error.message || String(error), "error"));
  });
  els.selectAll.addEventListener("click", () => {
    els.tableList.querySelectorAll('input[type="checkbox"]').forEach((input) => {
      input.checked = true;
    });
    syncInputFromChecklist();
  });
  els.applyChecked.addEventListener("click", () => {
    syncInputFromChecklist();
  });
  els.tableList.addEventListener("change", (event) => {
    if (event.target?.matches?.('input[type="checkbox"]')) {
      syncInputFromChecklist();
    }
  });
  els.tablesInput.addEventListener("input", () => {
    syncChecklistFromInput();
  });
  els.convert.addEventListener("click", () => {
    convert().catch((error) => {
      els.convert.disabled = false;
      setStatus(error.message || String(error), "error");
    });
  });
  els.copySource.addEventListener("click", () => {
    copyText(lastSourceSql).catch((error) => setStatus(error.message || String(error), "error"));
  });
  els.copyTarget.addEventListener("click", () => {
    copyText(lastTargetSql).catch((error) => setStatus(error.message || String(error), "error"));
  });
  els.downloadSource.addEventListener("click", () => downloadText(lastSourceSql, "source"));
  els.downloadTarget.addEventListener("click", () => downloadText(lastTargetSql, "target"));
  els.execute.addEventListener("click", () => {
    prepareExecute().catch((error) => {
      els.execute.disabled = false;
      setStatus(error.message || String(error), "error");
    });
  });
  els.modalCancel.addEventListener("click", () => closeExecuteModal());
  els.modalConfirm.addEventListener("click", () => {
    confirmExecute().catch((error) => {
      const message = error?.message || String(error);
      setExecuteLog(message, { error: true });
      setStatus(getCopy().ddlExecuteFailed ? `${getCopy().ddlExecuteFailed}: ${message}` : message, "error");
    });
  });
  els.modal.addEventListener("click", (event) => {
    if (event.target?.matches?.("[data-ddl-modal-dismiss]")) closeExecuteModal();
  });
  document.addEventListener("keydown", onModalKeydown);

  async function boot() {
    applyLocale();
    syncStaticSelects();
    renderTableListEmpty();
    updateTableCount();
    await loadDialects();
    try {
      await loadConnections();
    } catch (error) {
      setStatus(error.message || String(error), "error");
    }
  }

  boot().catch((error) => setStatus(error.message || String(error), "error"));

  return {
    unmount() {
      document.removeEventListener("keydown", onModalKeydown);
      closeExecuteModal();
    },
    async onMcpReady() {
      await loadConnections();
    },
  };
}
