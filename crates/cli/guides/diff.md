# guide: diff

Read diffs and files, commit scope, search, anchors.

Read this when you know which files to look at (`guide files` shrinks the review first) and need the code itself: the diff of a
file, the whole file around it, where a word occurs, or what one commit did. Everything works on a local branch review and on an opened pull or merge request.
A request is opened first with `review open <URL>` (guide reviews).

## Read a diff

    perusal-cli diff src/lib.rs
    perusal-cli diff src/lib.rs docs --context 5
    perusal-cli diff 'src/**/*.rs' --exclude-noisy --max-lines 400
    perusal-cli diff --filter 'additions > 100' --sort 'changed desc'
    perusal-cli diff --format split --width 140 src/lib.rs
    perusal-cli diff src/lib.rs --words --ignore-ws

`diff` takes the same file selection as `files` (`PATH...`, `--filter`, `--sort`, `--unviewed`, `--batch`, `--all`, ...). With nothing
named it shows the current batch, so `batch next` followed by `diff` is the reading loop. `--context N` (or `-U N`) sets the lines
of context (default 3), `--full` shows each whole file with the changed lines marked, `--ignore-ws` (`-w`) treats lines that differ
only in whitespace as unchanged, and `--words` marks the words that changed inside a line (`{+added+}` and `[-removed-]`).

The unified text looks like this (old line number, new line number, a mark, the line):

```no-parse
== src/lib.rs  modified  +1 -1
@@ -26,4 +26,4 @@
26 26   fn f26() {}
27    - fn f27() {}
   27 + fn f27_new() {}
28 28   fn f28() {}
```

A hunk header `@@ -26,4 +26,4 @@` says which old and new lines the hunk covers (start, length). A renamed file is shown against
its old name; a pure rename has no lines, only a placeholder row. `--format split` puts old and new side by side (`--width` is the total
width; long lines end in `~`).

## JSON rows

    perusal-cli diff src/lib.rs --json
    perusal-cli diff src/lib.rs --format json --fields files
    perusal-cli diff src/lib.rs --jsonl

`data` has `scope`, `files`, `files_total`, `truncated` and `omitted_rows`. Each file has `path`, `old_path`, `status`, `additions`,
`deletions`, `hunks`, `binary`, `image`, `viewed`, `truncated` and `rows`. Every row has:

    kind          hunk, context, added, removed, placeholder, note, comment or truncated
    old_no        line number in the base (null for added lines and for rows that are not lines)
    new_no        line number in the head (null for removed lines and for rows that are not lines)
    text          the line without its newline; for other kinds the header or the message
    commentable   true when a comment can be anchored on this row, false when it cannot, null when the question does not apply

Added and removed rows carry `words`, the byte ranges of `text` that changed, when you pass `--words`. A hunk row carries `hunk`
(`old_start`, `old_len`, `new_start`, `new_len`).

## Anchors: commentable

`commentable` is the answer `comment add` would give for the same line. A line is commentable when it is a row of the review's diff
with 3 lines of context: changed lines and the 3 lines around them. With `--context 8` the outer context rows are shown but have
`commentable: false`: a comment there is kept, but `submit` folds it into the summary. For a removed row use `old_no` with `--old`;
for every other row use `new_no`.

    perusal-cli comment add --path src/lib.rs --line 27 --old 'Why drop this?'
    perusal-cli comment add --path src/lib.rs --line 27 'Good rename.'

A commit-scoped diff (below) has the commit's own line numbers, which are not the head's, so its rows have `commentable: null`. Read the
line in the whole-review diff before you anchor on it.

## Your drafts in the diff

    perusal-cli diff src/lib.rs --with-comments
    perusal-cli diff --all --with-comments --json

Each draft appears right after the row of the last line it names (a draft on a removed line, made with `--old`, after that removed row).
A draft about the file as a whole comes first. A draft whose lines are not rows of this diff comes last, with `placed: false` in
its `comment` object. Comment rows have `kind: comment` and a `comment` object with `id`, `source` (`draft`), `ai`, `stale`, `side`,
`start_line`, `end_line`, `placed` and `body`. Threads from the host are not shown here: read them with `thread list` (guide threads).
It needs the whole review's diff: with `--commit`, `--range` or `--saved` it exits 2.

## Long output stops, and says so

    perusal-cli diff --all --max-lines 300
    perusal-cli diff src/big.rs --max-lines 0

`--max-lines N` (default 2000) counts rows over all files. When it cuts, the file ends with a row of kind `truncated` that says how many
rows are missing (`omitted`), files after it keep only that row, `data.truncated` is true and `data.omitted_rows` is the total. A
warning with code `truncated` goes to stderr and a hint names the command that prints the rest. `--max-lines 0` never cuts.

## Binary files and images

A binary file is one row of kind `placeholder`: `binary file: 5 bytes -> 6 bytes (not shown as lines)`. A picture says its format and
size on both sides, and the file's `image` object has `format`, `old` and `new` as `[width, height]`. A file over 5 MB on either side is a
placeholder too. A file whose changes are only whitespace has a note when `--ignore-ws` hides them.

## The whole file: cat

    perusal-cli cat src/lib.rs
    perusal-cli cat src/lib.rs --lines 20-60 -n
    perusal-cli cat src/lib.rs --at base
    perusal-cli cat src/lib.rs --at 3f9a2c1 --lines 12
    perusal-cli cat src/lib.rs --json

`cat` prints the file as it is at the head (default), at the base (a renamed file under its old name) or at any commit. The path is from
the repository root. `--lines N` or `A-B` picks a window, `-n` puts the line number in front. At most `--max-lines` (default 2000) lines
are printed; when it cuts, a `truncated` warning and a hint with the next window say so. JSON has `path`, `rev`, `total_lines`,
`first_line`, `last_line`, `truncated`, `omitted_after` and `lines` (`no`, `text`). A missing file exits 3, a binary file exits 2.

## Search

    perusal-cli search 'TODO|FIXME'
    perusal-cli search 'unwrap\(\)' 'src/**/*.rs' --context 2
    perusal-cli search parse_args --side both --whole-files
    perusal-cli search 'fn main' -F -i --filter 'additions > 10'
    perusal-cli search timeout --side old --json
    perusal-cli search 'api_key' --fail-empty --count

`search` takes the same file selection as `files` and looks in the changed lines of those files: added lines on the new side (default),
removed lines with `--side old`, or both. `--whole-files` searches every line of the files instead (with `--side both`: the whole new
file plus the lines only the old one has). The query is a regular expression; `-F` makes it plain text and `-i` ignores case.
`--context N` adds N lines around each match. Rows are `path:line` with `side`, `changed`, `text`, `matches` (byte ranges) and, in JSON,
`before` and `after`. `--fail-empty` exits 9 when nothing matches. A bad regular expression exits 2.

## Commits and commit scope

    perusal-cli commits list
    perusal-cli commits list --context 10 --json
    perusal-cli commits files 3f9a2c1
    perusal-cli commits files 3f9a2c1..9be0a44
    perusal-cli diff --commit 3f9a2c1
    perusal-cli diff --range 3f9a2c1..9be0a44 src
    perusal-cli files --commit 3f9a2c1

`commits list` is the commit graph: the review's commits newest first (`*`, lane 0) and a few commits of the target branch below them
(`o`, lane 1; `--context N` of them). Rows have `sha` (short), `full_sha`, `subject`, `author`, `email`, `parents`, `in_review`,
`lane` and `scoped`. Any unique prefix of a sha works wherever a commit is expected, and so does a branch or tag name that points
at a commit of the review. `commits files` lists what one commit or a range (both ends included, oldest first) changes.

With `--commit` or `--range`, `diff` and `search` read that commit's own change: the lines are the commit's, not the head's.
`OLD..NEW` needs OLD to be the older commit, and both must belong to the review (exit 3 otherwise, exit 2 for the wrong order).

### The saved scope

The desktop app remembers the commit range selected in its Commits panel with the review. `commits scope` shows, sets and clears it:

    perusal-cli commits scope
    perusal-cli commits scope 3f9a2c1..9be0a44
    perusal-cli commits scope 3f9a2c1 --dry-run
    perusal-cli commits scope --clear
    perusal-cli diff --saved
    perusal-cli files --saved

The saved scope applies only when a command is told to use it: `--saved` (which also uses the saved filter and sort). Nothing reads it
by default, so `diff` and `files` without `--saved` always cover the whole review. An explicit `--commit` or `--range` wins over it.

## Next

comments  ·  basics
