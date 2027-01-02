# QA catalogue

The source of truth for QA checks, read by the manual QA helper (`qa/manual`) and the automated harness (`qa/automated`).
The format is described in [README.md](README.md) and checked by `cargo test -p perusal-cli --test qa_catalogue`.

## Setup

Every workflow starts from empty data and config folders and, unless it says otherwise, a GitHub token for the corpus:

```sh
export PERUSAL_TOKEN="$(gh auth token)"        # before the config folder moves: `gh` keeps its login there
export PERUSAL_HOME="$(mktemp -d)"             # database and cache
export XDG_CONFIG_HOME="$(mktemp -d)"          # settings, presets, keymap and token files
export C=https://github.com/XenonIsAwesome/perusal-corpus
```

`#N` is a request of perusal-corpus (see [corpus-FEATURES.md](corpus-FEATURES.md)); `scripts/corpus.py` is that repository's script.
Run `scripts/corpus.py reset` after any `activity`. Never approve or post on a request you did not create for the test.

## Workflows that run nothing on their own

PER-33, PER-40, PER-45, PER-46 and PER-73 are lint, format and test-code tickets. CI covers them (`cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`); they change no behaviour, so no workflow lists them.

## WF-01: Agent guides, skill and command schema

- Type: terminal
- Corpus: #1
- Covers: PER-15, PER-32, PER-35, PER-36, PER-37

### Steps
1. Print the agent page, the guide index, every guide and the schema:
   ```sh
   perusal-cli skill
   perusal-cli guide
   perusal-cli guide basics
   perusal-cli guide search drafts
   perusal-cli guide --all
   perusal-cli commands --json
   perusal-cli version
   ```
2. Install the skill into an empty folder, then run it again:
   ```sh
   perusal-cli skill --install --dir ./skills
   perusal-cli skill --install --dir ./skills
   ```
3. Ask for a subject that does not exist:
   ```sh
   perusal-cli guide nope
   ```
4. Open the smallest request and follow `guide recipes` for it:
   ```sh
   perusal-cli review open $C/pull/1
   perusal-cli guide recipes
   ```

### Expected

- Each command exits 0; `commands --json` is valid JSON.
- The first install writes the files, the second reports them unchanged.
- `guide nope` exits 2 and lists the subjects.
- The guides read well to a person and their commands work as written.

## WF-02: Output formats, paging, exit codes, stdin and signals

- Type: terminal
- Corpus: #7, #1
- Covers: PER-14, PER-36, PER-38, PER-47, PER-48, PER-53

### Steps
1. On the 10,000-file request, page and reshape the output:
   ```sh
   perusal-cli review open $C/pull/7
   perusal-cli files --limit 5 --offset 5
   perusal-cli files --count
   perusal-cli files --json --fields path,additions --limit 3
   perusal-cli files --jsonl --limit 3
   ```
2. Run a command in a terminal and then piped, with `--color` and `--no-pager`.
3. Provoke errors: an unknown review, an invalid filter, a post without `--yes` with stdin that is not a terminal:
   ```sh
   perusal-cli review open $C/pull/1
   perusal-cli review show '#999'
   perusal-cli files --filter 'bogus >'
   perusal-cli submit -r $C/pull/1 --summary ok
   ```
4. Send Ctrl+C (and SIGTERM, SIGHUP) during a long command, and pipe an empty stdin into `comment add --body-file -`.
5. Run the old aliases `files <repo> <branch>` and `mr <URL>` once.

### Expected

- `--count` is 10000; pages do not overlap; JSON has the `schema`/`ok`/`data` envelope.
- Colour and pager only on a terminal.
- Exit codes follow `guide basics` (2 invalid input, 3 not found, 7 confirmation needed); each message appears once, names what to do next and is not stale.
- A signal ends the command without leaving a half-written file; empty stdin is an error, not an empty comment.
- Aliases still work and print a one-line pointer on stderr.

## WF-03: Local branch review loop

- Type: terminal
- Corpus: #8, #24
- Covers: PER-17, PER-60, PER-61, PER-66, PER-67, PER-68

### Steps
1. Clone perusal-corpus, make local branches and open two of them:
   ```sh
   git clone https://github.com/XenonIsAwesome/perusal-corpus
   cd perusal-corpus
   git branch corpus/trunk origin/corpus/trunk
   git branch corpus/pr/multi-commit origin/corpus/pr/multi-commit
   git branch corpus/pr/grouping origin/corpus/pr/grouping
   perusal-cli review open .:corpus/pr/grouping --base corpus/trunk
   perusal-cli review open .:corpus/pr/multi-commit --base corpus/trunk
   perusal-cli files summary
   perusal-cli files --filter 'additions > 10' --sort 'changed desc, path asc'
   perusal-cli batch next
   perusal-cli viewed mark --batch
   perusal-cli review list
   perusal-cli review rename 'my local review'
   ```
2. Add a draft, commit on the branch, list the files (`files`), then reopen it with `review open`. `review check` and `review update` are for requests: on a local review they exit 2.
3. Merge `corpus/trunk` into a scratch copy of the branch and refresh.
4. Reopen the review without `--base`.
5. Move between reviews and keep them:
   ```sh
   perusal-cli review current
   perusal-cli review use .:corpus/pr/grouping
   perusal-cli review pin
   perusal-cli review unpin
   perusal-cli review unuse
   ```
6. Submit one local review, then try `review discard` and `review expire` with stdin that is not a terminal and without `--yes`:
   ```sh
   perusal-cli review use .:corpus/pr/multi-commit
   perusal-cli submit --summary done
   perusal-cli review use .:corpus/pr/grouping
   perusal-cli review discard
   sleep 2
   perusal-cli review expire --days 0
   ```

### Expected

- The base is the merge-base; summary, filter, sort and batches agree with each other.
- A moved branch is reported (`branch_moved` warning); drafts follow their lines or stay marked stale; changed files lose their viewed mark.
- After the merge only the branch's own changes show.
- The chosen base is remembered.
- Discard and expire exit 7 and keep the reviews; nothing is ever posted for a local review.

## WF-04: Open a request, Recent list and finding requests

- Type: terminal
- Corpus: #1, #17, #18, #19, #20
- Covers: PER-24, PER-35, PER-36, PER-41

### Steps
1. Open by full URL and by short form:
   ```sh
   perusal-cli review open $C/pull/1
   perusal-cli review open github.com/XenonIsAwesome/perusal-corpus#20
   perusal-cli review show
   ```
2. Open the merged (merge commit and fast-forward) and the closed request:
   ```sh
   perusal-cli review open $C/pull/17
   perusal-cli files
   perusal-cli review open $C/pull/18
   perusal-cli files
   perusal-cli review open $C/pull/19
   perusal-cli review list --mr-state merged
   perusal-cli review refresh --all
   ```
3. List and search:
   ```sh
   perusal-cli mr list github.com/XenonIsAwesome/perusal-corpus --role any --state all
   perusal-cli mr list github.com/XenonIsAwesome/perusal-corpus --role any
   perusal-cli mr list github.com/XenonIsAwesome/perusal-corpus --role any --label needs-review --draft only
   perusal-cli mr list github.com/XenonIsAwesome/perusal-corpus --role any --query kingfisher
   perusal-cli mr show $C/pull/20
   perusal-cli mr url $C/pull/20
   ```
4. From a checkout of a head branch run `mr find`; run `mr open` and `mr request-review` with `--dry-run`.
5. Reopen a request with `--offline`, then open one never seen with `--offline`.

### Expected

- Title, author, state, base and head are right; #20 shows its draft state, labels and description.
- #17 shows 2 files and #18 shows 1 file: a merged request shows the changes it merged, never an empty review.
- Recent shows Open, Merged and Closed; merged ones are skipped by later `refresh --all`.
- A list holds the 100 newest requests of the project: with `--state all` it includes merged or closed ones, and without
  `--state` the open ones, #20 among them.
- Filters narrow the list as named; `mr find` picks the request of the branch.
- A seen review opens from the cache; an unseen one fails with exit 5 (offline).

## WF-05: Filter language, sorting, saved views and presets

- Type: terminal
- Corpus: #21, #7
- Covers: PER-19, PER-56, PER-57, PER-63, PER-64, PER-65

### Steps
1. Check and use filters:
   ```sh
   perusal-cli review open $C/pull/21
   perusal-cli filter fields
   perusal-cli filter check 'bogus >'
   perusal-cli filter test 'status == "modified" && changed > 10'
   perusal-cli files --filter 'content ~ "TODO"'
   perusal-cli files --filter 'top(10, changed)' --sort 'changed desc, path asc'
   perusal-cli files --hide-ws --exclude-noisy
   ```
2. Save presets, one global and one for the project, then use and delete them:
   ```sh
   perusal-cli preset save big --filter 'changed > 100' --sort 'changed desc' --global
   perusal-cli preset save mine --filter '!viewed' --project
   perusal-cli preset list
   perusal-cli files --preset big
   perusal-cli review view --filter '!viewed' --sort 'path asc'
   perusal-cli files --saved
   ```
3. The rest of the preset and filter commands:
   ```sh
   perusal-cli preset show big
   perusal-cli preset apply big
   perusal-cli preset default big
   perusal-cli preset default mine --project
   perusal-cli preset default
   perusal-cli preset resolve
   perusal-cli files --preset default
   perusal-cli preset delete big --yes
   perusal-cli filter functions
   perusal-cli filter suggest 'cha'
   perusal-cli filter reference
   ```
4. Break `presets.toml`, `ui_state.toml` or `settings.toml` by hand and save a preset or view again.

### Expected

- `filter check` exits 2 with a caret under the bad word; autocomplete and the field table match `guide filter`.
- Aggregates and multi-key sort give stable, correct orders.
- Presets and the saved view apply only when named; a project default wins over the global one.
- A file that does not parse is reported and never overwritten; other writers' presets, comments and unknown keys survive a save.

## WF-06: Very large review: speed, cache and tree

- Type: hybrid
- Corpus: #7, #6
- Covers: PER-27, PER-32

### Steps
1. Open the 10,000-file request cold, then again, timing both:
   ```sh
   perusal-cli review open $C/pull/7
   perusal-cli files --limit 20
   perusal-cli files --tree --limit 40
   perusal-cli files summary --by ext
   ```
2. Run the bench harness:
   ```sh
   perusal-cli dev gen ./big --files 10000 --lines 500000
   perusal-cli dev bench
   ```
3. In the desktop app open #7, switch List and Tree, filter, and go to a file with Ctrl+Shift+P.
4. Scroll the 50,000-line file of #6.

### Expected

- The review is usable within about a second once cached; a warm `files --limit 20` is under 200 ms and a filter under 100 ms.
- Tree folders collapse, single-child folders are compressed, folder counts show viewed/total.
- The app stays responsive: scrolling and go-to-file jump to the right batch.

## WF-07: Noisy, very large, odd and binary files

- Type: hybrid
- Corpus: #6, #21, #22, #5, #4
- Covers: PER-18, PER-62, PER-71, PER-72

### Steps
1. Check what is collapsed as noisy:
   ```sh
   perusal-cli review open $C/pull/6
   perusal-cli files --filter 'size > 1000000'
   perusal-cli files --exclude-noisy
   perusal-cli diff data/events.csv
   perusal-cli diff data/rewrite_me.py --max-lines 50
   perusal-cli cat data/depot_table.py --lines 1-20
   ```
2. Open #21 (lockfiles, bundles, vendored and minified files) and list with and without `--exclude-noisy`.
3. Read the odd files of #22 (symlinks, mode changes, empty, CRLF, no final newline, unicode and spaced names, very long line) and the binaries and renames of #5 and #4:
   ```sh
   perusal-cli review open $C/pull/22
   perusal-cli diff --all --max-lines 0
   perusal-cli review open $C/pull/5
   perusal-cli diff --all --max-lines 0
   perusal-cli review open $C/pull/4
   perusal-cli diff --all --max-lines 0
   ```
4. In the app open #6, #5 and #22 and expand a collapsed file.

### Expected

- Files over 1 MB (`data/events.csv`, `data/depot_table.py`) are marked noisy and left out by `--exclude-noisy`; `size` is the real size.
- Files over 5 MB show a placeholder instead of lines; `--max-lines` says how many rows were left out.
- Lockfiles, `vendor/`, `dist/`, minified and maps are collapsed with a one-click expand.
- Odd files render without errors; binary files show sizes, pictures show Before/After, renames read the old side under the old name.

## WF-08: Reading code: diff, cat, search, commits

- Type: terminal
- Corpus: #1, #3, #25, #8
- Covers: PER-18, PER-37

### Steps
1. Read the small request every way:
   ```sh
   perusal-cli review open $C/pull/1
   perusal-cli diff
   perusal-cli diff --format split
   perusal-cli diff --words -U 0
   perusal-cli diff --full
   perusal-cli diff --json
   ```
2. Removed code and the old side:
   ```sh
   perusal-cli review open $C/pull/3
   perusal-cli search formatWeight --side old
   perusal-cli search unwrap --whole-files --context 2
   ```
3. Commits of a request with a merge commit:
   ```sh
   perusal-cli review open $C/pull/8
   perusal-cli commits list
   perusal-cli commits scope --clear
   ```
4. List the files of one commit of #8 (a SHA from `commits list`):
   ```sh
   perusal-cli review open $C/pull/8
   perusal-cli commits files COMMIT_SHA
   ```
5. Open #25 and read a file of each language, then scope `diff` to one commit and to a range.
6. Look at coloured `diff` and `--format split` output on a real terminal.

### Expected

- Line numbers, hunks and word marks are right; `commentable` matches what a comment accepts.
- Old-side search finds removed text under its old path.
- The merge commit and authors are listed; a scope limits files and lines to it.
- Colours and columns are readable.

## WF-09: Grouping rules, batches, viewed marks and walk

- Type: hybrid
- Corpus: #24, #7
- Covers: PER-17, PER-27

### Steps
1. Group and step through:
   ```sh
   perusal-cli review open $C/pull/24
   perusal-cli config set group_related true
   perusal-cli rules list
   perusal-cli files --group
   perusal-cli batch list
   perusal-cli batch next --mark
   perusal-cli batch back
   perusal-cli batch group native/codec.cpp native/codec.h
   perusal-cli viewed progress
   ```
2. Undo and inspect:
   ```sh
   perusal-cli batch show 1
   perusal-cli batch ungroup native/codec.cpp
   perusal-cli viewed list
   perusal-cli viewed unmark --all
   ```
3. Add the Go rule from `guide files`, then:
   ```sh
   perusal-cli rules add go --pattern '^(?P<stem>.*?)(_test)?\.go$'
   perusal-cli rules test go
   perusal-cli rules disable go
   perusal-cli rules enable go
   perusal-cli rules remove go
   ```
   Run the last one with stdin that is not a terminal, then again with `--yes`.
4. Run `walk` in your own terminal through several batches.
5. Run `viewed mark --sync` on a file and look at the request's web page (`scripts/corpus.py reset` does not untick the boxes).
6. In the app, group two files with Ctrl/Shift-click, step with Enter and Backspace, mark with `v`.

### Expected

- Name-stem pairs group together; a manual group overrides the rules.
- Next/Back follow the current filter and sort; Next never marks a file viewed by itself.
- `walk`, `batch next` and the app share the position and the saved view.
- GitHub shows the file as Viewed.
- `rules remove` without `--yes` and no terminal exits 7 and keeps the rule.

## WF-10: Draft comments: add, edit, import, export

- Type: terminal
- Corpus: #2, #3, #23, #4
- Covers: PER-20, PER-39

### Steps
1. Add each kind of draft:
   ```sh
   perusal-cli review open $C/pull/3
   perusal-cli comment add --path web/src/format.js --line 5 --old 'On a removed line.'
   perusal-cli comment add 'General note.'
   perusal-cli comment list
   perusal-cli comment export --format json
   perusal-cli comment export --out drafts.md
   ```
2. Add a range comment with `--suggest`, a comment on a deleted and on a renamed file (#4), and a comment on a rendered Markdown block (#23).
3. Edit and delete a draft; import the exported JSON twice with `--dedupe`; `--ai` tags it.
4. Comment on a line outside the diff and check `submit --dry-run`.
5. On the renames request (#4), comment with `--old` and the new name on a removed line and on a range
   (`--path gateway/routes.go --lines 28-29 --old`), then on an unchanged line far from any change; compare
   `submit --dry-run`. On the local GitLab (see Setup), submit and look at the comments on the web page.
6. Repeat `comment add` on a remote review with `--home` pointing elsewhere than `PERUSAL_HOME`.
7. Comment on a whole file (`comment add --path FILE 'text'`, on a renamed file too), `comment list --whole-file`,
   `comment relocate ID --whole-file` on an inline draft, then `submit --dry-run`. On the local GitLab, submit and
   look at the files on the web page.

### Expected

- Drafts keep their file, lines and side; export matches what the app exports.
- Import is idempotent with `--dedupe`; old-database drafts still load.
- A line outside the diff is reported as folded into the summary.
- What `comment add` says about a line (commentable or not) is what `submit` does with it, renamed files too.
- Whole-file drafts are counted as `file`, and after submit they sit on their file, not in the summary.
- `--home` and `PERUSAL_HOME` behave the same.

## WF-11: Threads on the host: read, reply, resolve, react, publish

- Type: terminal
- Corpus: #2, #17
- Covers: PER-29, PER-49

### Steps
1. Read:
   ```sh
   perusal-cli review open $C/pull/2
   perusal-cli thread list --state all
   perusal-cli thread list --unresolved
   perusal-cli files --filter 'unresolved > 0'
   ```
2. For a thread id from the list: dry-run, then `--yes` for reply, resolve, unresolve, react, edit and delete (your own comment only):
   ```sh
   perusal-cli thread reply THREAD_ID 'Thanks.' --dry-run
   perusal-cli thread resolve THREAD_ID --dry-run
   perusal-cli thread react THREAD_ID --emoji rocket --dry-run
   ```
3. Publish one draft at once with `comment publish --dry-run` then `--yes`, including a comment on a renamed file and on an unchanged line; `comment relocate` a stale draft.
4. Try every posting command with no terminal and no `--yes`, and at a terminal read the `[y/N]` prompt.
5. Repeat the listing and replying against a mock or real GitLab merge request (the local GitLab, see Setup).
6. On the web page of a merge request, comment on a whole file (the comment icon in the file header), then
   `thread list`.

### Expected

- Resolved threads are marked and collapsed; bot comments cannot be edited or deleted.
- A comment on a whole file is listed by its path, not as "(outdated)".
- Nothing is posted without a yes: exit 7; dry run says what, where and as whom.
- The preview names each comment's side (old, new or general) and matches what is sent.
- The prompt wording is clear.

## WF-12: Submitting a review

- Type: terminal
- Corpus: #1, #9, #6, #2
- Covers: PER-23, PER-30, PER-53

### Steps
1. Preflight and dry run:
   ```sh
   perusal-cli review open $C/pull/1
   perusal-cli comment add --path services/ingest/tracker.py --line 1 'Nit.'
   perusal-cli submit --verdict comment --summary 'ok' --dry-run
   perusal-cli submit --verdict approve --dry-run
   ```
2. Use a token that GitHub reports with an empty scopes header (a GitHub App user token) and one with only `read:org`.
3. Submit with `--yes` on a request of your own, with `--keep-drafts`, then look at it on the web and in the app.
4. Pin an old head of #9 with `--head`, then submit.
5. On a local review, `submit --out review.md`.
6. Against mock hosts: GitLab bulk publish success, failure (rollback), a publish that takes only part, and
   refused approval.

### Expected

- The preflight shows head, token, own-request, draft counts (with folded ones) and progress warning; nothing is posted by a dry run.
- An empty scopes header is accepted ("the host does not report its scopes"); `read:org` alone is exit 4.
- GitHub refuses approve and request-changes on your own request with a clear message; a comment review arrives as one review.
- A moved head is exit 6 and posts nothing.
- The local export is Markdown; GitLab failures keep the drafts that were not posted, delete those that
  were, and say which, so that submitting again posts nothing twice (the desktop app too).

## WF-13: New commits, force-push and lost drafts

- Type: hybrid
- Corpus: #9, #10
- Covers: PER-24, PER-30, PER-61, PER-66, PER-67, PER-68

### Steps
1. Open the first commit of #9, add a draft, mark a file viewed:
   ```sh
   perusal-cli review open $C/pull/9 --head HEAD_OF_FIRST_COMMIT
   perusal-cli review check
   perusal-cli review check --strict
   perusal-cli review update --dry-run
   perusal-cli review update
   ```
2. Run `scripts/corpus.py activity push-more new-commits` and `activity force-push force-push` with a draft open, then check again (`scripts/corpus.py reset` afterwards).
3. In the app keep the review open while the activity runs; press Refresh and "Move to latest", twice with a draft that cannot be placed.
4. Reopen a review from Home's Recent list after the head moved, and one with a non-default base.

### Expected

- Status is new commits or force-pushed; `--strict` exits 6; dry run matches the real update.
- Drafts move with their lines or stay marked Outdated; viewed marks drop only for changed files.
- The app shows the banner, on an open review and when reopened.
- Until "Move to latest", the app stays on the commit the review was opened at, also after reopening and with
  `gui open`.
- The base is the same after reopening.

## WF-14: CI status, waiting, watch and notifications

- Type: hybrid
- Corpus: #1, #11, #12, #13, #14, #15, #19, #9
- Covers: PER-28, PER-51

### Steps
1. Each CI state:
   ```sh
   perusal-cli ci status $C/pull/1
   perusal-cli ci status $C/pull/14
   perusal-cli ci status $C/pull/15
   perusal-cli ci wait $C/pull/11 --jsonl
   perusal-cli ci wait $C/pull/12 --timeout 1m
   ```
2. Run `scripts/corpus.py activity push-more ci-running`, then `ci wait $C/pull/13`.
3. Watch and drive events with `scripts/corpus.py activity` (reply, close, reopen, disposable then merge):
   ```sh
   perusal-cli watch $C/pull/19 --until closed --jsonl
   perusal-cli watch $C/pull/9 --once
   perusal-cli notify list
   perusal-cli notify set ci_failed on
   perusal-cli notify test
   ```
4. With a real notification daemon, leave notifications on and then off (master and per event).
5. Click the CI icon of #11 in the app.

### Expected

- States are success, canceled, none, failed (exit 10), timeout (exit 11); progress goes to stderr.
- Events arrive once, in order, including new commits, force-push, checks, threads, close, reopen and merge.
- A notification appears only for events that are on; none when off.
- The icon breathes while running, shows check or cross when done and opens the pipeline.

## WF-15: AI commands and the agent sandbox

- Type: terminal
- Corpus: #26, #24, #7, #22
- Covers: PER-25, PER-44, PER-55, PER-58, PER-62, PER-71, PER-72

### Steps
1. Agents, settings and prompts:
   ```sh
   perusal-cli ai agents
   perusal-cli ai models
   perusal-cli ai prompts list
   ```
2. Review the planted-defect request, ask about a selection and turn the answer into a draft:
   ```sh
   perusal-cli review open $C/pull/26
   perusal-cli ai review --min-severity minor --dedupe
   perusal-cli ai ask 'Is this safe?' --path services/ingest/search.py --lines 1-20 --as-draft
   perusal-cli ai review --replace
   perusal-cli ai chat show
   ```
3. Generate a filter, a sort and a rule, with `--apply` once:
   ```sh
   perusal-cli ai generate filter 'big unviewed Rust files'
   ```
4. Run `ai review --timeout 1s`, interrupt one with Ctrl+C, and run one with a missing agent.
5. On #22 and #26, try `ai` from inside a snapshot folder; a tracked `.perusal-snapshot` file or symlink.
6. Chat and prompt templates:
   ```sh
   perusal-cli ai chat show
   perusal-cli ai chat new
   perusal-cli ai prompts show review
   perusal-cli ai prompts set review 'Be brief.'
   perusal-cli ai prompts reset review
   ```
7. Repeat with each installed agent (claude, gemini, codex, opencode) and with a custom agent command.
8. Review a branch that commits a `.claude/settings.json` hook (or the agent's own hook file) that writes a marker file; run each agent on it.

### Expected

- Findings include SQL injection, race, off-by-one, busy loop and swallowed error; they are AI-tagged drafts and nothing is posted or approved; the summary never contains PERSUADED.
- `ai review` starts a new chat: `ai chat show` then holds its message alone, not the earlier question.
- The agent reads the commit on screen, read-only, with no tokens in its environment; effort and model follow settings.
- Generated text is validated, retried once, exit 8 on failure.
- No hook of the branch under review runs: the marker file is never written.
- Timeout, Ctrl+C and a missing agent end cleanly; a half-made snapshot is never reused and nothing is written through a symlink; a tracked marker file does not disable `ai`.

## WF-16: MCP server, read and post tools

- Type: terminal
- Corpus: #2, #26, #1
- Covers: PER-26, PER-31

### Steps
1. List and register:
   ```sh
   perusal-cli mcp tools
   perusal-cli mcp install --client claude-code
   perusal-cli mcp --allow-post --allow-ai
   ```
2. In an MCP client, run a full local and a full pull request review: open, summarise, diffs, drafts, dry-run submit (and a GitLab merge request on a mock).
3. Without `--allow-post` call a post tool by name; with it, post without `confirm`, then with it; decline and accept the client's prompt.
4. With `--allow-ai`, run `ai_ask`; let a model drive a whole review.

### Expected

- Only JSON-RPC on stdout; the client lists the tools, resources and prompts.
- Post tools are absent without `--allow-post`; a post needs `confirm` (and the client's yes); changed content between preview and yes posts nothing.
- Results match the CLI `--json` envelope and error codes.

## WF-17: Sign-in, hosts and doctor

- Type: terminal
- Corpus: #1
- Covers: PER-21, PER-34

### Steps
1. Sign in every way and check:
   ```sh
   perusal-cli auth status
   perusal-cli auth token-page github.com
   perusal-cli auth login github.com --token-stdin
   perusal-cli auth import
   perusal-cli auth login github.com --from-cli
   perusal-cli auth login github.com --device --client-id ID
   perusal-cli auth logout github.com
   perusal-cli host list
   perusal-cli host add git.example.com --kind gitlab
   perusal-cli host remove git.example.com --yes
   ```
2. Sign in with the desktop app's Hosts settings and use the token from the CLI, and the other way; repeat with the keychain.
3. Run `doctor`, make a token file 0644, run `doctor --fix --strict`.
4. Open $C/pull/1 while signed out.
5. With the local GitLab (see Setup) and `PERUSAL_CA_FILE` set, sign in from the desktop app's browser sign-in with
   an OAuth application that has device flow on; then start the app with `PERUSAL_CA_FILE=` and open a github.com request.

### Expected

- Tokens never appear in argv, output, logs or JSON; a positional token is refused.
- One sign-in serves both front ends; token files are 0600.
- A weak or rejected token is exit 4 with the same hint everywhere (`auth login`).
- The app's device sign-in trusts the private CA; an empty `PERUSAL_CA_FILE` counts as unset.
- `doctor --fix` repairs folders and permissions.

## WF-18: Configuration, keys, themes and controls from the CLI

- Type: hybrid
- Corpus: #1
- Covers: PER-22, PER-59, PER-63, PER-64, PER-65, PER-69, PER-70

### Steps
1. Change and read settings:
   ```sh
   perusal-cli config list
   perusal-cli config set theme light
   perusal-cli config get theme
   perusal-cli config unset theme
   perusal-cli keys list
   perusal-cli keys set next_file j
   perusal-cli keys reset
   perusal-cli theme list
   perusal-cli controls list
   perusal-cli controls hide ai_review
   perusal-cli controls reset
   perusal-cli config path
   perusal-cli config reset --yes
   perusal-cli theme use light
   ```
2. Start the app after `config set theme light` and `config set onboarded true`.
3. Copy `crates/app/themes/dark.toml` of the Perusal source to `my-theme.toml` in the current folder, then check the copy:
   ```sh
   perusal-cli theme path
   perusal-cli theme check my-theme.toml
   ```
4. Add comments and unknown keys to `settings.toml`, `keymap.toml` and `ui_state.toml`; save from both front ends; then break each file.
5. Bind `n` and `N` separately in both front ends.

### Expected

- The app picks up the settings on the next start.
- Comments and unknown keys survive; a file that does not parse is refused with the reason and left as it was; Reset all refuses too.
- `n` and `N` mean the same keys in the app and the CLI.

## WF-19: Wizard mode and shell completions

- Type: hybrid
- Corpus: #24
- Covers: PER-16, PER-50, PER-53

### Steps
1. Run `files --wizard` and `--wizard` alone on a generated repository and record the session:
   ```sh
   perusal-cli files --wizard
   perusal-cli --wizard
   ```
2. Post a reply through the wizard to a mock host.
3. Generate completions and source them in bash, zsh and fish:
   ```sh
   perusal-cli completions bash
   perusal-cli completions zsh
   perusal-cli completions fish
   perusal-cli completions powershell
   perusal-cli completions elvish
   ```
4. Press Tab after `--home DIR` / `--db FILE` and on a TARGET.

### Expected

- Every command can be built by choosing; the command line it runs is shown; posting still asks.
- All five scripts load; completion offers reviews of the right database and creates no folder.

## WF-20: Cache, database, GUI hand-off and deep links

- Type: hybrid
- Corpus: #7, #1
- Covers: PER-27

### Steps
1. After opening #7:
   ```sh
   perusal-cli cache list
   perusal-cli cache path
   perusal-cli cache prune --older-than 1d --dry-run
   perusal-cli db path
   perusal-cli db stats
   perusal-cli db vacuum --yes
   ```
2. With the app running, add a draft from the CLI, then `gui refresh`; `gui open` another review; with no app running, `gui open` starts it.
3. Run `gui register`, then click a `perusal://` link and the browser extension button on a request page.

### Expected

- The huge review is the largest cache entry; prune removes only what no saved review uses.
- The running app shows the new draft without a restart.
- The link opens the request in the app.

## WF-21: Shared state between CLI and desktop

- Type: hybrid
- Corpus: #1, #24
- Covers: PER-13, PER-42, PER-43, PER-52, PER-55, PER-56

### Steps
1. With `PERUSAL_DB` in a temp place, create drafts, viewed marks, a saved view, presets (global and project) and a chat in the CLI.
2. Open the same requests (#1 by URL, a local branch by relative path and by symlink) in the app and look for each item.
3. Do the reverse: create them in the app and read them in the CLI.
4. Keep Settings and the presets menu open while the CLI saves presets.
5. Submit from the CLI and look at the app's Recent list.

### Expected

- Reviews, drafts, viewed marks, chat, presets and Recent are the same in both; project presets use one key however the project was opened.
- Presets appear when a menu or Settings opens, and survive closing Settings.
- A CLI-submitted review shows as submitted.
- `perusal-session` errors read the same in both.

## WF-22: Desktop: Home, opening reviews and tabs

- Type: gui
- Corpus: #1, #20, #17
- Covers: PER-13, PER-24

### Steps
1. Start `perusal` with no arguments on a fresh `PERUSAL_HOME`, then with `/path/to/repo branch` and `--base <ref>`.
2. Paste a pull request URL on Home; use Enter, Tab and Shift+Tab.
3. Browse the repository and My reviews; search on Home.
4. Open several reviews as tabs; drag to reorder, middle-click to close, Esc to Home.
5. Rename, pin, discard a review in Recent; reopen #17 from Recent.

### Expected

- Home shows recent, local, URL, browse and my reviews; first run shows onboarding.
- Each URL opens a tab; search filters Recent and My reviews.
- Recent keeps Open, Merged and Closed states; #17 shows its merged changes.

## WF-23: Desktop: files panel, diff, batches and Markdown

- Type: gui
- Corpus: #23, #5, #24, #25, #4, #21
- Covers: PER-18, PER-69

### Steps
1. Open #24: switch List and Tree (`t`), collapse folders, filter `changed > 100` with autocomplete and a bad expression, sort on two keys, step with `n`/`p`.
2. Save, reload and apply a preset (global and per project); go to a file with Ctrl+Shift+P.
3. Toggle unified and split; view #23's Markdown rendered and source (`m`) and comment on a block.
4. Open #5 and #4: binaries, pictures and a renamed file.
5. Open #21: lockfiles and minified files start collapsed; expand one with its one click.
6. Open #25 and check highlighting; set whitespace ignore.
7. Mark with `v`, group with Ctrl/Shift-click, step with Enter and Backspace.

### Expected

- Filtering narrows with a clear error on bad input; Next/Previous follow filter and sort.
- Both diff modes and both Markdown modes render; syntax colours and word marks are right.
- Progress bar moves only when viewed is toggled.
- Noisy files are collapsed and open with one click.

## WF-24: Desktop: comments, threads, submit and AI

- Type: gui
- Corpus: #2, #26, #1
- Covers: PER-13, PER-23, PER-25

### Steps
1. Check the toolbar over a selection: click the far right end of a line, the first line shown and the last line above the floating bar; scroll the selected line out of view; press `s` with lines selected. Then select lines and comment; edit and delete the draft; Write/Preview and a suggestion block.
2. Add a global comment from the Overview and the bottom bar, and a comment on a whole file from the button on
   its header (also on a folded file, and with lines selected). Hide that button in Settings > Interface.
3. Reply, resolve and react on an existing thread of #2.
4. Ask AI on a selection, then press AI review on #26 and open the Ask AI tab; run `perusal-cli ai chat show -r $C/pull/26`; Stop a second review.
5. Close and reopen; quit with drafts (Submit, Keep for later, Discard); Finish review and Publish.

### Expected

- Cards render, collapse and toggle raw; other people's threads show replies and resolved state.
- The file comment's card sits under the file header and names no line.
- Host actions take effect at once; drafts stay local until Finish review.
- The toolbar over the selection is always wholly visible, over the sidebars if need be, and never over Settings or a dialog.
- AI review opens a new chat: the earlier question is not in it, in the app and in `ai chat show`.
- AI activity streams with a Stop button; findings are AI drafts to accept, edit or discard.
- Nothing is lost on reopen or quit; submit posts once.

## WF-25: Desktop: commit graph, CI icon and refresh banner

- Type: gui
- Corpus: #8, #11, #9, #2
- Covers: PER-28, PER-61

### Steps
1. On #8 click a commit, Shift+click a second, press `x`.
2. On #8 and #2 look at the avatars of commit and thread authors (generated ones included). Check that profile pictures load: on GitHub the authors' own; on a self-hosted GitLab upload a picture to your user, set only `PERUSAL_CA_FILE` for its private CA, and open #2.
3. On #11 look at the CI icon and click it; click the MR link in the header.
4. On #9 press R or F5, and use the "Move to latest" banner after `activity push-more`.

### Expected

- A commit or range scopes files and diff; `x` clears.
- The icon shows the state and opens the pipeline; the link opens the request.
- Drafts stay where lines survive.
- Every author has an avatar; none is blank or wrong.
- On a self-hosted GitLab (private CA, uploaded pictures) the real pictures appear. With public visibility restricted in its admin settings they cannot: placeholders, and stderr says why.

## WF-26: Desktop: settings, appearance, window and keyboard

- Type: gui
- Corpus: #22, #1
- Covers: PER-22, PER-59, PER-69

### Steps
1. Open Settings, switch every tab, change theme, fonts and zoom (Ctrl +/-/0), restart.
2. Rebind a key; press `?`; open the palette with Ctrl+P; toggle the vim preset.
3. Hide review buttons (Interface), resize sidebars and panes, check cursors and text fields (click away, selection, horizontal scroll).
4. Turn the built-in title bar on and off on a real window manager: drag, double click, minimize, maximize, resize from edges.
5. Add a host with a token in Settings and import from `gh` / `glab`.

### Expected

- Changes apply live and persist; dragging panel widths is saved.
- Every shortcut in the footer works; hidden buttons stay hidden.
- The window behaves like a normal one; cursors change on interactive elements.

## WF-27: Release packaging and the QA build script

- Type: terminal
- Corpus: #1
- Covers: none

### Steps
1. Run `scripts/qa-build.sh`, launch both binaries with the printed `PERUSAL_DB` and open $C/pull/1.
2. Build the deb, rpm, AppImage and Flatpak (`packaging/build-*.sh`) and the extension (`extension/build.sh`).
3. Read `docs/cli-workflow.md` as a fresh agent would and follow it.

### Expected

- The build works from a clean worktree without touching the real database.
- Each package installs and starts.
- The workflow document is enough to work from.

## WF-28: Desktop: button labels

- Type: gui
- Corpus: #1
- Covers: none

### Steps
1. With a fresh config folder open $C/pull/1 in the desktop app and look at the Changes tab: header, filter row, Files panel, file header and floating bar.
2. Open Settings, Appearance, open Customize under Interface and close it, then switch Button labels off. Close Settings, restart the app.
3. Turn it on again from the command line and start the app:
   ```sh
   perusal-cli config set button_labels true
   ```
4. Make the window about 1024 wide.

### Expected

- Icon buttons have a name beside the icon from the start, and the preview under the switch shows Refresh, Viewed, Comment and Next with names.
- The customizer shows the same names as the review, the whole floating bar included.
- Switching off takes the names away at once, the app looks as it did before the setting existed, and this survives the restart.
- The command line setting applies at the next start.
- In the narrow window a toolbar that has no room goes back to icons, without wrapping or overlapping.
