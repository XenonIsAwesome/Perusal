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
sudo apt-get install -y git python3 asciinema xvfb xdotool imagemagick xclip openbox x11-utils \
     mesa-vulkan-drivers fonts-dejavu-core fonts-inter fonts-jetbrains-mono
```

| Package | For |
| --- | --- |
| `asciinema` | the terminal recorder |
| `xvfb` | the virtual desktop |
| `xdotool` | finding the app window, keys and mouse |
| `imagemagick` | screenshots of one window (`import -window`) and checks on them |
| `xclip` | reading what the app put on the clipboard |
| `openbox` | a window manager, for the window steps (move, resize, maximize, minimize) |
| `x11-utils` | `xwininfo`, to see whether the window is on screen |
| `fonts-inter`, `fonts-jetbrains-mono` | the app's own fonts; without them text is wider and the GUI tests' positions miss |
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

## Hybrid workflows

The hybrid workflows (WF-06, 07, 09, 13, 14, 18, 19, 20, 21) have the command line drive the desktop app and keep both
kinds of evidence: `.txt` snapshots of each command and pictures of the app's window only. `harness/hybrid.py` has what
they share: `gui_open` records `perusal-cli gui open` (which starts the app on the virtual desktop when none runs) and
`gui_refresh` records `perusal-cli gui refresh`. Besides the packages above they use:

- `zsh`, `fish`, `pwsh` and `elvish` load the completion scripts (WF-19; without `elvish` that one is NOT CHECKED).
- `dunst`, `dbus-daemon`, `dunstctl` and `notify-send` (WF-14): a real notification daemon on a session bus of the
  test's own, asked what it received (`harness/notifications.py`).
- `tesseract` and ImageMagick (WF-06): the folder names and counts in the app are read from its picture
  (`harness/ocr.py`).
- `node`, a global `playwright` with its Chromium, `zip` and `xdg-utils` (WF-20): the extension is built and loaded
  into Chromium, its button is clicked, and the browser opens the link with the handler `gui register` wrote
  (`harness/browser.js`). The request page is a stub the browser serves itself, as the button depends on the address
  alone.

Write steps follow the same rule as below:

```sh
python3 qa/automated/run.py run WF-06 WF-07 WF-09 WF-13 WF-14 WF-18 WF-19 WF-20 WF-21 --forge gitlab \
        --save-screenshots qa/automated/screenshots --snapshots qa/automated/snapshots
```

On a read-only GitLab (gitlab.com in CI) a hybrid workflow runs its command line steps up to the first use of the app
and stops there: a `read_api` token cannot sign in.

## Screenshots and pixel checks

Every screenshot of a GUI workflow states what must be seen in it: the colour at a point, or how much of a colour a box
holds. The test waits for those spots and fails if they do not show. They are saved next to the pictures in `pixels.json`,
and `pixels.py` (standard library only) checks them again at any time:

```sh
python3 qa/automated/pixels.py check qa/automated/screenshots       # every committed picture
python3 qa/automated/pixels.py at picture.png 443,163 700,20        # the colours there, when writing a test
```

It exits 1 if any spot has another colour. The committed pictures, one folder per forge, come from a run with
`--save-screenshots`, which copies the pictures of each workflow that passed:

```sh
python3 qa/automated/run.py run --type gui --save-screenshots qa/automated/screenshots
```

## Browser checks

On the local GitLab, WF-10 and WF-11 also open the request's web page (`harness/web.js`): it needs `certutil`
(`libnss3-tools`) to make the stack's certificate authority trusted in the test's own browser profile.
`qa/manual/smoke.js` goes through the manual QA helper once, start to export; CI runs it on the GitHub job.

## What the GUI workflows do on a forge

WF-24 and WF-25 post, push, and open requests. They run those steps on the local GitLab, and on GitHub only with
`PERUSAL_QA_GITHUB_WRITES=1` (with write access to the corpus); otherwise they are reported as NOT CHECKED.
`PERUSAL_QA_COMMENT_FOOTER` is added to every text they post. The GUI tests take a new disposable request each time (`ctx.disposable(fresh=True)`, see below), so that nothing an
earlier run left is in their pictures. They only ever write to the corpus repository named above.

Anything a run could not check is printed as `NOT CHECKED: ...` with the result. On GitHub that can be resolving a thread
(GitHub offers it only over GraphQL) and the list of your repositories, when the token or a proxy refuses them.

The tests stand in their own `claude`, `gh`, `glab` and `xdg-open` programs, so no agent is run, no login of yours is
read and no browser opens. Hosts such as `ghe.qa.invalid` are made up and never answer.

`--snapshots DIR` (or `PERUSAL_QA_SNAPSHOTS`) also writes what each terminal and hybrid workflow printed to `DIR/<forge>/`; the
committed set is `qa/automated/snapshots/`. Sandbox paths are named (`$SANDBOX`, `$PERUSAL`) and very long output is cut.
A `NOT RUN:` file says what a step could not run and why.

```sh
python3 qa/automated/run.py run --type terminal --snapshots qa/automated/snapshots
```

Exit: 0 all that ran passed, 1 a test failed, 2 wrong usage, 3 a workflow named on the command line was skipped (or, with
`--fail-on-skip`, any was).

## In CI

`.github/workflows/qa.yml` runs every automated workflow when the `run-qa` label is added to a pull request: against GitHub and gitlab.com (both read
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

CI's GitHub job does post (`PERUSAL_QA_GITHUB_WRITES=1`), with the secret `PERUSAL_QA_GITHUB_WRITE_TOKEN`: a
fine-grained token for the corpus repository alone with "Contents" and "Pull requests" both "Read and write". It posts on
throwaway requests that it closes again.

`PERUSAL_QA_GITHUB_VIEWED_TOKEN` is for GitHub's "Viewed" box (WF-09 step 5): the file is marked, the box is read back
over GraphQL, and it is unmarked again. The box is private to the token's owner, so this also runs read-only. It is a
fine-grained token for the corpus repository alone with "Pull requests: read and write" and "Contents: read-only"; CI
takes it from the repository secret of the same name and fails without it.

**gitlab.com**: the same corpus as merge requests, read only: `GITLAB_URL=https://gitlab.com`,
`GITLAB_PROJECT=XenonIsAwesome/perusal-corpus`, `GITLAB_TOKEN` (scope `read_api`) and `PERUSAL_QA_GITLAB_READONLY=1`, with
`--forge gitlab`. Perusal asks for `api` to sign in or preflight a submit, so those commands are marked `NOT CHECKED`
(a workflow stops at a refused sign-in). With `PERUSAL_QA_GITLAB_COM_SUBMIT_TOKEN` (scope `api`) a sign-in or a submit
preview refused that way is run again with it, and WF-17 signs in with it; nothing is posted. CI requires it. The GUI
workflows are not run there:
they stop at once and say so. gitlab.com rate limits a run: on a read-only forge the harness waits as long as it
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

Give each screenshot its spots (`ctx.screenshot(app, step, label, [at(x, y, "#rrggbb", "why"), has(box, colour),
lacks(box, colour)])`); colours and the places of common things are in `harness/layout.py`. Also assert state through the
CLI, which uses the same database. To write a test, run it, look at the pictures, then measure with `pixels.py at`. Two
things to know about the app: the filter box keeps the keyboard after Enter (click elsewhere before a shortcut), and the
window is 1480x900, so click coordinates are stable. The committed pictures must be taken again when the screen changes.

Harness tests (no app and no forge needed):

```sh
python3 -m unittest discover -s qa/automated/tests
```
