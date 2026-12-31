// A whole pass through the manual QA helper in a real browser, as a person on another computer would make it: every
// workflow of the catalogue gets a verdict, progress is saved and loaded, and the results are exported.
// usage: node smoke.js URL CATALOGUE.md      (the helper is already running at URL)
const fs = require("fs");
const assert = require("assert");
const { chromium } = require("playwright");

(async () => {
  const [url, catalogue] = process.argv.slice(2);
  const total = fs.readFileSync(catalogue, "utf8").match(/^## WF-\d+:/gm).length;
  const browser = await chromium.launch();
  const page = await (await browser.newContext({ acceptDownloads: true })).newPage();
  const download = async (button) => {
    const [got] = await Promise.all([page.waitForEvent("download"), page.click(button)]);
    return got.path();
  };
  const title = () => page.locator("#title").innerText();
  const next = async (button) => {
    const before = await title();
    await page.click(button);
    await page.waitForFunction(([was]) => document.querySelector("#workflow").hidden ||
                               document.querySelector("#title").innerText !== was, [before]);
  };
  try {
    await page.goto(url);
    await page.locator("#title").filter({ hasText: /\S/ }).waitFor();
    const first = await title();
    await next("#skip"); // goes to the end of the queue
    await page.click("#add-note");
    await page.fill("#note-text", "smoke note");
    await page.click("#note-save");
    await next("#not-working");
    const saved = await download("#save");
    await page.reload();
    await page.locator("#title").filter({ hasText: /\S/ }).waitFor();
    page.on("dialog", (dialog) => dialog.accept());
    await page.click("#restart");
    await page.waitForFunction(([was]) => document.querySelector("#title").innerText === was, [first]);
    await page.setInputFiles("#file", saved);
    await page.waitForFunction(([was]) => document.querySelector("#title").innerText !== was, [first]);
    let judged = 1;
    while (await page.locator("#workflow").isVisible()) {
      assert(judged < total, `more workflows offered than the catalogue's ${total}`);
      await next("#working");
      judged += 1;
    }
    assert.strictEqual(judged, total, "not every workflow was offered");
    const report = fs.readFileSync(await download("#export"), "utf8");
    assert(report.includes("smoke note"), "the note is not in the results");
    for (const heading of fs.readFileSync(catalogue, "utf8").match(/^## WF-\d+: .*$/gm)) {
      const name = heading.replace(/^## (WF-\d+: )?/, "").trim();
      assert(report.includes(name), `"${name}" is not in the results`);
    }
    console.log(`manual QA helper: ${judged} workflows judged, saved, loaded and exported`);
  } finally {
    await browser.close();
  }
})().catch((error) => { console.error(String(error)); process.exit(1); });
