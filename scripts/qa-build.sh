#!/usr/bin/env bash
# Build the tip of the integration branch in a throwaway worktree so it can be QA'd
# without touching a dev checkout. Linux only. Never pushes anything.
set -euo pipefail

DEFAULT_REF="origin/feat/perusal-cli"

usage() {
  cat <<USAGE
Usage: scripts/qa-build.sh [REF] [--db copy|fresh|real] [--tag] [-h|--help]

  REF          git ref to build (default: $DEFAULT_REF)
  --db MODE    copy  (default) copy your current database to a temp file
               fresh use an empty temp database
               real  use your real database (asks for confirmation)
  --tag        create a local tag qa/<YYYY-MM-DD>-<n> on REF and print the push
               command (it never pushes)

Does: git fetch, worktree of REF under ~/.cache/perusal-qa/<short-sha>, release
build of the desktop app (perusal) and perusal-cli, then prints the binary paths,
the commits since the latest qa/* tag and launch commands with PERUSAL_DB set.
Database path logic matches crates/ui/src/model.rs: PERUSAL_DB, else
\$PERUSAL_HOME/perusal.sqlite, else \$XDG_DATA_HOME/perusal/perusal.sqlite,
else ~/.local/share/perusal/perusal.sqlite.
USAGE
}

ref="$DEFAULT_REF"; db_mode="copy"; do_tag=0; ref_set=0
while [ $# -gt 0 ]; do
  case "$1" in
    -h|--help) usage; exit 0 ;;
    --db) [ $# -ge 2 ] || { echo "--db needs copy|fresh|real" >&2; exit 2; }; db_mode="$2"; shift 2 ;;
    --db=*) db_mode="${1#--db=}"; shift ;;
    --tag) do_tag=1; shift ;;
    -*) echo "unknown option: $1" >&2; usage >&2; exit 2 ;;
    *) [ "$ref_set" -eq 0 ] || { echo "only one REF allowed" >&2; exit 2; }; ref="$1"; ref_set=1; shift ;;
  esac
done
case "$db_mode" in copy|fresh|real) ;; *) echo "--db must be copy, fresh or real" >&2; exit 2 ;; esac

repo="$(git rev-parse --show-toplevel)"
cd "$repo"

echo "==> fetching"
git fetch --tags origin

sha="$(git rev-parse --verify "$ref^{commit}")"
short="$(git rev-parse --short=10 "$sha")"
wt="$HOME/.cache/perusal-qa/$short"

# Same default path logic as crates/ui/src/model.rs (db_path / data_dir).
real_db="${PERUSAL_DB:-}"
if [ -z "$real_db" ]; then
  if [ -n "${PERUSAL_HOME:-}" ]; then data="$PERUSAL_HOME"
  elif [ -n "${XDG_DATA_HOME:-}" ]; then data="$XDG_DATA_HOME/perusal"
  else data="$HOME/.local/share/perusal"; fi
  real_db="$data/perusal.sqlite"
fi

prev_tag="$(git tag --list 'qa/*' --sort=-creatordate | head -n1)"

if [ ! -d "$wt" ]; then
  echo "==> creating worktree $wt"
  mkdir -p "$(dirname "$wt")"
  git worktree add --detach "$wt" "$sha"
else
  echo "==> reusing worktree $wt"
fi

echo "==> release build (shared target dir, first run is slow)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$HOME/.cache/perusal-qa/target}"
( cd "$wt" && cargo build --release -p perusal-ui -p perusal-cli )

case "$db_mode" in
  copy)
    qa_db="$(mktemp -d "${TMPDIR:-/tmp}/perusal-qa-db.XXXXXX")/perusal.sqlite"
    if [ -f "$real_db" ]; then
      cp "$real_db" "$qa_db"
      for ext in -wal -shm; do [ -f "$real_db$ext" ] && cp "$real_db$ext" "$qa_db$ext"; done
    else
      echo "note: no database at $real_db, the copy starts empty" >&2
    fi ;;
  fresh)
    qa_db="$(mktemp -d "${TMPDIR:-/tmp}/perusal-qa-db.XXXXXX")/perusal.sqlite" ;;
  real)
    echo "WARNING: this build may migrate the schema of your real database:"
    echo "  $real_db"
    read -r -p "Type 'yes' to use it: " answer
    [ "$answer" = "yes" ] || { echo "aborted"; exit 1; }
    qa_db="$real_db" ;;
esac

tag_name=""
if [ "$do_tag" -eq 1 ]; then
  day="$(date +%F)"; n=1
  while git rev-parse -q --verify "refs/tags/qa/$day-$n" >/dev/null; do n=$((n+1)); done
  tag_name="qa/$day-$n"
  git tag "$tag_name" "$sha"
fi

echo
echo "== QA build $short ($ref) =="
echo "desktop app : $CARGO_TARGET_DIR/release/perusal"
echo "cli         : $CARGO_TARGET_DIR/release/perusal-cli"
echo "database    : $qa_db ($db_mode)"
echo
if [ -n "$prev_tag" ]; then
  echo "Commits since $prev_tag:"; git log --oneline "$prev_tag..$sha"
else
  echo "No qa/* tag yet. Recent commits:"; git log --oneline -n 30 "$sha"
fi
echo
echo "Launch (copy and paste):"
echo "  PERUSAL_DB='$qa_db' '$CARGO_TARGET_DIR/release/perusal'"
echo "  PERUSAL_DB='$qa_db' '$CARGO_TARGET_DIR/release/perusal-cli' --help"
if [ -n "$tag_name" ]; then
  echo
  echo "Created local tag $tag_name on $short. To publish it (not done for you):"
  echo "  git push origin $tag_name"
fi
echo
echo "Remove the worktree when done: git worktree remove --force '$wt'"
