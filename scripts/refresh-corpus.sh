#!/usr/bin/env bash
# Refresh or check qa/corpus-FEATURES.md, the vendored copy of perusal-corpus's FEATURES.md.
#
#   scripts/refresh-corpus.sh [SOURCE]           rewrite the copy from the commit SOURCE has checked out
#   scripts/refresh-corpus.sh --check [SOURCE]   exit 1 if the copy is stale; writes nothing
#
# SOURCE is a perusal-corpus checkout or a URL to clone (default: the GitHub repository; needs network).
# Exit 2: SOURCE could not be read. CORPUS_COPY overrides the file that is read and written (tests).
set -euo pipefail

check=0
if [[ ${1:-} == --check ]]; then
  check=1
  shift
fi
[[ $# -le 1 && ${1:-} != -* ]] || { echo "usage: $0 [--check] [SOURCE]" >&2; exit 2; }
source=${1:-https://github.com/XenonIsAwesome/perusal-corpus}
copy=${CORPUS_COPY:-$(cd "$(dirname "$0")/.." && pwd)/qa/corpus-FEATURES.md}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() { echo "cannot read FEATURES.md from $source" >&2; exit 2; }
if [[ ! -d $source ]]; then
  git clone --quiet --depth 1 "$source" "$work/clone" || fail
  repo=$work/clone
else
  repo=$source
fi
commit=$(git -C "$repo" rev-parse HEAD) || fail
# The committed file, so the commit named in the header really holds these bytes.
git -C "$repo" show HEAD:FEATURES.md >"$work/FEATURES.md" || fail

if ((check)); then
  if tail -n +2 "$copy" | cmp -s - "$work/FEATURES.md"; then
    echo "up to date with perusal-corpus $commit"
  else
    echo "stale: $copy differs from FEATURES.md at perusal-corpus $commit; run scripts/refresh-corpus.sh" >&2
    exit 1
  fi
else
  blob=$(git hash-object --no-filters "$work/FEATURES.md")
  {
    echo "<!-- Vendored from github.com/XenonIsAwesome/perusal-corpus FEATURES.md at $commit, blob $blob. Refresh with scripts/refresh-corpus.sh; do not edit here. -->"
    cat "$work/FEATURES.md"
  } >"$work/copy"
  cp "$work/copy" "$copy"
  echo "$copy is now FEATURES.md at perusal-corpus $commit"
fi
