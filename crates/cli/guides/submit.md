# guide: submit

`submit` finishes a review. A local branch writes the Markdown export; a pull or merge request is posted to
its host as you. Look before you post: `--dry-run` runs the preflight and changes nothing.

    perusal-cli submit --verdict comment --summary 'Two fixes needed in engine.rs.' --dry-run --json
    perusal-cli submit --verdict comment --summary-file summary.md --yes
    perusal-cli submit --verdict approve --summary 'LGTM.' --keep-drafts

--summary TEXT is the review summary (`-` reads stdin), or give --summary-file FILE.

## Verdicts

```text no-parse
    comment          GitHub, GitLab   needs a summary or at least one draft comment
    approve          GitHub, GitLab   needs nothing; on GitLab approval is a separate call after the comments
    request-changes  GitHub only      needs a summary
```

The default is `comment`. A verdict that breaks its rule exits 2 (`invalid_input`) before anything is written
or sent, for `--dry-run` too; so does request-changes on GitLab. GitHub refuses approve and request-changes
on your own pull request (exit 6, `host_refused`): use comment. A local review accepts all three verdicts.

## Remote: what is posted

The pull or merge request must have been opened first (`review open <URL>`).

```text no-parse
    GitHub   one review call with the summary, the verdict and every inline comment. With comments on whole
             files the review is built as a pending one (that call takes none) and then submitted; nothing shows
             until then, and a failure deletes it. A comment without a file is its own conversation comment,
             posted right after the review.
    GitLab   draft notes (inline, on files, summary, general), then one bulk publish. If a note cannot be
             created, the others are removed again, so nothing is posted. Publishing can take only
             part (see "When only part was posted").
```

A comment on a line or file outside the diff, or whose lines changed since you wrote it (stale), cannot go
on the code: it is added to the summary as `**file:line**: text`.

## Preflight (always runs; --dry-run stops after it)

```text no-parse
    head_current   the pinned head is still the host's head. Otherwise exit 6 (`head_moved`): run
                   `review update`. A local branch review has no host: n/a.
    token          a token for the host with write access, else exit 4 (`auth login HOST --token-stdin`). Remote only.
    own_pr         whether the request is yours (see the GitHub rule above). Remote only.
    drafts         how many go inline, on files, general or folded into the summary.
    progress       warns "N of M files viewed" when files are not viewed. Never blocks.
```

`--dry-run --json` returns the counts, the target (`data.to`, `data.target`) and who it would be posted as
(`data.as`), without changing anything:

    perusal-cli submit --verdict request-changes --summary 'Please fix the deadlock.' --dry-run --json

`data.preflight.drafts` has `total`, `inline`, `file`, `general`, `folded` and `ai`; `data.payload` repeats the counts
that would be sent; `data.preflight.progress` has `viewed` and `files`. `warnings` lists `outside_diff` when
some comments are folded and `progress` when files are unviewed.

## Confirmation

A remote post asks `This posts to <host/project !n> as <user>. Continue? [y/N]` on a terminal. Without a
terminal it exits 7 (`needs_confirmation`) unless `--yes` (or PERUSAL_YES=1) is given. A local export never
leaves the machine, so it asks nothing and `--yes` has no effect on it.

## Local branch reviews

    perusal-cli submit --verdict comment --summary-file summary.md --out review.md

The export goes to stdout, or to --out FILE (local reviews only). It is the same text the desktop app writes
for "Finish review" on a local review: the drafts only, so the summary is checked and echoed in the JSON
(`data.summary`) but not written into the file.

## After submitting

The drafts that were posted or exported are deleted (--keep-drafts keeps them) and the review becomes
`submitted`. A local export is written first: if it cannot be written, nothing changes. A post the host
refuses changes nothing. New work reopens the review: a new draft or a new viewed mark makes it `open` again.

If the connection drops during a post, look at the request (`thread list`) before you submit again.

Leaving a review alone is the same as "Keep for later" in the desktop quit prompt: nothing is lost, the
drafts stay, and `review list --unfinished` still shows it. To throw a review away instead, use
`review discard`.

    perusal-cli review list --unfinished

## When only part was posted

GitLab publishes the comments before the approval call. If it then refuses the approval, the error is
`approval_refused` (exit 6): **the comments are already posted. Do not submit again**, it would post them
twice. The posted drafts are deleted and the review is marked submitted. If you used --keep-drafts, delete
them now (`comment delete --all`).

GitLab can also publish some notes and not others (a line it cannot place, or a publish that fails half
way). That is `host_refused` (exit 6) "Part of the review is posted": the posted drafts are deleted, the
others stay drafts, and the error says whether the summary is out (then do not send it again). If what was
posted could not be checked, it says so and keeps every draft: look at the request (`thread list`) first.

On GitHub, a general comment that fails after the review was accepted gives `host_refused` (exit 6) with
the same rule: do not submit again. The posted drafts are deleted; post the remaining ones with
`comment publish`.

## Agents

Run with --dry-run --json, show the result to the user, and run it for real only when they say so, then with
--yes. Do not add --yes on your own: only the user decides to post. Never choose approve on your own; the
verdict is the user's call. After `approval_refused`, do not retry. Stop at the dry run when unsure.

## Next

threads  ·  ci
