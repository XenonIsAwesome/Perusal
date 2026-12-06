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
m.browser_specific_settings = { gecko: { id: "perusal-review@xenonisawesome.github.io", strict_min_version: "115.0", data_collection_permissions: { required: ["none"] } } };
fs.writeFileSync("dist/firefox/manifest.json", JSON.stringify(m, null, 2));'
for t in chromium firefox; do (cd dist/$t && zip -qr ../perusal-$t.zip .); done
cp dist/perusal-firefox.zip dist/perusal-firefox-unsigned.xpi
# Optional signed Chromium .crx: set PERUSAL_CRX_KEY to a PEM private key (keep it forever: it fixes the extension ID).
if [ -n "${PERUSAL_CRX_KEY:-}" ]; then
  chrome=$(command -v google-chrome chromium chromium-browser 2>/dev/null | head -1 || true)
  if [ -n "$chrome" ]; then
    rm -rf dist/crx && cp -r dist/chromium dist/crx
    "$chrome" --headless=new --no-sandbox --pack-extension="$PWD/dist/crx" --pack-extension-key="$PERUSAL_CRX_KEY" > dist/pack.log 2>&1 || true
    if [ -f dist/crx.crx ]; then mv dist/crx.crx dist/perusal-chromium.crx
    else echo "::warning::packing the Chromium .crx failed, no .crx built"; cat dist/pack.log; fi
  else echo "no Chrome/Chromium found: skipping .crx"; fi
fi
echo "built: $(ls dist/*.zip dist/*.xpi dist/*.crx 2>/dev/null | tr '\n' ' ')"
