// Clicks the extension's "Open in Perusal" button in a real Chromium, which then opens the perusal:// link itself.
// usage: node browser.js EXTENSION_DIR PROFILE_DIR REQUEST_URL github|gitlab
// The request page is a stub served by the browser (no network): the button depends on the address alone.
const fs = require("fs");
const path = require("path");
const { chromium } = require("playwright");

(async () => {
  const [extension, profile, url, kind] = process.argv.slice(2);
  const page_url = new URL(url);
  const origin = page_url.origin;

  // a self-hosted site is one the user enabled and granted: granted here in the manifest, as its prompt cannot be
  // clicked, and saved in the extension's storage, from which the extension itself registers its button
  const manifest_path = path.join(extension, "manifest.json");
  const manifest = JSON.parse(fs.readFileSync(manifest_path));
  const self_hosted = !["github.com", "gitlab.com"].includes(page_url.hostname);
  if (self_hosted) manifest.host_permissions.push(`https://${page_url.hostname}/*`);
  fs.writeFileSync(manifest_path, JSON.stringify(manifest));

  // without this the browser asks before it hands a link to another program
  fs.mkdirSync(path.join(profile, "Default"), { recursive: true });
  fs.writeFileSync(path.join(profile, "Default", "Preferences"), JSON.stringify({
    protocol_handler: { allowed_origin_protocol_pairs: { [origin]: { perusal: true } } },
  }));

  const context = await chromium.launchPersistentContext(profile, {
    channel: "chromium", headless: false,
    args: [`--disable-extensions-except=${extension}`, `--load-extension=${extension}`, "--no-sandbox"],
  });
  try {
    const worker = context.serviceWorkers()[0] || (await context.waitForEvent("serviceworker"));
    if (self_hosted) {
      await worker.evaluate(([host, of]) => chrome.storage.sync.set({ sites: { [host]: of } }),
                            [page_url.hostname, kind]);
      await new Promise((done) => setTimeout(done, 2000));
    }
    const page = await context.newPage();
    await page.route("**/*", (route) => route.fulfill({ contentType: "text/html", body: "<h1>request</h1>" }));
    await page.goto(url);
    const button = page.locator("#perusal-open a");
    await button.waitFor({ timeout: 30000 });
    console.log(`button: ${await button.innerText()} -> ${await button.getAttribute("href")}`);
    await button.click();
    await new Promise((done) => setTimeout(done, 8000)); // the link's handler is a child of the browser
  } finally {
    await context.close();
  }
})().catch((error) => { console.error(String(error)); process.exit(1); });
