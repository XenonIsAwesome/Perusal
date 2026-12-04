const $ = (id) => document.getElementById(id);
$("opts").addEventListener("click", () => { chrome.runtime.openOptionsPage(); window.close(); });
const say = (html) => { $("body").textContent = ""; $("body").appendChild(html); };
const el = (tag, text, cls) => { const e = document.createElement(tag); if (text) e.textContent = text; if (cls) e.className = cls; return e; };

(async () => {
  const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
  let u; try { u = new URL(tab && tab.url); } catch { return say(el("p", "Open a GitHub or GitLab page to use Perusal here.")); }
  if (u.protocol !== "https:") return say(el("p", "Perusal works on https pages."));
  const sites = await loadSites();
  if (sites[u.hostname]) {
    if (!(await chrome.permissions.contains({ origins: ["https://" + u.hostname + "/*"] }))) {
      const box = el("div"); box.appendChild(el("p", u.hostname + " is set up, but the browser permission is missing, so the button will not show."));
      const g = el("button", "Grant permission", "primary");
      g.addEventListener("click", async () => { const ok = await chrome.permissions.request({ origins: ["https://" + u.hostname + "/*"] }); if (ok) window.close(); else g.textContent = "Not granted, try again"; });
      box.appendChild(g); return say(box);
    }
    const link = detect(tab.url, sites);
    const box = el("div"); box.appendChild(el("p", u.hostname + " is set up (" + sites[u.hostname] + ")."));
    if (link) { const b = el("button", "Open this in Perusal", "primary"); b.addEventListener("click", () => { chrome.tabs.update(tab.id, { url: link }); window.close(); }); box.appendChild(b); }
    else box.appendChild(el("p", "Open a pull request or merge request to get the button."));
    return say(box);
  }
  let info = {};
  try { const [r] = await chrome.scripting.executeScript({ target: { tabId: tab.id }, func: collectPageInfo }); info = (r && r.result) || {}; } catch { /* page not readable */ }
  const guess = guessKind(tab.url, info);
  const box = el("div");
  box.appendChild(el("p", guess ? u.hostname + " looks like " + (guess === "github" ? "GitHub Enterprise" : "GitLab") + "." : "Perusal could not tell what " + u.hostname + " is."));
  const row = el("div", "", "row"); const sel = el("select");
  for (const [v, t] of [["auto", "Auto-detect"], ["github", "GitHub Enterprise"], ["gitlab", "GitLab"]]) { const o = el("option", t); o.value = v; sel.appendChild(o); }
  sel.value = guess || "auto";
  const add = el("button", "Enable here", "primary");
  add.addEventListener("click", async () => {
    // permissions.request must start synchronously in the click (Firefox); the save runs next to it, and the
    // background script finishes the job even if the permission prompt closes this popup.
    const asked = chrome.permissions.request({ origins: ["https://" + u.hostname + "/*"] });
    const kind = sel.value;
    const saved = loadSites().then((s) => { s[u.hostname] = kind; return chrome.storage.sync.set({ sites: s }); });
    try { const [granted] = await Promise.all([asked, saved]); if (granted) return window.close(); say(el("p", "Permission was not granted, so the button will not show on " + u.hostname + ". Use All sites to grant it later.")); }
    catch (e) { say(el("p", "Could not enable " + u.hostname + ": " + e.message)); }
  });
  row.append(sel, add); box.appendChild(row); box.appendChild(el("p", "Wrong guess? Change the type before enabling, or edit it later in All sites.", "note"));
  say(box);
})();
