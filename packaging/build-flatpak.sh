#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
command -v flatpak-builder >/dev/null || { echo "flatpak-builder not installed; manifest is io.github.perusal.Perusal.yml"; exit 0; }
[ -n "${PERUSAL_PREBUILT:-}" ] || (cd .. && cargo build --release -p perusal-ui)
# --user installs only see user remotes, so make sure flathub is one (a system-wide flathub remote is not enough)
flatpak remote-add --user --if-not-exists flathub https://flathub.org/repo/flathub.flatpakrepo
# start from a fresh ostree repo: a stale or half-created one restored from a build cache fails with "opening repo: openat(config)"
rm -rf ../target/flatpak-repo
# Flathub answers 503 now and then: retry only network-looking failures, a real build error fails at once.
log=../target/flatpak-builder.log
for attempt in 1 2 3 4; do
  if flatpak-builder --force-clean --user --install-deps-from=flathub --repo=../target/flatpak-repo ../target/flatpak-build io.github.perusal.Perusal.yml 2>&1 | tee "$log"; then break; fi
  grep -qiE 'Service Unavailable|status 50[0-9]|timed out|Could not resolve|Connection (reset|refused)|Temporary failure' "$log" || { echo "flatpak-builder failed (not a network error)"; exit 1; }
  [ "$attempt" = 4 ] && exit 1
  echo "flatpak-builder hit a network error (attempt $attempt), retrying in $((attempt * 20))s"; sleep $((attempt * 20))
done
flatpak build-bundle ../target/flatpak-repo ../target/perusal.flatpak io.github.perusal.Perusal
