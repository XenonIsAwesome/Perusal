(async () => {
  // Shadow root: the page's own CSS cannot restyle the button. The lens echoes the app icon (assets/perusal.svg).
  const TEMPLATE = (link) => `<style>
    a{position:relative;display:inline-flex;align-items:center;height:36px;padding:0 16px 0 52px;border-radius:18px;
      background:linear-gradient(135deg,#3b82f6,#4338ca);color:#fff;font:700 14px/1 system-ui,-apple-system,"Segoe UI",Inter,sans-serif;
      letter-spacing:.1px;text-decoration:none;white-space:nowrap;cursor:pointer;filter:brightness(1.1);
      box-shadow:0 4px 12px rgba(67,56,202,.5),0 0 0 1px rgba(255,255,255,.08) inset;transition:transform .12s,box-shadow .12s}
    a:hover{transform:translateY(-1px);box-shadow:0 6px 16px rgba(67,56,202,.6),0 0 0 1px rgba(255,255,255,.12) inset}
    a:focus-visible{outline:2px solid #fff;outline-offset:2px}
    i{position:absolute;left:34px;right:8px;top:50%;height:22px;margin-top:-11px;border-radius:11px;background:#fff;opacity:.18}
    span{position:relative}svg{position:absolute;left:-6px;top:-8px;overflow:visible}
  </style>
  <a href="${link}" title="Open this in the Perusal desktop app">
    <svg width="52" height="52" viewBox="0 0 52 52" aria-hidden="true"><defs><clipPath id="c"><circle cx="21" cy="21" r="14"/></clipPath></defs>
      <line x1="31" y1="31" x2="42" y2="42" stroke="#fff" stroke-width="5.5" stroke-linecap="round"/>
      <circle cx="21" cy="21" r="14" fill="#0f172a"/>
      <g clip-path="url(#c)"><rect x="9" y="12" width="26" height="5" rx="2.5" fill="#fca5a5"/><rect x="9" y="19" width="22" height="5" rx="2.5" fill="#4ade80"/><rect x="9" y="26" width="15" height="5" rx="2.5" fill="#4ade80"/></g>
      <circle cx="21" cy="21" r="14" fill="none" stroke="#fff" stroke-width="3.2"/></svg>
    <i></i><span>Open in Perusal</span></a>`;
  let sites = await loadSites(), corner = await loadCorner(), host = null, shownFor = null;
  const place = () => { if (host) host.style.cssText = "position:fixed;z-index:2147483646;" + cornerCss(corner); };

  // GitHub (Turbo) and GitLab (Vue router) change pages without a reload, so re-check on every URL change.
  function update() {
    const link = detect(location.href, sites);
    if (!link) { if (host) { host.remove(); host = null; shownFor = null; } return; }
    if (host && host.isConnected && shownFor === link) return;
    if (host) host.remove();
    host = document.createElement("div"); host.id = "perusal-open";
    host.attachShadow({ mode: "open" }).innerHTML = TEMPLATE(link);
    place(); document.body.appendChild(host); shownFor = link;
  }
  chrome.storage.onChanged.addListener((ch, area) => {
    if (area !== "sync") return;
    if (ch.corner) { corner = ch.corner.newValue; place(); }
    if (ch.sites) { sites = ch.sites.newValue || {}; update(); }
  });
  for (const ev of ["turbo:load", "popstate", "pjax:end"]) window.addEventListener(ev, update);
  // pushState in the page is invisible to a content script, and a page swap can drop the button: a cheap poll covers both.
  setInterval(update, 700);
  update();
})();
