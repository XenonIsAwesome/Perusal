# Automated QA

Runs workflows of [`../catalogue.md`](../catalogue.md) headless on Linux and keeps what they showed: terminal recordings
and pictures of the Perusal window.

```sh
python3 qa/automated/run.py list                                  # every workflow and whether it is automated
python3 qa/automated/run.py run WF-03 WF-21 --build               # some workflows (--build runs cargo build first)
python3 qa/automated/run.py run --type gui                        # every workflow of a type
python3 qa/automated/run.py run --all --forge gitlab              # everything, against the local GitLab
```

## What you need

The build packages are those of `.github/workflows/ci.yml`. On top of them, on Ubuntu 24.04 (the asciinema of 22.04 has no `--cols`, so there install a newer one, e.g. with pipx):

```sh
sudo apt-get install -y git python3 asciinema xvfb xdotool imagemagick mesa-vulkan-drivers fonts-dejavu-core
```

| Package | For |
| --- | --- |
| `asciinema` | the terminal recorder |
| `xvfb` | the virtual desktop |
| `xdotool` | finding the app window, keys and mouse |
| `imagemagick` | screenshots of one window (`import -window`) and checks on them |
| `mesa-vulkan-drivers` | the software Vulkan driver the app renders with when there is no GPU |
| `python3` 3.9+ | the runner; standard library only |

asciinema, not vhs: it is one small distribution package, needs no `ttyd`, `ffmpeg` or headless browser, and its `.cast`
files are text that can be searched, compared and replayed (`asciinema play step01-01-x.cast`).

## Output

```text
qa/automated/results/<forge>/WF-03-local-branch-review-loop/
  step01-01-open-grouping.cast     the recording
  step01-01-open-grouping.txt      the command, its output without escape codes, its exit code
  step02-01-....png                the Perusal window only
  app.log                          what the desktop app printed (gui and hybrid)
  failure.txt                      the traceback, when the test failed
results/<forge>/summary.json       pass, fail or skip per workflow
```

`step01-02` is step 1 of the workflow in the catalogue, second file of that step. A run first empties the folders of the
workflows it runs. `results/` and `.cache/` are not committed; CI uploads `results/`.

`--snapshots DIR` (or `PERUSAL_QA_SNAPSHOTS`) also writes what each terminal workflow printed to `DIR/<forge>/`; the
committed set is `qa/automated/snapshots/`. Sandbox paths are named (`$SANDBOX`, `$PERUSAL`) and very long output is cut.
A `NOT RUN:` file says what a step could not run and why.

```sh
python3 qa/automated/run.py run --type terminal --snapshots qa/automated/snapshots
```

Exit: 0 all that ran passed, 1 a test failed, 2 wrong usage, 3 a workflow named on the command line was skipped (or, with
`--fail-on-skip`, any was).

## In CI

`.github/workflows/qa.yml` runs every automated workflow on each pull request: against GitHub and gitlab.com (both read
only) and against the local GitLab stack, so a new file in `workflows/` is picked up by itself. Each run uploads
`results/` (screenshots, recordings, and each command's text output) as `qa-results-<forge>`, and
the screenshots alone as `qa-screenshots-<forge>`.
Repository secrets:

- `PERUSAL_QA_GITHUB_TOKEN`: a fine-grained token of the corpus owner, "Public repositories (read-only)", no permissions added.
- `PERUSAL_QA_GITLAB_COM_TOKEN`: a gitlab.com personal access token of the corpus owner with `read_api` only.

## The corpus fixture

Local-branch workflows use the fake project of [perusal-corpus](https://github.com/XenonIsAwesome/perusal-corpus),
rebuilt offline by its own `scripts/corpus.py build` (same SHAs as on GitHub). By default the runner clones it once into
`.cache/`; give an existing checkout with `--corpus DIR` or `PERUSAL_QA_CORPUS` (it is not written to). To look at the
fixture yourself:

```sh
python3 qa/automated/run.py setup-corpus /tmp/lanternfish     # builds it and clones it with all corpus/* branches
```

## Forges

Workflows that open a request (`forge=True`) run against `--forge github` (the default) or `--forge gitlab`
(`PERUSAL_QA_FORGE`). Without a token they are skipped, saying what to set; the others still run (`--require-forge` fails instead).

**GitHub**: `PERUSAL_QA_GITHUB_TOKEN` (else `GH_TOKEN` or `GITHUB_TOKEN`), read access to the corpus. Another copy of
the corpus: `PERUSAL_QA_GITHUB_REPO=owner/name`; GitHub Enterprise: `PERUSAL_QA_GITHUB_URL`.

`PERUSAL_QA_GITHUB_READONLY=1` posts nothing on GitHub: a workflow passes what it ran and stops at its first disposable
request (`read-only.txt` says so). CI uses it.

**gitlab.com**: the same corpus as merge requests, read only: `GITLAB_URL=https://gitlab.com`,
`GITLAB_PROJECT=XenonIsAwesome/perusal-corpus`, `GITLAB_TOKEN` (scope `read_api`) and `PERUSAL_QA_GITLAB_READONLY=1`, with
`--forge gitlab`. Perusal asks for `api` to sign in or preflight a submit, so those commands are marked `NOT CHECKED`
(a workflow stops at a refused sign-in). gitlab.com rate limits a run: on a read-only forge the harness waits as long as it
is told and runs the command again.

**Local GitLab**: the Docker stack of perusal-corpus (`scripts/gitlab_stack.py`, ticket PER-77). It sets `GITLAB_URL`, `GITLAB_TOKEN`, `GITLAB_PROJECT` and `PERUSAL_CA_FILE`,
which is all the harness reads:

```sh
cd ../perusal-corpus
python3 scripts/gitlab_stack.py up        # first start: about 12 minutes, 5 GB of memory
python3 scripts/gitlab_stack.py run python3 ../Perusal/qa/automated/run.py run --all --forge gitlab --corpus .
python3 scripts/gitlab_stack.py down
```

Numbered requests of the corpus are only read (and given local drafts and dry runs). Workflows that post
(`ctx.disposable()`) do it on a `tmp-*` request made by the corpus's `corpus.py activity disposable`, which is closed
afterwards; on GitHub the token therefore needs write access to the corpus. Recorded output and `app.log` have the token
replaced by `[redacted]`.

Behind a proxy that refuses GitHub's GraphQL API, account-wide search or branch deletion (a Claude Code cloud session
does), thread resolve and `mr list` are recorded as not run and the disposable request's branches are left.

WF-27 does a release build and needs `rpm` and `cpio` for the rpm; without `appimagetool` or `flatpak-builder` it says so.

## Adding a test

One file in `workflows/`, one function per catalogue workflow. The catalogue's `Type` decides what it may record:
`terminal` records commands, `gui` screenshots, `hybrid` both (and must leave both).

```python
from harness.context import workflow


@workflow("WF-10")                      # add forge=True when it opens a request: ctx.url(3)
def draft_comments(ctx):
    """Step 1: add a draft on a removed line."""
    repo = ctx.corpus_clone()
    ctx.cli("review", "open", ".:corpus/pr/old-side", "--base", "corpus/trunk", cwd=repo)   # setup, not recorded
    ctx.terminal(1, "add draft", ["perusal-cli", "comment", "add", "General note."], cwd=repo,
                 expect=[r"draft #1"])
    ctx.check(ctx.cli_json("comment", "list", cwd=repo), "no draft was saved")
```

| Block | Does |
| --- | --- |
| `ctx.terminal(step, label, argv, cwd, expect_exit, expect, timeout)` | records a command in a pseudo terminal, checks its exit code and output; `inputs=[(pattern, keys)]` types at it |
| `ctx.record(...)`, `ctx.shell(...)`, `ctx.note(...)` | a `perusal-cli` command, a shell line, a "not run" note |
| `with ctx.app(*args) as app:` | starts `perusal` on the virtual desktop, first-run setup skipped (`onboarded=False` keeps it) |
| `ctx.screenshot(app, step, label)` | saves the app window; a blank picture fails |
| `app.key("t")`, `app.type("...")`, `app.click(x, y)` | input; each waits until the window stops changing |
| `app.pixels(region)` | digest of the window or a region, to assert something changed |
| `ctx.cli(...)`, `ctx.cli_json(...)` | unrecorded `perusal-cli`, for setup and for checking state |

Every test gets empty data, config and home folders, and a clone of the fixture when it asks; nothing of yours is read.

A screenshot cannot be read by the test. Assert state through the CLI (both use one database), or that a region changed,
and look at the picture when you write the test. Two things to know about the app: the filter box keeps the keyboard after
Enter (click elsewhere before a shortcut), and the window is 1480x900, so click coordinates are stable.

Harness tests (no app and no forge needed):

```sh
python3 -m unittest discover -s qa/automated/tests
```
