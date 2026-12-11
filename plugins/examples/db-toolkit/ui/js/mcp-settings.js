import { invoke } from "./host.js";

export function initMcpSettings({ getCopy, setStatus, onConfigured }) {
  const els = {
    openSettings: document.querySelector("#open-settings"),
    mcpModal: document.querySelector("#mcp-modal"),
    closeMcp: document.querySelector("#close-mcp"),
    mcpUrl: document.querySelector("#mcp-url"),
    mcpToken: document.querySelector("#mcp-token"),
    saveMcp: document.querySelector("#save-mcp"),
    testMcp: document.querySelector("#test-mcp"),
  };

  function openMcpModal() {
    els.mcpModal.classList.remove("hidden");
    els.mcpUrl.focus();
  }

  function closeMcpModal() {
    els.mcpModal.classList.add("hidden");
    els.openSettings.focus();
  }

  function isMcpModalOpen() {
    return !els.mcpModal.classList.contains("hidden");
  }

  async function loadSavedConfig() {
    const copy = getCopy();
    const config = await invoke("mcp/getConfig", {}, 10000);
    els.mcpUrl.value = config.url || "http://127.0.0.1:5225/mcp";
    if (config.tokenConfigured) els.mcpToken.placeholder = copy.mcpTokenSaved;
    setStatus(config.configured ? copy.mcpConfigured : copy.pasteHint);
    if (config.configured && typeof onConfigured === "function") {
      await onConfigured();
    }
    return config;
  }

  async function saveMcp() {
    const copy = getCopy();
    const url = els.mcpUrl.value.trim();
    const token = els.mcpToken.value.trim();
    els.saveMcp.disabled = true;
    setStatus(copy.saving);
    try {
      const payload = { url };
      if (token) payload.token = token;
      await invoke("mcp/configure", payload, 30000);
      els.mcpToken.value = "";
      els.mcpToken.placeholder = copy.mcpTokenSaved;
      setStatus(copy.saved);
      await testMcp();
    } catch (error) {
      setStatus(error.message || String(error), "error");
    } finally {
      els.saveMcp.disabled = false;
    }
  }

  async function testMcp() {
    const copy = getCopy();
    els.testMcp.disabled = true;
    setStatus(copy.testing);
    try {
      const result = await invoke("mcp/test", {}, 30000);
      setStatus(copy.mcpOk(result.toolCount ?? 0));
      if (typeof onConfigured === "function") await onConfigured();
    } catch (error) {
      setStatus(error.message || String(error), "error");
    } finally {
      els.testMcp.disabled = false;
    }
  }

  els.openSettings.addEventListener("click", () => openMcpModal());
  els.closeMcp.addEventListener("click", () => closeMcpModal());
  els.mcpModal.addEventListener("click", (event) => {
    if (event.target === els.mcpModal) closeMcpModal();
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && isMcpModalOpen()) {
      event.preventDefault();
      closeMcpModal();
    }
  });
  els.saveMcp.addEventListener("click", () => {
    saveMcp();
  });
  els.testMcp.addEventListener("click", () => {
    testMcp();
  });

  return { loadSavedConfig, openMcpModal, closeMcpModal };
}
