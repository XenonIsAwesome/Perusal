const $ = (id) => document.getElementById(id);
const originOf = (host) => "https://" + host + "/*";
// Sites are keyed by host name without the port (that is what pages match on and what match patterns accept); the origin covers every port.
const normHost = (s) => { s = s.trim().toLowerCase().replace(/^https?:\/\//, "").replace(/\/.*$/, "").replace(/:\d+$/, ""); return /^[a-z0-9.-]+$/.test(s) ? s : null; };
const KINDS = [["auto", "Auto-detect"], ["github", "GitHub"], ["gitlab", "GitLab"]];

async function save(sites) { await chrome.storage.sync.set({ sites }); await render(); }

async function render() {
  const sites = await loadSites(); const list = $("list"); list.textContent = "";
  const hosts = Object.keys(sites);
  if (!hosts.length) { const e = document.createElement("div"); e.className = "empty"; e.textContent = "No sites yet."; list.appendChild(e); }
  for (const host of hosts) {
    const row = document.createElement("div"); row.className = "site";
    const name = document.createElement("span"); name.className = "host"; name.textContent = host; row.appendChild(name);
    const granted = await chrome.permissions.contains({ origins: [originOf(host)] });
    const badge = document.createElement("span"); badge.className = "badge " + (granted ? "ok" : "warn"); badge.textContent = granted ? "enabled" : "needs permission"; row.appendChild(badge);
    const sel = document.createElement("select");
    for (const [v, t] of KINDS) { const o = document.createElement("option"); o.value = v; o.textContent = t; sel.appendChild(o); }
    sel.value = sites[host];
    sel.addEventListener("change", () => { const s = { ...sites }; s[host] = sel.value; save(s); });
    row.appendChild(sel);
    const actions = document.createElement("span"); actions.style.cssText = "display:flex;gap:6px";
    if (!granted) { const g = document.createElement("button"); g.textContent = "Grant"; g.addEventListener("click", async () => { await chrome.permissions.request({ origins: [originOf(host)] }); render(); }); actions.appendChild(g); }
    const rename = document.createElement("button"); rename.textContent = "Edit"; rename.title = "Change the host name";
    rename.addEventListener("click", async () => {
      const next = normHost(prompt("Host name", host) || ""); if (!next || next === host) return;
      const asked = chrome.permissions.request({ origins: [originOf(next)] }); // first, still inside the click
      try {
        if (!(await asked)) { alert("Permission for " + next + " was not granted, so nothing was changed."); return; }
        const current = await loadSites(); // re-read: another tab or popup may have changed the list meanwhile
        const s = {}; for (const [h, k] of Object.entries(current)) s[h === host ? next : h] = k;
        if (!(host in current)) s[next] = sites[host];
        await chrome.storage.sync.set({ sites: s });
        // only drop the old permission once the new one is granted and the new name is stored
        if (!DEFAULT_SITES[host]) await chrome.permissions.remove({ origins: [originOf(host)] }).catch(() => {});
      } catch (e) { alert("Could not rename to " + next + ": " + e.message); }
      render();
    });
    actions.appendChild(rename);
    const del = document.createElement("button"); del.className = "danger"; del.textContent = "Remove";
    del.addEventListener("click", async () => {
      const s = { ...sites }; delete s[host]; await save(s);
      await chrome.permissions.remove({ origins: [originOf(host)] }).catch(() => {}); render();
    });
    actions.appendChild(del); row.appendChild(actions);
    list.appendChild(row);
  }
}

$("f").addEventListener("submit", async (e) => {
  e.preventDefault();
  const host = normHost($("host").value); if (!host) { $("host").setCustomValidity("Enter a host name like git.example.com"); $("host").reportValidity(); return; }
  $("host").setCustomValidity("");
  const asked = chrome.permissions.request({ origins: [originOf(host)] }); // first, still inside the submit (Firefox needs that)
  const kind = $("kind").value;
  try {
    const saved = loadSites().then((sites) => { sites[host] = kind; return chrome.storage.sync.set({ sites }); });
    const [granted] = await Promise.all([asked, saved]);
    if (!granted) alert("Saved " + host + ", but the permission was not granted: the button will not show until you press Grant.");
  } catch (err) { alert("Could not add " + host + ": " + err.message); }
  $("host").value = ""; render();
});

async function renderCorners() {
  const cur = await loadCorner(); const box = $("corners"); box.textContent = "";
  for (const c of CORNERS) {
    const b = document.createElement("button"); b.className = cur === c ? "on" : ""; b.title = c.replace("-", " ");
    const dot = document.createElement("i"); const [v, h] = c.split("-"); dot.style[v] = "8px"; dot.style[h] = "8px"; b.appendChild(dot);
    b.addEventListener("click", async () => { await chrome.storage.sync.set({ corner: c }); renderCorners(); });
    box.appendChild(b);
  }
}
render(); renderCorners();
