# guide: files

List, summarise, filter, sort, batches, viewed marks.

Read this when a review has more files than you can read. The aim is to shrink it first, then read what is left in batches.

## Shrink it

    perusal-cli files summary --json
    perusal-cli files summary --by ext --top 5
    perusal-cli files summary --by dir --depth 1 --filter '!noisy'

`files summary` gives the totals (files, lines added and removed, noisy, generated, binary and whitespace-only counts), the viewed
progress, and the biggest directories, extensions, languages or statuses. `--by` is `dir`, `ext`, `language` or `status`; `--depth`
cuts directories to that many folders; `--top` is how many rows to show (the rest are counted in `groups_more`). A file at the top of
the repository is in `(root)`.

## List files

    perusal-cli files --filter '!viewed && additions > 50' --sort 'changed desc' --limit 20
    perusal-cli files 'src/**/*.rs' --fields path,additions,deletions --json
    perusal-cli files docs --unviewed --exclude-noisy
    perusal-cli files --group --json
    perusal-cli files --tree
    perusal-cli files --filter 'ext == "lock"' --fail-empty

Every row has `path`, `status`, `additions`, `deletions`, `flags`, `viewed`, `noisy`, `generated`, `binary`, `whitespace_only`,
`comments`, `unresolved`, `ai`, `hunks`, `size`, `ext`, `language`, `old_path` and `batch` (the batch of the listed files the row is in; `--group`
turns grouping on for it and shows the column). `flags` is a list such as
`viewed`, `noisy`, `generated`, `binary`, `whitespace`, `ai`, `c3` (three comments) and `u1` (one unresolved thread). Use `--fields`
to keep only the keys you need, `--limit` and `--offset` to page, and `--count` for how many match. With `--json` the envelope's
`page.next_offset` says where to continue.

## Selecting files

The same options work in `files`, `viewed` and (later) `diff` and `search`:

    PATH...             paths or quoted globs; a folder selects what is inside it. A glob without '/' matches the file name anywhere.
    --filter EXPR       the filter language (guide filter). It runs over every file of the review, then the options below narrow.
    --sort EXPR         tiers such as 'changed desc, path asc'
    --preset NAME       a saved preset; `default` is the project default, else the global one
    --saved             the saved view: its filter, sort and commit range
    --commit SHA        files touched by one commit of the review
    --range OLD..NEW    files touched by a range of commits, both ends included
    --batch             the current batch
    --all               every file
    --hide-ws           leave out whitespace-only files
    --unviewed          only files not marked viewed
    --exclude-noisy     leave out lockfiles, generated, minified, huge and binary files

Nothing implicit is applied: the saved view, presets and the commit scope take part only when you name them. An explicit `--filter` or
`--sort` replaces that part of a preset or of the saved view. A bad filter or sort exits 2 and names which one is wrong. A path that
matches nothing is a warning (`path_matched_nothing`), and with `--fail-empty` an empty result exits 9.

## Batches

A batch is one file, a manual group, or a group the grouping rules made (when the `group_related` setting is on). The batches
follow the saved view (`review view`), so set the view first.

    perusal-cli batch list --json
    perusal-cli batch show
    perusal-cli batch next --mark
    perusal-cli batch next --unviewed
    perusal-cli batch back
    perusal-cli batch group src/a.rs src/a_test.rs
    perusal-cli batch ungroup src/a.rs
    perusal-cli batch ungroup --all

`batch next` moves to the next batch, wraps after the last one, saves the position with the review and prints the new batch. It never
marks anything viewed by itself: `--mark` marks the batch you are leaving, `--unviewed` skips batches that are already done. `batch
back` goes back one batch and does not wrap. `batch group` needs at least two files; files that were in another manual batch leave it.
With `--dry-run` these commands show where they would go and save nothing.

## Grouping rules

    perusal-cli rules list
    perusal-cli rules test go-tests
    perusal-cli rules add go-tests --label 'Go with tests' --pattern '^(?:.*/)?(?P<stem>[^/]+?)(?:_test)?\.go$'
    perusal-cli rules disable c-cpp
    perusal-cli rules remove go-tests --yes

A rule is a regex with a named group `stem`: files that match the same rule with the same stem go in one batch, across folders.
`rules test` shows what a rule (an id, or a pattern) would group in the current review before you save it. Built-in rules can only be
disabled. The rules live in the settings file the desktop app uses. `rules remove` asks first and needs `--yes` without a terminal.

## Viewed marks

    perusal-cli viewed mark
    perusal-cli viewed mark src/a.rs 'docs/**'
    perusal-cli viewed mark --filter 'noisy || generated'
    perusal-cli viewed mark --all --exclude-noisy
    perusal-cli viewed unmark --batch
    perusal-cli viewed list --unviewed --json
    perusal-cli viewed progress --json

With nothing named, `viewed mark` and `viewed unmark` act on the current batch. `viewed progress` prints viewed over total, also
without the noisy files. `--sync` is accepted and only warns for a local branch, which has no host to tell.

## Walking by hand

    perusal-cli walk
    perusal-cli walk --unviewed --pager less

`walk` is for people: it shows the current batch's diff (your drafts under their lines) and asks what next. Enter or `n`
next, `b` back, `v` mark the batch viewed (again to unmark), `c` comment, `d` show again, `q` quit. Next never marks a batch
viewed. It walks the saved view in the saved order and keeps the same position as `batch next`. `--dry-run` saves nothing.
Without a terminal it exits 2 (`needs_terminal`): agents use `batch next` and `diff`.

## An agent's loop

    perusal-cli review open . --json
    perusal-cli files summary --json
    perusal-cli review view --filter '!noisy && !generated' --sort 'changed desc'
    perusal-cli batch next --mark --json

## Next

filter  ·  diff  ·  comments
