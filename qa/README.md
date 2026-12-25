# QA

| File | What it is |
| --- | --- |
| [catalogue.md](catalogue.md) | The workflows: the source of truth for QA |
| [corpus-FEATURES.md](corpus-FEATURES.md) | A copy of `FEATURES.md` of [perusal-corpus](https://github.com/XenonIsAwesome/perusal-corpus), the fixture repository |
| [migrated.md](migrated.md) | Which workflow covers each item of the older checklists |

The manual QA helper lives in `qa/manual`; the automated harness is in [`automated`](automated/README.md). Both read
`catalogue.md`.

## Manual QA helper

```sh
cargo run -p perusal-qa-manual                 # then open http://127.0.0.1:8797/
cargo run -p perusal-qa-manual -- --port 9000 --catalogue /path/to/catalogue.md
cargo test -p perusal-qa-manual
```

It shows one workflow at a time, with Working, Not working, Add note and Skip (to the end of the queue). "Summary" lists
the results (with "Check again") and "Export results" saves them as Markdown. Progress is kept in the browser's session
storage, which is lost when the tab closes: use "Save progress" and "Load progress" to keep it, or to move it to another
computer or person. The catalogue is read again on every click, so it can change during a run; results stay with their
workflow (matched by title, so a retitled one is checked again) and those of removed workflows are still reported.

The **Setup** panel prepares a tester: the commands that check out and build the branch under test (type another name
in "Branch under test"), the corpus and its local GitLab, read on every click from the corpus checkout (its README,
merge request table and numbers), and on each workflow the local GitLab's merge requests for it. The corpus is looked
for next to the Perusal checkout; `--corpus DIR` names another place. The page runs nothing: copy the commands into a
terminal.

## Format

Each workflow is a level-2 heading followed by three fields and two sections, in this order:

```text
## WF-07: Title

- Type: terminal | gui | hybrid
- Corpus: #6, #21
- Covers: PER-18, PER-62        (ticket numbers, or `none`)

### Steps

1. A step. Commands go in `sh` blocks under it.

### Expected

- One observable result per line.
```

* **Type** is how the automated harness runs it: `terminal` drives `perusal-cli`, `gui` drives the desktop app on a display,
  `hybrid` needs both.
* **Corpus** names requests of perusal-corpus by number, at least one; each must be in `corpus-FEATURES.md`, and every
  request the steps or results use (`$C/pull/N`, `#N`) must be listed.
* IDs run `WF-01`, `WF-02`, ... without gaps.
* `sh` blocks hold one command per line. A `perusal-cli` line must parse against the real command tree.

`cargo test -p perusal-cli --test qa_catalogue` checks all of this.

## Adding a check when a bug is found

1. Fix the bug with an automated test first (a headless crate when possible, see `CLAUDE.md`).
2. If the check still needs a person or a real host, add a step or an expected result to the workflow it belongs to.
   Add a new workflow only when none fits: the catalogue should stay a manageable number.
3. If the corpus cannot show it, add the case to perusal-corpus, then refresh the copy.

## Refreshing the corpus copy

```sh
scripts/refresh-corpus.sh                        # from GitHub
scripts/refresh-corpus.sh ../perusal-corpus      # from a checkout, at its current commit
scripts/refresh-corpus.sh --check                # exit 1 if the copy is stale; writes nothing
```

The header records the git blob of the copied file, and the format test fails if the copy no longer matches it. CI has
no network to the corpus, so only `--check` finds a stale copy. When to refresh: `docs/cli-workflow.md`,
"QA and the corpus".
