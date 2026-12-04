// Keeps the content script registered for every self-hosted site the user enabled (and granted permission for).
if (typeof importScripts === "function") importScripts("detect.js");
const SCRIPT_ID = "perusal-sites";

async function doSync() {
  const sites = await loadSites();
  const matches = [];
  for (const host of Object.keys(sites)) {
    if (DEFAULT_SITES[host]) continue; // github.com and gitlab.com come from the manifest
    const origin = "https://" + host + "/*";
    if (await chrome.permissions.contains({ origins: [origin] })) matches.push(origin);
  }
  const existing = await chrome.scripting.getRegisteredContentScripts({ ids: [SCRIPT_ID] });
  if (!matches.length) { if (existing.length) await chrome.scripting.unregisterContentScripts({ ids: [SCRIPT_ID] }); return; }
  const script = { id: SCRIPT_ID, matches, js: ["detect.js", "content.js"], runAt: "document_idle", persistAcrossSessions: true };
  if (existing.length) await chrome.scripting.updateContentScripts([script]); else await chrome.scripting.registerContentScripts([script]);
}

// Storage and permission events arrive back to back: run the syncs one after another so they cannot interleave.
let chain = Promise.resolve();
function syncScripts() {
  chain = chain.then(doSync).catch((e) => console.error("perusal: syncing content scripts failed", e));
  return chain;
}

chrome.runtime.onInstalled.addListener(syncScripts);
chrome.runtime.onStartup.addListener(syncScripts);
chrome.storage.onChanged.addListener((_, area) => { if (area === "sync") syncScripts(); });
chrome.permissions.onAdded.addListener(syncScripts);
chrome.permissions.onRemoved.addListener(syncScripts);
