# guide: submit

`submit` finishes a review. On a remote pull or merge request it will be one atomic post: GitHub in a single
review call, GitLab as draft notes followed by a bulk publish (the drafts are removed again if that fails, so
nothing is half posted). That is coming with remote support: today `submit` on a remote request exits 1 with
`not_implemented` and changes nothing.

A local branch review works now. `submit` writes the Markdown export (to stdout, or to --out FILE) and marks
the review `submitted`. It is the same text the desktop app writes for "Finish review" on a local review.
Nothing leaves the machine, so it asks for no confirmation and `--yes` has no effect on it.

    perusal-cli submit --verdict comment --summary 'Two fixes needed in engine.rs.' --dry-run --json
    perusal-cli submit --verdict comment --summary-file summary.md --out review.md
    perusal-cli submit --verdict approve --summary 'LGTM.' --keep-drafts

--summary TEXT is the review summary (`-` reads stdin), or give --summary-file FILE. On a local review the
Markdown holds the drafts only, exactly like the desktop export, so the summary is checked and echoed in the
JSON (`data.summary`) but is not written into the file.

## Verdicts

```text no-parse
    comment          GitHub, GitLab   needs a summary or at least one draft comment
    approve          GitHub, GitLab   needs nothing; on GitLab approval is a separate call after the comments
    request-changes  GitHub only      needs a summary
```

The default is `comment`. A verdict that breaks its rule exits 2 (`invalid_input`) before anything is written,
for `--dry-run` too. GitHub refuses approve and request-changes on your own pull request: use comment.
The GitLab approval call and the GitHub rule belong to the remote path (coming with remote support); a local
review accepts all three verdicts.

## Preflight (always runs; --dry-run stops after it)

```text no-parse
    head_current   the pinned head is still the host's head. Otherwise exit 6: run `review update`.
                   A local branch review follows its branch, so this is reported as n/a.
    drafts         how many go inline, how many are general, how many are folded into the summary
                   because their line is not part of the diff.
    progress       warns "N of M files viewed" when files are not viewed. Never blocks.
```

`--dry-run --json` returns the counts without changing anything:

    perusal-cli submit --verdict request-changes --summary 'Please fix the deadlock.' --dry-run --json

`data.preflight.drafts` has `total`, `inline`, `general`, `folded` and `ai`; `data.payload` repeats the counts
that would be sent; `data.preflight.progress` has `viewed` and `files`. `warnings` lists `outside_diff` when
some comments sit outside the diff and `progress` when files are unviewed. A comment on a line outside the
diff is kept: a host would fold it into the summary, the local export keeps it in place under its file and line.

## After submitting

The drafts are deleted (--keep-drafts keeps them) and the review becomes `submitted`. The export is written
first: if it cannot be written (a bad --out path, a full disk) the drafts and the review state are untouched.
New work reopens the review: a new draft or a new viewed mark makes it `open` again, and the next `submit`
exports whatever drafts exist then.

Leaving a review alone is the same as "Keep for later" in the desktop quit prompt: nothing is lost, the
drafts stay, and `review list --unfinished` still shows it. `--dry-run`, a refused verdict and a failed write
all leave it that way. To throw a review away instead, use `review discard`.

    perusal-cli review list --unfinished

## GitLab approval refused (coming with remote support)

GitLab publishes the comments before the approval call. If it then refuses the approval, the error
(code approval_refused, exit 6) will say the comments are already posted. Do not submit again: it would post
them twice. Delete your local drafts instead.

## Agents

Run with --dry-run --json, show the result to the user, and run it for real only when they say so. Do not
add --yes on your own: a remote post needs it without a terminal, and only the user decides that. Never
choose approve on your own; the verdict is the user's call. Stop at the dry run when unsure.

## Next

threads  ·  ci
