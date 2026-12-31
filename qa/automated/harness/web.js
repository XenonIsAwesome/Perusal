// The local GitLab's own web page of a merge request, in a real browser.
// usage: node web.js see URL PICTURE TEXT...             every TEXT is on the "Changes" or the "Overview" tab
//        node web.js comment-file URL PICTURE PATH TEXT  comment on a whole file with the icon in its header
// Signs in as GITLAB_USER with GITLAB_PASSWORD. The stack's certificate authority is trusted by the profile the caller
// made under HOME; certificates are checked.
const { chromium } = require("playwright");

(async () => {
  const [action, url, picture, ...rest] = process.argv.slice(2);
  const browser = await chromium.launch({ channel: "chromium" });
  const page = await (await browser.newContext({ viewport: { width: 1400, height: 900 } })).newPage();
  page.setDefaultTimeout(120000);
  try {
    await page.goto(new URL("/users/sign_in", url).href);
    await page.fill("#user_login", process.env.GITLAB_USER);
    await page.fill("#user_password", process.env.GITLAB_PASSWORD);
    await page.click('[data-testid="sign-in-button"]');
    await page.waitForURL((at) => !at.pathname.includes("sign_in"));
    if (action === "comment-file") {
      const [path, body] = rest;
      await page.goto(`${url}/diffs`);
      const file = page.locator("article.rd-diff-file").filter({ hasText: path }).first();
      await file.locator('[data-testid="comment-files-button"]').click();
      await file.locator("textarea, [contenteditable=true]").last().fill(body);
      await file.locator('[data-testid="reply-comment-button"]').click();
      await file.getByText(body).first().waitFor();
      console.log(`commented on ${path} from its header`);
      await page.screenshot({ path: picture });
    } else {
      // a comment on the diff shows under "Changes", a general one under "Overview"
      const missing = new Set(rest);
      for (const [tab, address] of [["changes", `${url}/diffs`], ["overview", url]]) {
        await page.goto(address);
        for (const text of [...missing]) {
          const found = page.getByText(text).first();
          if (await found.waitFor({ timeout: 30000 }).then(() => true, () => false)) {
            await found.scrollIntoViewIfNeeded();
            await page.screenshot({ path: picture.replace(/\.png$/, `-${tab}.png`) });
            missing.delete(text);
            console.log(`on the ${tab} tab: ${text}`);
          }
        }
        if (!missing.size) break;
      }
      if (missing.size) throw new Error(`not on the web page: ${[...missing].join(" | ")}`);
    }
  } finally {
    await browser.close();
  }
})().catch((error) => { console.error(String(error)); process.exit(1); });
