# guide: recipes

Command sequences for common jobs. Run the lines in order and read each result before the next one. `guide <subject>` has the
options; `--json` on any command gives one stable document.

Replace `github.com/o/r#5` with your request, and the ids (`1234`) and line numbers with the ones the commands print.

## Triage a huge request

Summarise, narrow, then read in batches. Never start with `diff` of everything.

    perusal-cli review open github.com/o/r#5 --json
    perusal-cli files summary --json
    perusal-cli files summary --by ext --filter '!noisy && !generated'
    perusal-cli files --filter '!noisy && !generated' --sort 'changed desc' --limit 20 --json
    perusal-cli review view --filter '!noisy && !generated' --sort 'changed desc'
    perusal-cli batch list --limit 20 --json
    perusal-cli batch show --json
    perusal-cli diff --json --max-lines 200
    perusal-cli batch next --mark --json
    perusal-cli viewed progress --exclude-noisy --json

`review view` saves the filter and sort; `batch` and a `diff` with no file named follow it. `batch next --mark` marks the batch
you are leaving as viewed, so repeat `diff` and `batch next --mark` until `viewed progress` is full.

## Review a pull request for the user

The agent loop. It ends at the dry run: posting is the user's decision.

    perusal-cli review open github.com/o/r#5 --json
    perusal-cli files --filter '!noisy && !generated' --sort 'changed desc' --fields path,additions,deletions,batch --json
    perusal-cli diff a.txt --json --max-lines 200
    perusal-cli comment import findings.json --ai --dedupe --json
    perusal-cli comment list --ai --json
    perusal-cli submit --verdict comment --summary-file summary.md --dry-run --json

`findings.json` is the array `guide comments` describes; `summary.md` is the text of the review. Show the user the drafts and the
dry run. Only when they ask you to post it:

    perusal-cli submit --verdict comment --summary-file summary.md --yes --json

## Answer feedback on your own pull request

    perusal-cli review open github.com/o/r#5 --json
    perusal-cli thread list --unresolved --json
    perusal-cli thread show 1234 --json
    perusal-cli review check
    perusal-cli review update
    perusal-cli thread reply 1234 'Fixed in the last commit.' --resolve --dry-run
    perusal-cli thread resolve 1234 --dry-run

`thread reply` and `thread resolve` are public at once. Show the user the dry run, then repeat the line with `--yes` in place of
`--dry-run` when they ask.

## Gate a script on CI

    perusal-cli ci status github.com/o/r#5 --json
    perusal-cli ci wait github.com/o/r#5 --timeout 30m && ./deploy.sh

`ci wait` exits 0 only when every check passed, 10 on a failure or cancellation and 11 on a timeout, so `&&` runs the next step
only on green. To refuse to act on code the review has not seen, add the head check:

    perusal-cli review check --strict

It exits 6 when the host has a newer head than the review.

## Follow a request that keeps changing

    perusal-cli review check --json
    perusal-cli watch --once --jsonl
    perusal-cli review update --dry-run
    perusal-cli review update
    perusal-cli comment list --stale
    perusal-cli files --unviewed --json

Repeat the first two lines at your own interval until `review check` says `new_commits` or `force_pushed` (stop if it says `merged` or `closed`); `watch --once`
prints what else changed since its last look (threads, checks), and its first run only records a starting point. Do not wait
with `watch --until new_commits`: a force-push is a `force_pushed` event, so that wait would not end. `review update` moves the pinned head: drafts follow their lines, changed files go back
to unviewed. A draft listed as stale lost its lines; give it a new place with
`perusal-cli comment relocate 7 --lines 15-17`. Then go back to the first line: nothing that happened in between is lost.

## Hand drafts to the desktop app

The app and the command line share one database, so the drafts are already there.

    perusal-cli comment list --json
    perusal-cli gui open
    perusal-cli gui refresh

`gui open` shows the current review (start the app if none runs). `gui refresh` makes a running app re-read the drafts and
viewed marks written since; it does not move the review to a new head. The user reads, edits and submits from there.

## Next

admin  ·  basics
