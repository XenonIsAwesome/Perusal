#!/usr/bin/env bash
# Builds dist/perusal-chromium.zip and dist/perusal-firefox.zip (+ .xpi, to be signed) from one codebase.
set -euo pipefail
cd "$(dirname "$0")"; rm -rf dist; mkdir -p dist/chromium dist/firefox
for t in chromium firefox; do cp detect.js content.js background.js popup.html popup.js options.html options.js ui.css dist/$t/; cp -r icons dist/$t/; done
node -e '
const fs = require("fs"); const m = require("./manifest.base.json");
m.background = { service_worker: "background.js" };
fs.writeFileSync("dist/chromium/manifest.json", JSON.stringify(m, null, 2));
m.background = { scripts: ["detect.js", "background.js"] };
m.browser_specific_settings = { gecko: { id: "perusal@xenonisawesome.github.io", strict_min_version: "115.0", data_collection_permissions: { required: ["none"] } } };
fs.writeFileSync("dist/firefox/manifest.json", JSON.stringify(m, null, 2));'
for t in chromium firefox; do (cd dist/$t && zip -qr ../perusal-$t.zip .); done
cp dist/perusal-firefox.zip dist/perusal-firefox-unsigned.xpi
echo "built: $(ls dist/*.zip dist/*.xpi | tr '\n' ' ')"
