// Keeps the content script registered for every self-hosted site the user enabled (and granted permission for).
if (typeof importScripts === "function") importScripts("detect.js");
const SCRIPT_ID = "perusal-sites";

async function syncScripts() {
  const sites = await loadSites();
  const matches = [];
  for (const host of Object.keys(sites)) {
    if (DEFAULT_SITES[host]) continue; // github.com and gitlab.com come from the manifest
    const origin = "https://" + host + "/*";
    if (await chrome.permissions.contains({ origins: [origin] })) matches.push(origin);
  }
  try { await chrome.scripting.unregisterContentScripts({ ids: [SCRIPT_ID] }); } catch { /* not registered yet */ }
  if (matches.length) await chrome.scripting.registerContentScripts([{ id: SCRIPT_ID, matches, js: ["detect.js", "content.js"], runAt: "document_idle", persistAcrossSessions: true }]);
}

chrome.runtime.onInstalled.addListener(syncScripts);
chrome.runtime.onStartup.addListener(syncScripts);
chrome.storage.onChanged.addListener((_, area) => { if (area === "sync") syncScripts(); });
chrome.permissions.onAdded.addListener(syncScripts);
chrome.permissions.onRemoved.addListener(syncScripts);
