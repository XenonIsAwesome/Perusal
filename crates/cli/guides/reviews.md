# guide: reviews

Open, list, rename, pin, discard, inbox, new commits.

A review is one pull request, merge request or local branch that Perusal keeps state for: viewed marks, drafts, the saved view and
where you stopped. The desktop app shows the same reviews in its Recent list. This guide covers local branches, which is what the
command line supports so far; a pull or merge request URL fails with `not_implemented` (exit 1) and says so.

## Open a branch

    perusal-cli review open ~/src/billing:feature/async-invoices
    perusal-cli review open :feature/login
    perusal-cli review open . --title 'Login rework'
    perusal-cli review open . --base release/2.4 --json

The target is `path:branch`, `:branch` (the repository of the current directory, or of `-C`) or `.` (the checked-out branch).
`review open` also makes the review current, so the next commands need no `--review`. It prints the base (the merge-base with the
repository's default branch, or `--base`), the head, the file counts and the progress.

* `--base REF` is remembered for the review, so later commands use it too.
* `--head SHA` pins the review to a commit instead of the branch tip. Drafts follow their lines and the viewed marks of files that
  changed between the two heads are dropped. A plain `review open` follows the branch again.
* `--no-use` opens without making it current. `--no-fetch` is accepted and does nothing: a local branch never uses the network.
* `--dry-run` checks that the repository, branch and base exist and says what would be opened.

## The current review

    perusal-cli review current --short
    perusal-cli review use '#14'
    perusal-cli review unuse

Resolution order for every command: `--review`, `PERUSAL_REVIEW`, the current review, then the repository and branch of the working
directory. `#14` is a review number from `review list`; `@last` is the one opened last. In a script:

    export PERUSAL_REVIEW=$(perusal-cli review current --short)

## List and inspect

    perusal-cli review list --json
    perusal-cli review list --unfinished --status all
    perusal-cli review list --kind local --pinned
    perusal-cli review show --json

`review list` prints pinned reviews first, then the most recently opened. `--status` is `open` (not submitted, the default),
`submitted` or `all`; `--unfinished` keeps the reviews that have drafts or are partly viewed (what the desktop quit prompt asks
about); `--query` matches the title, the target and `#number`. `review show` has everything about one review: base, head, counts,
progress, drafts, the saved view and the saved position.

## The saved view

    perusal-cli review view --filter '!noisy && !generated' --sort 'changed desc'
    perusal-cli review view --preset default
    perusal-cli review view
    perusal-cli review view --clear

The saved view is the filter and sort the desktop app restores when it opens the review. `batch next` follows it, and
`files --saved` lists it. A bad expression is refused with exit 2 and the part that is wrong (`filter:` or `sort:`).

## Name, pin, discard

    perusal-cli review rename 'Login rework'
    perusal-cli review pin
    perusal-cli review unpin
    perusal-cli review discard '#14' --dry-run
    perusal-cli review discard --submitted --yes
    perusal-cli review expire --days 14 --dry-run

A pinned review never expires. `review discard` deletes the review with its drafts, viewed marks, chat and groups; it asks first, and
without a terminal it exits 7 unless you pass `--yes`. Leaving a review alone already means "keep for later". Pass `--yes` only when
the user asked for that deletion. `review expire` applies the retention rule now: submitted or merged reviews that are older than
`--days` (default 30) and not pinned. Always run `--dry-run` first.

## Errors

    exit 2  no review selected, a bad target, a bad filter
    exit 3  the repository, branch, base or saved review does not exist
    exit 1  `not_implemented`: a remote pull or merge request
    exit 7  discard or expire without a terminal and without --yes

## Next

files  ·  basics
