export async function invoke(method, params = {}, timeoutMs = 60000) {
  if (!window.dbxPlugin || typeof window.dbxPlugin.invoke !== "function") {
    throw new Error("dbxPlugin.invoke is unavailable");
  }
  return window.dbxPlugin.invoke(method, params, { timeoutMs });
}

export function whenHostReady(boot) {
  if (window.dbxPlugin?.ready) {
    return window.dbxPlugin.ready.then(boot);
  }
  return Promise.resolve().then(boot);
}

export function hostLocale() {
  return window.dbxPlugin?.locale || "zh-CN";
}
