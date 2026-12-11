import { invoke } from "../../js/host.js";
import { createSearchableSelect, fillSearchableSelect } from "../../js/searchable-select.js";

const ORACLE_TYPES = new Set(["oracle", "oceanbase-oracle"]);

function escapeHtml(value) {
  return String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function normalizeFilter(text) {
  return String(text || "")
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "");
}

function filterGraph(graph, query) {
  const nodes = Array.isArray(graph?.nodes) ? graph.nodes : [];
  const edges = Array.isArray(graph?.edges) ? graph.edges : [];
  const q = normalizeFilter(query);
  if (!q) {
    return { nodes, edges, totalNodes: nodes.length, matchedNodes: nodes.length };
  }

  const nodeMap = new Map(nodes.map((node) => [node.id, node]));
  const matchedIds = new Set();
  for (const node of nodes) {
    const hay = `${node.label || ""} ${node.id || ""} ${node.type || ""}`;
    if (normalizeFilter(hay).includes(q)) matchedIds.add(node.id);
  }
  for (const edge of edges) {
    const source = nodeMap.get(edge.source);
    const target = nodeMap.get(edge.target);
    const edgeHay = `${edge.relationType || ""} ${source?.label || edge.source || ""} ${
      target?.label || edge.target || ""
    }`;
    if (normalizeFilter(edgeHay).includes(q)) {
      matchedIds.add(edge.source);
      matchedIds.add(edge.target);
    }
  }

  const keptNodes = nodes.filter((node) => matchedIds.has(node.id));
  const keptEdges = edges.filter((edge) => matchedIds.has(edge.source) && matchedIds.has(edge.target));
  return {
    nodes: keptNodes,
    edges: keptEdges,
    totalNodes: nodes.length,
    matchedNodes: keptNodes.length,
  };
}

function renderLineageGraph(container, graph, copy) {
  container.innerHTML = "";
  const nodes = Array.isArray(graph?.nodes) ? graph.nodes : [];
  const edges = Array.isArray(graph?.edges) ? graph.edges : [];
  if (!nodes.length) {
    container.innerHTML = `<div class="lin-empty">${escapeHtml(copy.lineageFilterEmpty || copy.noNodes)}</div>`;
    return;
  }
  const levels = new Map();
  for (const node of nodes) {
    const level = typeof node.level === "number" ? node.level : 0;
    if (!levels.has(level)) levels.set(level, []);
    levels.get(level).push(node);
  }
  const sortedLevels = [...levels.keys()].sort((a, b) => b - a);
  const colWidth = 220;
  const rowHeight = 56;
  const marginX = 40;
  const marginY = 36;
  const positions = new Map();
  let maxRows = 1;
  sortedLevels.forEach((level, col) => {
    const group = levels.get(level);
    maxRows = Math.max(maxRows, group.length);
    group.forEach((node, row) => {
      positions.set(node.id, { x: marginX + col * colWidth, y: marginY + row * rowHeight, node });
    });
  });
  const width = marginX * 2 + Math.max(sortedLevels.length, 1) * colWidth;
  const height = marginY * 2 + maxRows * rowHeight;
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("class", "lineage");
  svg.setAttribute("viewBox", `0 0 ${width} ${height}`);
  svg.setAttribute("width", String(width));
  svg.setAttribute("height", String(height));
  for (const edge of edges) {
    const from = positions.get(edge.source);
    const to = positions.get(edge.target);
    if (!from || !to) continue;
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    const x1 = from.x + 160;
    const y1 = from.y + 18;
    const x2 = to.x;
    const y2 = to.y + 18;
    const mid = (x1 + x2) / 2;
    path.setAttribute("d", `M ${x1} ${y1} C ${mid} ${y1}, ${mid} ${y2}, ${x2} ${y2}`);
    path.setAttribute("class", `edge ${edge.relationType || ""}`);
    svg.appendChild(path);
  }
  for (const { x, y, node } of positions.values()) {
    const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
    g.setAttribute("class", `node node-${node.type || "table"}`);
    const rect = document.createElementNS("http://www.w3.org/2000/svg", "rect");
    rect.setAttribute("x", String(x));
    rect.setAttribute("y", String(y));
    rect.setAttribute("rx", "10");
    rect.setAttribute("width", "160");
    rect.setAttribute("height", "36");
    const text = document.createElementNS("http://www.w3.org/2000/svg", "text");
    text.setAttribute("x", String(x + 10));
    text.setAttribute("y", String(y + 22));
    text.textContent = (node.label || node.id || "").slice(0, 22);
    const title = document.createElementNS("http://www.w3.org/2000/svg", "title");
    title.textContent = `${node.type || ""} ${node.label || node.id || ""}`;
    g.appendChild(rect);
    g.appendChild(text);
    g.appendChild(title);
    svg.appendChild(g);
  }
  container.appendChild(svg);
}

function renderLineageTable(container, graph, copy) {
  container.innerHTML = "";
  const nodes = Array.isArray(graph?.nodes) ? graph.nodes : [];
  const edges = Array.isArray(graph?.edges) ? graph.edges : [];
  if (!nodes.length) {
    container.innerHTML = `<div class="lin-empty">${escapeHtml(copy.lineageFilterEmpty || copy.noNodes)}</div>`;
    return;
  }
  const nodeMap = new Map(nodes.map((node) => [node.id, node]));
  const table = document.createElement("table");
  table.className = "lineage-table";
  table.innerHTML = `<thead><tr>
    <th>${escapeHtml(copy.source)}</th>
    <th>${escapeHtml(copy.relation)}</th>
    <th>${escapeHtml(copy.target)}</th>
    <th>${escapeHtml(copy.sourceType)}</th>
    <th>${escapeHtml(copy.targetType)}</th>
    <th>${escapeHtml(copy.levelSrc)}</th>
    <th>${escapeHtml(copy.levelTgt)}</th>
  </tr></thead>`;
  const tbody = document.createElement("tbody");
  const rows = edges.length
    ? edges
    : nodes.map((node) => ({ source: node.id, target: node.id, relationType: "(node)" }));
  for (const edge of rows) {
    const source = nodeMap.get(edge.source);
    const target = nodeMap.get(edge.target);
    const tr = document.createElement("tr");
    tr.innerHTML = `
      <td>${escapeHtml(source?.label || edge.source || "")}</td>
      <td>${escapeHtml(edge.relationType || "")}</td>
      <td>${escapeHtml(target?.label || edge.target || "")}</td>
      <td>${escapeHtml(source?.type || "")}</td>
      <td>${escapeHtml(target?.type || "")}</td>
      <td>${source?.level ?? ""}</td>
      <td>${target?.level ?? ""}</td>
    `;
    tbody.appendChild(tr);
  }
  table.appendChild(tbody);
  container.appendChild(table);
}

export function createLineageView(root, ctx) {
  const { getCopy, setStatus, applyLocale } = ctx;
  let connections = [];
  let lastGraph = null;
  let viewMode = "graph";
  let filterQuery = "";

  root.innerHTML = `
    <div class="lin-layout">
      <section class="lin-form">
        <header class="lin-card-title" data-i18n="lineageSection">对象</header>
        <div class="lin-card-body">
          <div class="lin-field-grid">
            <div class="field">
              <label for="lin-connection" data-i18n="connection">连接</label>
              <div id="lin-connection-mount"></div>
            </div>
            <div class="field">
              <label for="lin-database" data-i18n="database">数据库</label>
              <div id="lin-database-mount"></div>
            </div>
            <div class="field">
              <label for="lin-schema" data-i18n="schema">Schema / 所有者</label>
              <div id="lin-schema-mount"></div>
            </div>
            <div class="field">
              <label for="lin-object-type" data-i18n="objectType">类型</label>
              <div id="lin-object-type-mount"></div>
            </div>
            <div class="field lin-object-field">
              <label for="lin-object-name" data-i18n="objectName">对象</label>
              <div class="lin-object-row">
                <div id="lin-object-name-mount"></div>
                <button id="lin-refresh-objects" class="secondary" type="button" data-i18n="refreshObjects">刷新对象</button>
              </div>
            </div>
          </div>
          <div class="lin-toolbar">
            <div class="field field--level">
              <label for="lin-level"><span data-i18n="level">层级</span> <span id="lin-level-value">3</span></label>
              <input id="lin-level" type="range" min="1" max="10" value="3" />
            </div>
            <div class="field" style="min-width: 160px">
              <label for="lin-scope" data-i18n="scope">范围</label>
              <div id="lin-scope-mount"></div>
            </div>
            <div class="spacer"></div>
            <button id="lin-query" class="lin-query-btn" type="button" data-i18n="query">查询血缘</button>
          </div>
        </div>
      </section>

      <section class="lin-result">
        <div class="lin-result-toolbar">
          <strong data-i18n="lineageResult">血缘结果</strong>
          <div class="lin-filter-wrap">
            <input
              id="lin-filter"
              type="search"
              spellcheck="false"
              autocomplete="off"
              data-i18n-placeholder="lineageFilter"
              placeholder="筛选节点 / 关系…"
            />
            <span id="lin-hit-count" class="lin-hit-count" data-active="0">0</span>
          </div>
          <div class="spacer"></div>
          <div class="lin-segmented">
            <button id="lin-view-graph" class="active" type="button" data-i18n="viewGraph">图</button>
            <button id="lin-view-table" type="button" data-i18n="viewTable">表</button>
          </div>
        </div>
        <div class="lin-canvas">
          <div id="lin-graph-wrap" class="lin-graph-wrap">
            <div class="lin-empty" data-i18n="lineageEmptyHint">选择对象后查询血缘。</div>
          </div>
          <div id="lin-table-wrap" class="lin-table-wrap hidden"></div>
        </div>
      </section>
    </div>
  `;

  const connection = createSearchableSelect(root.querySelector("#lin-connection-mount"), {
    id: "lin-connection",
  });
  const database = createSearchableSelect(root.querySelector("#lin-database-mount"), {
    id: "lin-database",
  });
  const schema = createSearchableSelect(root.querySelector("#lin-schema-mount"), {
    id: "lin-schema",
  });
  const objectType = createSearchableSelect(root.querySelector("#lin-object-type-mount"), {
    id: "lin-object-type",
  });
  const objectName = createSearchableSelect(root.querySelector("#lin-object-name-mount"), {
    id: "lin-object-name",
  });
  const scope = createSearchableSelect(root.querySelector("#lin-scope-mount"), {
    id: "lin-scope",
  });

  const els = {
    connection,
    database,
    schema,
    objectType,
    objectName,
    scope,
    refreshObjects: root.querySelector("#lin-refresh-objects"),
    level: root.querySelector("#lin-level"),
    levelValue: root.querySelector("#lin-level-value"),
    query: root.querySelector("#lin-query"),
    filter: root.querySelector("#lin-filter"),
    hitCount: root.querySelector("#lin-hit-count"),
    viewGraph: root.querySelector("#lin-view-graph"),
    viewTable: root.querySelector("#lin-view-table"),
    graphWrap: root.querySelector("#lin-graph-wrap"),
    tableWrap: root.querySelector("#lin-table-wrap"),
  };

  function selectedConnection() {
    return connections.find((item) => item.id === els.connection.value) || null;
  }

  function updateHitCount(matched, total) {
    const copy = getCopy();
    const active = Boolean(filterQuery.trim());
    els.hitCount.dataset.active = active ? "1" : "0";
    if (typeof copy.lineageHitCount === "function") {
      els.hitCount.textContent = copy.lineageHitCount(matched, total);
    } else {
      els.hitCount.textContent = active ? `${matched} / ${total}` : String(total);
    }
  }

  function renderCurrentView() {
    const copy = getCopy();
    if (!lastGraph) {
      els.graphWrap.innerHTML = `<div class="lin-empty">${escapeHtml(copy.lineageEmptyHint || copy.noNodes)}</div>`;
      els.tableWrap.innerHTML = "";
      updateHitCount(0, 0);
      return;
    }
    const filtered = filterGraph(lastGraph, filterQuery);
    updateHitCount(filtered.matchedNodes, filtered.totalNodes);
    const viewGraph = { nodes: filtered.nodes, edges: filtered.edges };
    if (viewMode === "graph") {
      els.graphWrap.classList.remove("hidden");
      els.tableWrap.classList.add("hidden");
      renderLineageGraph(els.graphWrap, viewGraph, copy);
    } else {
      els.tableWrap.classList.remove("hidden");
      els.graphWrap.classList.add("hidden");
      renderLineageTable(els.tableWrap, viewGraph, copy);
    }
  }

  function setView(mode) {
    viewMode = mode;
    els.viewGraph.classList.toggle("active", mode === "graph");
    els.viewTable.classList.toggle("active", mode === "table");
    renderCurrentView();
  }

  function fillStaticSelects() {
    const copy = getCopy();
    fillSearchableSelect(
      els.objectType,
      [
        { value: "PROCEDURE", label: "PROCEDURE" },
        { value: "TABLE", label: "TABLE" },
        { value: "VIEW", label: "VIEW" },
      ],
      (item) => item.value,
      (item) => item.label,
      copy.selectObjectType || copy.objectType,
    );
    if (!els.objectType.value) els.objectType.value = "PROCEDURE";

    fillSearchableSelect(
      els.scope,
      [
        { value: "both", label: copy.scopeBoth },
        { value: "upstream", label: copy.scopeUpstream },
        { value: "downstream", label: copy.scopeDownstream },
      ],
      (item) => item.value,
      (item) => item.label,
      copy.scope,
    );
    if (!els.scope.value) els.scope.value = "both";
  }

  async function loadConnections() {
    const copy = getCopy();
    setStatus(copy.loadingConnections);
    const result = await invoke("mcp/listConnections", {}, 30000);
    connections = (result.connections || []).filter((item) =>
      ORACLE_TYPES.has(String(item.dbType || "").toLowerCase()),
    );
    fillSearchableSelect(
      els.connection,
      connections,
      (item) => item.id,
      (item) => `${item.name} (${item.dbType}) ${item.host}:${item.port}`,
      connections.length ? copy.selectConnection : copy.noConnections,
    );
    fillSearchableSelect(els.database, [], (n) => n, (n) => n, copy.selectDatabase);
    fillSearchableSelect(els.schema, [], (n) => n, (n) => n, copy.selectSchema);
    fillSearchableSelect(els.objectName, [], (n) => n, (n) => n, copy.selectObject);
    setStatus(connections.length ? copy.loadedConnections(connections.length) : copy.noConnections);
  }

  async function onConnectionChange() {
    const copy = getCopy();
    const conn = selectedConnection();
    if (!conn) return;
    setStatus(copy.loadingDatabases);
    try {
      const result = await invoke("mcp/listDatabases", { connectionId: conn.id }, 60000);
      const databases = result.databases || [];
      fillSearchableSelect(els.database, databases, (name) => name, (name) => name, copy.selectDatabase);
      if (conn.database && databases.includes(conn.database)) {
        els.database.value = conn.database;
      }
      setStatus(copy.loadingSchemas);
      const schemaResult = await invoke(
        "mcp/listSchemas",
        { connectionId: conn.id, database: els.database.value || undefined },
        120000,
      );
      fillSearchableSelect(
        els.schema,
        schemaResult.schemas || [],
        (name) => name,
        (name) => name,
        copy.selectSchema,
      );
      fillSearchableSelect(els.objectName, [], (n) => n, (n) => n, copy.selectObject);
      if (els.schema.value) {
        await refreshObjects();
      } else {
        setStatus(copy.selectThenRefresh);
      }
    } catch (error) {
      setStatus(error.message || String(error), "error");
    }
  }

  async function onDatabaseChange() {
    const copy = getCopy();
    const conn = selectedConnection();
    if (!conn) return;
    setStatus(copy.loadingSchemas);
    try {
      const schemaResult = await invoke(
        "mcp/listSchemas",
        { connectionId: conn.id, database: els.database.value || undefined },
        120000,
      );
      fillSearchableSelect(
        els.schema,
        schemaResult.schemas || [],
        (name) => name,
        (name) => name,
        copy.selectSchema,
      );
      fillSearchableSelect(els.objectName, [], (n) => n, (n) => n, copy.selectObject);
      if (els.schema.value) {
        await refreshObjects();
      } else {
        setStatus(copy.selectThenRefresh);
      }
    } catch (error) {
      setStatus(error.message || String(error), "error");
    }
  }

  async function refreshObjects() {
    const copy = getCopy();
    const conn = selectedConnection();
    if (!conn) {
      setStatus(copy.needConnection, "error");
      return;
    }
    const database = els.database.value || undefined;
    const schemaValue = els.schema.value || undefined;
    const typeValue = els.objectType.value || "PROCEDURE";
    els.refreshObjects.disabled = true;
    setStatus(copy.loadingObjects);
    try {
      let items = [];
      if (typeValue === "PROCEDURE") {
        const result = await invoke(
          "mcp/listRoutines",
          { connectionId: conn.id, database, schema: schemaValue, routineType: "PROCEDURE" },
          120000,
        );
        items = (result.routines || []).map((item) => ({
          name: item.name,
          objectType: item.objectType || "PROCEDURE",
          schema: item.schema || schemaValue || "",
        }));
      } else {
        const result = await invoke(
          "mcp/listTables",
          { connectionId: conn.id, database, schema: schemaValue, objectType: typeValue },
          120000,
        );
        items = (result.tables || [])
          .map((item) => ({
            name: item.name,
            objectType: String(item.objectType || "TABLE").toUpperCase(),
            schema: item.schema || schemaValue || "",
          }))
          .filter((item) => {
            const type = item.objectType;
            if (typeValue === "TABLE") return type === "TABLE" || type === "BASE TABLE";
            if (typeValue === "VIEW") return type === "VIEW";
            return type === typeValue;
          });
      }
      fillSearchableSelect(
        els.objectName,
        items,
        (item) => item.name,
        (item) => (item.schema ? `${item.schema}.${item.name}` : item.name),
        items.length ? copy.selectObject : copy.noObjects,
      );
      setStatus(copy.loadedObjects(items.length, typeValue));
    } catch (error) {
      setStatus(error.message || String(error), "error");
    } finally {
      els.refreshObjects.disabled = false;
    }
  }

  async function queryLineage() {
    const copy = getCopy();
    const conn = selectedConnection();
    if (!conn) {
      setStatus(copy.needConnection, "error");
      return;
    }
    const owner = els.schema.value;
    const name = els.objectName.value;
    if (!owner || !name) {
      setStatus(copy.needObject, "error");
      return;
    }
    els.query.disabled = true;
    setStatus(copy.querying);
    try {
      const graph = await invoke(
        "lineage/query",
        {
          connectionId: conn.id,
          database: els.database.value || undefined,
          owner,
          name,
          objectType: els.objectType.value || "PROCEDURE",
          level: Number(els.level.value) || 3,
          scope: els.scope.value || "both",
        },
        300000,
      );
      lastGraph = graph;
      renderCurrentView();
      const warnings = Array.isArray(graph.warnings) ? graph.warnings : [];
      const parts = [`${(graph.nodes || []).length} nodes`, `${(graph.edges || []).length} edges`];
      if (graph.truncated) parts.push("truncated");
      if (warnings.length) parts.push(`${warnings.length} warning(s)`);
      setStatus(
        parts.join(" · ") + (warnings[0] ? ` — ${warnings[0]}` : ""),
        graph.truncated || warnings.length ? "warn" : "",
      );
    } catch (error) {
      setStatus(error.message || String(error), "error");
    } finally {
      els.query.disabled = false;
    }
  }

  els.level.addEventListener("input", () => {
    els.levelValue.textContent = els.level.value;
  });
  els.connection.addEventListener("change", () => onConnectionChange());
  els.database.addEventListener("change", () => onDatabaseChange());
  els.schema.addEventListener("change", () => {
    if (els.schema.value) {
      refreshObjects().catch((error) => setStatus(error.message || String(error), "error"));
    } else {
      const copy = getCopy();
      fillSearchableSelect(els.objectName, [], (n) => n, (n) => n, copy.selectObject);
      setStatus(copy.selectThenRefresh);
    }
  });
  els.refreshObjects.addEventListener("click", () => refreshObjects());
  els.objectType.addEventListener("change", () => {
    if (els.schema.value) {
      refreshObjects().catch((error) => setStatus(error.message || String(error), "error"));
    } else {
      const copy = getCopy();
      fillSearchableSelect(els.objectName, [], (n) => n, (n) => n, copy.selectObject);
    }
  });
  els.query.addEventListener("click", () => queryLineage());
  els.viewGraph.addEventListener("click", () => setView("graph"));
  els.viewTable.addEventListener("click", () => setView("table"));
  els.filter.addEventListener("input", () => {
    filterQuery = els.filter.value || "";
    renderCurrentView();
  });

  fillStaticSelects();
  if (typeof applyLocale === "function") applyLocale();
  fillStaticSelects();
  loadConnections().catch((error) => setStatus(error.message || String(error), "error"));

  return {
    onMcpReady: loadConnections,
    unmount() {
      root.innerHTML = "";
    },
  };
}
