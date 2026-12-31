# guide: threads

The discussion already on the host: list it, read it with the code, answer it.
These need a pull or merge request (`review open <url>` or `--review`) and the network.

**Everything here that changes something is public at once.** It is not a draft and does not wait for `submit`.

## Read

    perusal-cli thread list
    perusal-cli thread list --unresolved --path 'src/*.rs'
    perusal-cli thread list --author alice --json
    perusal-cli thread show 1234

--state open|resolved|all (default all), --unresolved is short for --state open.
--mine keeps threads you wrote in, --author NAME those NAME wrote in, --general those not on a line.
`show` prints the comments and the code around the anchor at the head the review is pinned to.
`side: old` means the line number is in the base file; `outdated` means the host no longer has the line.
A comment on a file as a whole is listed by its path alone (`file_level` in JSON) and is not outdated.

## Ids

A thread id and a comment id are whatever `thread list --json` says; do not make them up.
GitHub: numbers, and `i` + number for conversation comments (they cannot be resolved; a reply adds a new
conversation comment). GitLab: hex discussion ids for threads, numbers for comments.

## Answer

    perusal-cli thread reply 1234 'Fixed in the last commit.' --resolve --dry-run
    perusal-cli thread resolve 1234 5678 --dry-run
    perusal-cli thread unresolve 1234 --dry-run
    perusal-cli thread react 1234 --dry-run                  # +1 (thumbsup on GitLab)
    perusal-cli thread react 1234 --emoji rocket --comment 1240 --dry-run

BODY can be `-` (stdin) or come from --body-file.
Reactions: +1, -1, laugh, confused, heart, hooray, rocket, eyes. --comment CID picks a comment; the
default is the first. `unreact` takes the same options.

## Your own comments

    perusal-cli thread edit 1234 'Clearer wording.' --dry-run
    perusal-cli thread delete 1234 --comment 1240 --dry-run

Without --comment it is your last comment in the thread. Someone else's comment is refused (exit 2).

## Post one draft now

    perusal-cli comment publish 7 --dry-run

Posts that draft as a single comment, outside the review, and removes the draft once the host has it.

## Confirmation

All of the above ask on a terminal. Without one they exit 7 and post nothing unless you add --yes.
--dry-run shows what would be posted, where, and as whom; drop it (and add --yes) to do it.

## Do and don't

Do run with --dry-run first and show the user the text.
Don't add --yes unless the user asked for this exact post. Don't resolve other people's threads to tidy up.

## Next

ci  ·  basics
