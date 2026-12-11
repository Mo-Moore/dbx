import { applyLocale, resolveCopy } from "./i18n.js";
import { hostLocale, whenHostReady } from "./host.js";
import { initMcpSettings } from "./mcp-settings.js";

const TOOLS = {
  lineage: () => import("../tools/lineage/index.js"),
  ddlConvert: () => import("../tools/ddl-convert/index.js"),
};

let copy = resolveCopy("zh-CN");
let activeToolId = null;
let activeTool = null;
const loadedCss = new Set();

const statusEl = document.querySelector("#app-status");
const toolRoot = document.querySelector("#tool-root");
const tabButtons = [...document.querySelectorAll(".nav-tab[data-tool]")];

function getCopy() {
  return copy;
}

function setStatus(message, kind = "") {
  if (!statusEl) return;
  statusEl.textContent = message || "";
  statusEl.className = `app-status${kind ? ` ${kind}` : ""}`;
}

function ensureCss(href) {
  if (loadedCss.has(href)) return;
  const link = document.createElement("link");
  link.rel = "stylesheet";
  link.href = href;
  document.head.appendChild(link);
  loadedCss.add(href);
}

async function onConfigured() {
  if (activeTool && typeof activeTool.onMcpReady === "function") {
    await activeTool.onMcpReady();
  }
}

const mcp = initMcpSettings({ getCopy, setStatus, onConfigured });

async function activateTool(toolId) {
  if (toolId === activeToolId && activeTool) return;
  const loader = TOOLS[toolId];
  if (!loader) return;

  if (activeTool && typeof activeTool.unmount === "function") {
    activeTool.unmount();
  }
  toolRoot.innerHTML = "";
  activeTool = null;
  activeToolId = toolId;

  tabButtons.forEach((btn) => {
    const selected = btn.dataset.tool === toolId;
    btn.setAttribute("aria-selected", selected ? "true" : "false");
  });

  const mod = await loader();
  if (typeof mod.ensureStyles === "function") {
    await mod.ensureStyles(ensureCss);
  }
  activeTool = await mod.mount(toolRoot, { getCopy, setStatus, applyLocale: () => applyLocale(copy) });
  applyLocale(copy);
  if (activeTool && typeof activeTool.onMcpReady === "function") {
    await activeTool.onMcpReady();
  }
}

tabButtons.forEach((btn) => {
  btn.addEventListener("click", () => {
    activateTool(btn.dataset.tool).catch((error) => setStatus(error.message || String(error), "error"));
  });
});

async function boot() {
  copy = resolveCopy(hostLocale());
  applyLocale(copy);
  setStatus(copy.hostReady);
  await activateTool("ddlConvert");
  try {
    await mcp.loadSavedConfig();
  } catch (error) {
    setStatus(error.message || String(error), "error");
  }
}

whenHostReady(boot).catch((error) => setStatus(error.message || String(error), "error"));
