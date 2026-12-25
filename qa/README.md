# QA

| File | What it is |
| --- | --- |
| [catalogue.md](catalogue.md) | The workflows: the source of truth for QA |
| [corpus-FEATURES.md](corpus-FEATURES.md) | A copy of `FEATURES.md` of [perusal-corpus](https://github.com/XenonIsAwesome/perusal-corpus), the fixture repository |
| [migrated.md](migrated.md) | Which workflow covers each item of the older checklists |

The manual QA helper will live in `qa/manual` and the automated harness in `qa/automated`; both read `catalogue.md`.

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
* **Corpus** names requests of perusal-corpus by number; each must be in `corpus-FEATURES.md`.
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
git clone --depth 1 https://github.com/XenonIsAwesome/perusal-corpus /tmp/perusal-corpus
{ echo "<!-- Vendored from github.com/XenonIsAwesome/perusal-corpus FEATURES.md at $(git -C /tmp/perusal-corpus rev-parse HEAD). Refresh with qa/README.md; do not edit here. -->"
  cat /tmp/perusal-corpus/FEATURES.md; } > qa/corpus-FEATURES.md
```
