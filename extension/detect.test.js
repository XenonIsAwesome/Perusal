const assert = require("assert"); const { detect, guessKind } = require("./detect.js");
const sites = { "github.com": "github", "gitlab.com": "gitlab", "git.corp": "gitlab", "code.corp": "auto" };
assert.strictEqual(detect("https://github.com/o/r/pull/12/files", sites), "perusal://open?url=" + encodeURIComponent("https://github.com/o/r/pull/12"));
assert.strictEqual(detect("https://git.corp/a/b/-/merge_requests/9/diffs", sites), "perusal://open?url=" + encodeURIComponent("https://git.corp/a/b/-/merge_requests/9"));
assert.strictEqual(detect("https://github.com/o/r", sites), null);
assert.strictEqual(detect("http://github.com/o/r/pull/1", sites), null);
assert.strictEqual(detect("https://evil.com/o/r/pull/1", sites), null);
assert.strictEqual(detect("https://gitlab.com/o/r/pull/1", sites), null);
// auto hosts decide from the path
assert.strictEqual(detect("https://code.corp/o/r/pull/3", sites), "perusal://open?url=" + encodeURIComponent("https://code.corp/o/r/pull/3"));
assert.strictEqual(detect("https://code.corp/g/s/p/-/merge_requests/4/commits", sites), "perusal://open?url=" + encodeURIComponent("https://code.corp/g/s/p/-/merge_requests/4"));
assert.strictEqual(detect("https://code.corp/o/r", sites), null);
// guessing
assert.strictEqual(guessKind("https://x.corp/g/p/-/merge_requests/1"), "gitlab");
assert.strictEqual(guessKind("https://x.corp/o/r/pull/1"), "github");
assert.strictEqual(guessKind("https://x.corp/", { ogSiteName: "GitLab" }), "gitlab");
assert.strictEqual(guessKind("https://x.corp/", { bodyDataPage: "projects:show" }), "gitlab");
assert.strictEqual(guessKind("https://x.corp/", { hasGithubMeta: true }), "github");
assert.strictEqual(guessKind("https://gitlab.corp/"), "gitlab");
assert.strictEqual(guessKind("https://github.corp/"), "github");
assert.strictEqual(guessKind("https://x.corp/"), null);
assert.strictEqual(guessKind("nope"), null);
assert.strictEqual(guessKind("https://x.corp/", { hasGithubMeta: true, description: "Mirror of GitLab" }), "github");
const { cornerCss } = require("./detect.js");
assert.strictEqual(cornerCss("top-left"), "top:20px;left:20px;");
assert.strictEqual(cornerCss("bogus"), "bottom:20px;right:20px;");
console.log("extension tests ok");
