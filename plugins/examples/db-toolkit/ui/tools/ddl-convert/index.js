import { createDdlConvertView } from "./view.js";

const CSS_PATH = "tools/ddl-convert/ddl-convert.css";

export async function ensureStyles(ensureCss) {
  const api = globalThis.dbxPlugin;
  if (api && typeof api.readAssetUrl === "function") {
    try {
      const url = await api.readAssetUrl(CSS_PATH);
      ensureCss(url);
      return;
    } catch {
      // Fall back to base-relative path below.
    }
  }
  ensureCss(CSS_PATH);
}

export async function mount(root, ctx) {
  return createDdlConvertView(root, ctx);
}
