// Pure logic shared by the content script, popup, options page and tests: MR/PR link detection and host-type guessing.
const DEFAULT_SITES = { "github.com": "github", "gitlab.com": "gitlab" };
const GH_PATH = /^\/[^/]+\/[^/]+\/pull\/\d+(\/.*)?$/;
const GL_PATH = /^\/.+\/-\/merge_requests\/\d+(\/.*)?$/;

// sites maps host -> "github" | "gitlab" | "auto". "auto" decides from the page path (/pull/N vs /-/merge_requests/N).
function detect(urlStr, sites) {
  let u; try { u = new URL(urlStr); } catch { return null; }
  if (u.protocol !== "https:") return null;
  const configured = sites[u.hostname];
  if (!configured) return null;
  const p = u.pathname.replace(/\/+$/, "");
  const kind = configured === "auto" ? (GH_PATH.test(p) ? "github" : GL_PATH.test(p) ? "gitlab" : null) : configured;
  const ok = kind === "github" ? GH_PATH.test(p) : kind === "gitlab" ? GL_PATH.test(p) : false;
  return ok ? "perusal://open?url=" + encodeURIComponent(u.origin + p.replace(/\/(files|commits|diffs).*$/, "")) : null;
}

// Best guess of the host type from a URL and optional page info (see collectPageInfo). Returns "github", "gitlab" or null.
function guessKind(urlStr, info) {
  info = info || {};
  let u; try { u = new URL(urlStr); } catch { return null; }
  const p = u.pathname.replace(/\/+$/, "");
  if (GL_PATH.test(p) || /\/-\/(issues|tree|blob|pipelines|commits|merge_requests)(\/|$)/.test(p)) return "gitlab";
  if (GH_PATH.test(p)) return "github";
  // Strong markers first; the free-text description comes last because a GitHub repo about GitLab mentions it too.
  if (info.hasGithubMeta) return "github";
  if (/gitlab/i.test(info.ogSiteName || "") || /gitlab/i.test(info.generator || "") || /^[a-z_]+:[a-z_:]+$/.test(info.bodyDataPage || "")) return "gitlab";
  if (/github/i.test(info.ogSiteName || "")) return "github";
  if (/gitlab/i.test(info.description || "")) return "gitlab";
  if (/gitlab/i.test(u.hostname)) return "gitlab";
  if (/github|(^|[.-])ghe([.-]|$)/i.test(u.hostname)) return "github";
  return null;
}

// Runs inside the page (it is injected as a function, so it must stay self-contained).
function collectPageInfo() {
  const meta = (sel) => { const e = document.querySelector(sel); return e ? e.getAttribute("content") : null; };
  return {
    ogSiteName: meta('meta[property="og:site_name"]'),
    generator: meta('meta[name="generator"]'),
    description: meta('meta[name="description"]'),
    bodyDataPage: document.body ? document.body.getAttribute("data-page") : null,
    hasGithubMeta: !!document.querySelector('meta[name="octolytics-url"],meta[name="github-keyboard-shortcuts"],meta[name="route-pattern"],meta[name="expected-hostname"]'),
  };
}

// Reads the stored site list; tolerates the first version's plain host->kind object.
async function loadSites() {
  const { sites } = await chrome.storage.sync.get({ sites: DEFAULT_SITES });
  return sites;
}

const CORNERS = ["top-left", "top-right", "bottom-left", "bottom-right"];
// Where the button sits on the page; default bottom-right.
async function loadCorner() {
  const { corner } = await chrome.storage.sync.get({ corner: "bottom-right" });
  return CORNERS.includes(corner) ? corner : "bottom-right";
}
function cornerCss(corner) {
  const [v, h] = CORNERS.includes(corner) ? corner.split("-") : ["bottom", "right"];
  return v + ":20px;" + h + ":20px;";
}

if (typeof module !== "undefined") module.exports = { detect, guessKind, collectPageInfo, DEFAULT_SITES, cornerCss, CORNERS };
