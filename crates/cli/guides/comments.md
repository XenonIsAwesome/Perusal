# guide: comments

Drafts are comments kept on this machine until `submit`. The desktop app shows the same drafts.

## Three levels

Put each comment at the level it is about. Don't pin a file-wide or global remark to an arbitrary line.

    inline       --path and --line or --lines   about specific code
    whole file   --path alone                   the file's design, name or place, a test it lacks
    global       neither                        the change as a whole

The host shows a whole-file comment on the file itself (GitHub file comment; GitLab 16.4 or newer, an older one
gets a thread that names the file). If the request does not change that file, `submit` folds it into the summary.

`--path` is always one file, never a directory: put a remark about a folder in a global comment that names it.

## Add one

    perusal-cli comment add --path src/a.rs 'This module does two things; split it.'   # whole file
    perusal-cli comment add --path src/a.rs --line 44 'block_on can deadlock here.'
    perusal-cli comment add --path src/a.rs --lines 88-92 'Extract this into a helper.'
    perusal-cli comment add --path src/a.rs --line 12 --old 'This removed check mattered.'
    perusal-cli comment add 'Overall: good, two fixes needed.'          # global comment, no file

BODY can be `-` (stdin) or come from --body-file. Bodies are Markdown.
Line numbers are the ones the diff shows. `diff --format json` rows carry old_no and new_no, and
`commentable: true` means the host will accept a comment there. A line outside the diff is kept, but
`submit` folds that comment into the summary, and `comment add` warns with code anchor_not_in_diff.
The answer says whether the lines are commentable (`commentable` in JSON).

--line N is one line, --lines A-B a real range (both ends and everything between must be in the diff).
--old means the numbers are old-side: a comment on a removed line.

## Suggestions

    perusal-cli comment add --path src/a.rs --lines 88-92 --suggest 'let x = y;' 'Simplify.'

The suggestion replaces exactly the anchored lines and shows as a diff on the host.
It is stored as a ```suggestion block at the end of the body, so the desktop app renders it too.
It needs --line or --lines, and it cannot be combined with --old.

## Many at once

    perusal-cli comment import findings.json --ai --dedupe

    [{"path":"src/a.rs","start_line":44,"end_line":44,"body":"…","severity":"major"}, …]

severity (blocker, major, minor, nit) becomes a "[major]" prefix. "old_side": true anchors to the old side.
end_line defaults to start_line. An item with a path and no lines is a comment on the whole file; an item with
no path is a global comment.
The import is all or nothing: one bad item rejects the batch with exit 2 and error.item names it.
--dedupe makes a retry safe. --ai tags the drafts so the user sees which ones are yours.
Use --dry-run to validate a file and see how many drafts it would add.

## Review, change, remove

    comment list [--path GLOB] [--ai|--human|--general|--whole-file] [--stale]
    comment show 7        comment edit 7 'new text'        comment delete 7 8 9
    comment delete --ai --yes                              # remove every AI draft

--stale lists drafts whose lines no longer exist (after `review update`).
Give one a new place with `comment relocate 7 --lines 15-17` (--path for another file, --old for base-side lines).
The new lines must be part of the diff. `comment relocate 7 --whole-file` drops the lines and makes it a comment on the file.
Deleting by number never asks. `--ai` and `--all` ask first: without a terminal they exit 7 unless you add --yes.

## Hand over

    perusal-cli comment export
    perusal-cli comment export --format json --out drafts.json

## Leaving the machine

Nothing above posts. `submit` (guide submit) sends the whole review.
`comment publish 7` posts that draft now as a single comment and removes the draft. It is public at once: it asks first,
exits 7 without a terminal unless you add --yes, and --dry-run shows what it would post and as whom.
It refuses stale drafts, lines outside the diff, and a request whose head has moved (run `review update`).

## Do and don't

Do give one finding per draft, at its level (see above), and quote the code you mean in backticks.
Do import findings with --ai --dedupe. Don't post for the user: stop at `submit --dry-run`.

## Next

submit  ·  threads
