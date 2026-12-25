# guide: reviews

Open, list, rename, pin, discard, inbox, new commits.

A review is one pull request, merge request or local branch that Perusal keeps state for: viewed marks, drafts, the saved view and
where you stopped. The desktop app shows the same reviews in its Recent list. A pull or merge request is opened once from its URL
(that is the only step that needs the network); after that `files`, `batch`, `viewed`, `diff` and the rest work on it from what is
saved, exactly as on a local branch.

## Open a pull or merge request

    perusal-cli review open https://github.com/o/r/pull/5
    perusal-cli review open github.com/o/r#5
    perusal-cli review open git.acme.dev/group/project!9 --json
    perusal-cli review open github.com/o/r#5 --head 3f2a9c1
    perusal-cli review open github.com/o/r#5 --no-fetch

The target is the request's URL, or the short form `HOST/PROJECT#N` (GitHub) / `HOST/PROJECT!N` (GitLab; the project may have
subgroups). Opening resolves the host, signs in with the token store (`auth login`; no token is exit 4 with that hint), fetches the
request into a partial-clone cache under the data folder (`PERUSAL_GIT_BASE` points it at a mirror), indexes the files, pins the
head and saves what the host said: title, author, state, CI and the host's head.

* The review is pinned to a head. Opening it again asks the host again but keeps the pin; `review show` and `review open` say when
  the host has a newer head (`host.behind` in JSON). `review update` takes it.
* `--head SHA` pins to another commit of the request (one the cache has). `--no-fetch` reopens from what is saved and never asks
  the host; with `--offline` a request that needs the network fails with exit 5 (`offline`, retryable) instead.
* `--dry-run` asks the host and says what would be opened; it clones and saves nothing.
* `--base` is for local branches. A request's base is the target branch the host names.

## Requests on the host

    perusal-cli mr list --role reviewer
    perusal-cli mr list --role author --state all --host git.acme.dev
    perusal-cli mr list github.com/o/r --role any --label bug --draft exclude
    perusal-cli mr list --role assignee --author '@me' --query cache --json
    perusal-cli mr show github.com/o/r#5 --description
    perusal-cli mr find
    perusal-cli mr find --branch feature/login
    perusal-cli mr url github.com/o/r#5 --ci
    perusal-cli mr open github.com/o/r#5

`mr list` asks every host you have a token for (or `--host`, or the host of `HOST/PROJECT`). `--role` is `reviewer` (waiting for
your review, the default), `author`, `assignee`, or `any` (everything in repositories you can review in). GitHub cannot say
reliably which pull requests wait for your review, so on GitHub `reviewer` answers as `any` and a `role_fallback` warning says so.
`--state` is `open` (default), `merged`, `closed` or `all`. `--author`, `--assignee`, `--label` (repeat for all of them),
`--query` and `--draft include|exclude|only` narrow the rows; `@me` is your login on that host. A host without a token is skipped
with a warning; a host that fails is a warning too, unless every host failed, then the error (exit 5 for offline or rate limited).

`mr show` reads the request from the host (state, CI, reviewers, threads; `--description` adds the text). `mr find` looks up the open
request whose source branch is checked out, through the `origin` remote: exit 3 when there is none. `mr url` prints the web address,
`--ci` the pipeline or checks page and `--deep` a `perusal://` link that opens the request in the desktop app. `mr open` opens the
web address in the browser (`--dry-run` only prints it). Name the request, or leave it out to use the current review.

    perusal-cli mr request-review alice carol --dry-run
    perusal-cli mr request-review alice carol --yes

`mr request-review` asks people to review the request and the host notifies them. It posts as the user, so without a terminal it
exits 7 unless `--yes` is given: pass it only when the user asked for that.

## New commits on the host

    perusal-cli review check
    perusal-cli review check --strict
    perusal-cli review update --dry-run
    perusal-cli review update
    perusal-cli review update --to 3f2a9c1
    perusal-cli review refresh --all

`review check` asks the host and says one of: `up_to_date`, `new_commits` (how many), `force_pushed`, `merged` or `closed`. With
`--strict` it exits 6 (`head_moved`) unless the review is up to date, which is the line for a script that must not review stale code.
`review update` moves the pinned head to the host's newest commit (or `--to SHA`). Drafts follow their lines; a draft whose lines
changed or vanished is kept, marked stale and listed (`comment list --stale`). A viewed mark stays only on a file that did not change
between the two heads; changed files go back to unviewed, and the report names them. Run it with `--dry-run` first: it reports what
would be kept, lost and unmarked and writes nothing. `review refresh` saves the host's current state (request state, CI, head)
without moving the pin; `--all` does it for every remote review that is not submitted, merged or closed, and one failing host does
not hide the others.

    perusal-cli viewed mark --sync

`viewed mark --sync` also tells GitHub which files are viewed (GitLab keeps no such state, so its marks stay local; a warning says so).

## Open a local branch

    perusal-cli review open ~/src/billing:feature/async-invoices
    perusal-cli review open :feature/login
    perusal-cli review open . --title 'Login rework'
    perusal-cli review open . --base release/2.4 --json

The target is `path:branch`, `:branch` (the repository of the current directory, or of `-C`) or `.` (the checked-out branch).
`review open` also makes the review current, so the next commands need no `--review`. It prints the base (the merge-base with the
repository's default branch, or `--base`), the head, the file counts and the progress.

* `--base REF` is remembered for the review, so later commands use it too.
* `--head SHA` pins the review to a commit instead of the branch tip. Drafts follow their lines and the viewed marks of files that
  changed between the two heads are dropped. A plain `review open` moves it to the branch's tip again.
* `--no-use` opens without making it current. `--no-fetch` does nothing for a local branch: it never uses the network.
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

    exit 2  no review selected, a bad target, a bad filter, a local branch where a request is needed
    exit 3  the repository, branch, base, commit or saved review does not exist; `mr find` found no request
    exit 4  no token for the host, or the host rejected it (`auth login HOST --token-stdin`)
    exit 5  `offline` (also `--offline` when the network is needed) or `rate_limited`; both are retryable, JSON has `retry_after`
    exit 6  `review check --strict` found the review behind the host (`head_moved`); the host refused (`host_refused`)
    exit 7  discard, expire or request-review without a terminal and without --yes

## Next

files  ·  basics
