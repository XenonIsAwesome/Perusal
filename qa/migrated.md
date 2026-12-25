# Where the old QA items went

Every item of the earlier "QA checklist" sections (the pull requests into `feat/perusal-cli`), of the desktop regression checklist
(formerly `docs/qa/regression.md`) and of the unverified notes in `DECISIONS.md` and `docs/PROGRESS.md`, with the workflow of
[catalogue.md](catalogue.md) that covers it. `CI` marks an item that only says a build, test, lint or description step was done:
it is not a check of the product, and CI or the review of each pull request does it.


## PR #32

| Item | Covered by |
| --- | --- |
| Workflow doc reads correctly for a fresh agent: needs human | WF-27 |
| `qa-build.sh` full release build and launch: needs human | WF-27 |
| Regression checklist content: needs human (draft) | CI |

## PR #33

| Item | Covered by |
| --- | --- |
| Workspace builds and tests pass: checked (commands above). | CI |
| perusal-session compiles without GPUI: checked. | CI |
| Desktop app still starts, Home and a local review open: checked on Xvfb. Remote open, submit, avatars and notifications: needs human (no real hosts here). | WF-14, WF-22, WF-24, WF-25 |
| Error message text unchanged in the UI: checked by reading call sites; needs human for a visual pass. | WF-21 |

## PR #34

| Item | Covered by |
| --- | --- |
| Global options accepted on any command: checked by `registry` tests, `--help`. | WF-02 |
| CLI review shows in the app store and vice versa: checked by `shared_db` tests with a temp `PERUSAL_DB`; opening the real desktop app: needs human. | WF-21 |
| `files <repo> <branch>` via alias unchanged: checked (`legacy_files_output_is_unchanged...`). | WF-02 |
| Human output on a real terminal (colour, pager): needs human. | WF-02 |
| `--json` envelope: checked by snapshots. | WF-02 |
| Exit codes: checked via assert_cmd for 1, 2, 3, 4, 5; 6–11 only via the code-to-exit table (no command produces them yet). | WF-02 |

## PR #35

| Item | Covered by |
| --- | --- |
| `perusal-cli skill` prints the page: checked by hand and by `meta_cmds::skill_prints_the_page_and_json_lists_the_subjects`. | WF-01 |
| `skill --install --dir` writes and reports: `skill_install_writes_creates_updates_and_is_idempotent`. | WF-01 |
| `guide`, `guide basics`, `guide --all`, `guide search`: `guide_lists_prints_searches_and_rejects_unknown_subjects`. | WF-01 |
| `commands --json \| jq .`: checked by hand; shape and snapshot tests. | WF-01 |
| Docs tests (parse, subjects, posting mentioned in basics, snapshot): `tests/docs.rs`, `tests/meta_cmds.rs`. | WF-01 |
| Wording and tone of the skill and `guide basics`: needs human. | WF-01 |

## PR #36

| Item | Covered by |
| --- | --- |
| Open a local branch, summarise, list/filter/sort, walk batches, mark viewed with `--json`: checked by e2e tests and by the sub-agent. | WF-03 |
| Remote target returns a clear error: checked by test. | WF-03 |
| Discard, expire and `rules remove` exit 7 without a TTY or `--yes`: checked by test. | WF-03, WF-09 |
| State visible through the app's `Store`: checked by test. | WF-21 |
| `commands.json` refreshed: done. | CI |
| Desktop app shows CLI-made reviews and drafts in a running window: needs human. | WF-21 |

## PR #37

| Item | Covered by |
| --- | --- |
| Tests pass: ran above. | CI |
| Drafts made in the CLI appear in the app, and the other way: tested through `Store` (the app's reader); a visual check in the GUI needs human. | WF-21 |
| `commands.json` refreshed: done. | CI |
| Old-database drafts still readable: migration test. | WF-10 |

## PR #38

| Item | Covered by |
| --- | --- |
| Login via CLI signs the app in and vice versa: same `token_store`; test reads the token file the app reads. Needs human for the real GUI. | WF-17 |
| No token in argv, logs or JSON: tests assert it; a positional token is rejected without echo. | WF-17 |
| `--device` against a live OAuth app: needs human (mock only). | WF-17 |
| `--from-cli` / `import` with real gh/glab: needs human (fake `gh` script in tests). | WF-17 |
| Keychain path (`secret-tool`): needs human (file path tested; keychain covered by existing providers unit test). | WF-17 |
| `doctor --fix`: tested (folders, chmod 0600). | WF-17 |

## PR #39

| Item | Covered by |
| --- | --- |
| an agent can read a file's diff, jump to full content, search, scope to a commit: `reading_cmds.rs` | WF-08 |
| golden human output, JSON snapshots, fixture repo: tests above | CI |
| commentable agrees with crates/diff anchors: both tests above | WF-08 |
| guide examples parse: `tests/docs.rs` | WF-01 |
| commands.json refreshed | CI |
| needs human: look at colour output of `diff` and `--format split` on a real terminal | WF-08 |

## PR #40

| Item | Covered by |
| --- | --- |
| Tests pass: ran, see above. | CI |
| Export equals the app's for the same drafts: `the_export_is_what_the_app_writes...` compares stdout to `Store::export_markdown`, plus a golden file. | WF-12 |
| `commands.json` snapshot refreshed: yes (`UPDATE_GOLDEN=1`). | CI |
| Dry-run counts / state transitions / folded case / Keep for later default: covered by tests. | WF-12 |
| Desktop shows a CLI-submitted review as submitted: needs human. | WF-21 |

## PR #41

| Item | Covered by |
| --- | --- |
| Open a real GitHub/GitLab request, then files/viewed/check/update: needs human (real hosts unreachable here). | WF-04 |
| Open/check/update against mock hosts: covered by `remote_review.rs`. | WF-04 |
| Review made in CLI shows in the desktop Recent list: same keys and cache layout; needs human in the GUI. | WF-21 |
| Real `xdg-open` in `mr open`: checked with a fake opener; needs human. | WF-04 |

## PR #42

| Item | Covered by |
| --- | --- |
| Tests pass: `cargo test --workspace`, also re-run by a verification sub-agent (no important gaps). | CI |
| Snapshot refreshed: `crates/cli/tests/snapshots/commands.json`, checked by `commands_json_matches_the_snapshot`. | CI |
| No command in this ticket can post without the confirmation rule: `nothing_posts_without_yes_and_dry_run_says_as_whom` (exit 7, dry run, no write requests, on both hosts); `every_posting_command_is_covered_above_or_still_a_stub` fails when a new posting command is not listed. | WF-11 |
| Posting against a real GitHub and GitLab host: needs human. | WF-11 |
| Interactive TTY prompt wording: needs human. | WF-11 |

## PR #43

| Item | Covered by |
| --- | --- |
| GitHub single-call success (mock: `submit_remote.rs`) | WF-12 |
| GitLab bulk publish success (mock) | WF-12 |
| GitLab bulk publish failure rollback (mock) | WF-12 |
| `approval_refused` path (mock) | WF-12 |
| `head_moved` preflight (mock) | WF-12 |
| Own-PR refusal (mock) | WF-12 |
| Exit 7 without `--yes` (mock) | WF-12 |
| Folded comments (mock and session unit test) | WF-12 |
| Snapshot refreshed, guide examples parse (tests) | CI |
| Terminal `[y/N]` prompt: needs human (only the confirm unit tests cover it) | WF-12 |
| Real GitHub and GitLab hosts: needs human | WF-12 |

## PR #44

| Item | Covered by |
| --- | --- |
| Tests pass (commands above). | CI |
| `perusal-cli filter check 'bogus >'` points at the error: exit 2, caret under `bogus` (golden test). | WF-05 |
| Presets saved in the CLI show in the app's presets menu and vice versa: checked in the app for global presets and for project presets of a local repository. **Not met for project presets of pull/merge requests** (first bug below). | WF-21 |

## PR #45

| Item | Covered by |
| --- | --- |
| `perusal-cli mcp [--allow-post]` over stdio, only the protocol on stdout: the integration test parses every stdout line as JSON-RPC | WF-16 |
| Maintained SDK, justified: above and `DECISIONS.md` | CI |
| Curated read and draft tools, no ai or post group: `mcp_tools.json` snapshot | WF-16 |
| Schemas from the CLI's definitions, `--json` envelope, annotations, same error codes: snapshot and error-mapping tests | WF-16 |
| Resources and prompts: integration test | WF-16 |
| `mcp tools` (human and `--json`) and `mcp install` list the registered tools: integration test | WF-16 |
| `mcp` guide written, examples parse: `tests/docs.rs` | WF-01 |
| stdio integration test and schema snapshot test | WF-16 |
| An MCP client can register the server: `claude mcp list` health check | WF-16 |
| Full local review (open, summarise, diffs, drafts, dry-run submit): integration test | WF-16 |
| A full review driven by a model in Claude Code: needs human | WF-16 |
| Pull and merge request reviews through MCP: not exercised at runtime (needs human) | WF-16 |

## PR #46

| Item | Covered by |
| --- | --- |
| `ai agents`, `ai models`, model and effort from settings: fake-agent test and real run | WF-15 |
| `ai ask` with selection, `--as-draft`, stream events, shared chat: tests and real run | WF-15 |
| `ai review` makes AI drafts only; `--replace`, `--min-severity`, `--dedupe`, subset: tests; real run for the plain review | WF-15 |
| `ai generate` validates, retries once, exit 8, `--apply`: tests; real run without `--apply` to a saved view | WF-15 |
| `ai prompts list\|show\|set\|reset`: tests | WF-15 |
| Snapshot at the pinned head, no tokens in the agent's environment, timeout, Ctrl+C, refusal inside a snapshot: fake-agent tests | WF-15 |
| Exit 8 for a missing, failing or unusable agent: tests | WF-15 |
| `guide ai` written, examples parse: docs test | WF-01 |
| Manual run with a real agent: claude only | WF-15 |
| gemini, codex, opencode with real binaries: **needs human** (not installed here) | WF-15 |
| `commands.json` snapshot refreshed: the snapshot test passes after the merge | CI |
| Desktop Ask AI / AI review / Generate still behave with the launch changes: **needs human** | WF-24 |

## PR #47

| Item | Covered by |
| --- | --- |
| The new test passes: checked by `cargo test --workspace`. | CI |
| No path writes through a symlinked `.perusal-snapshot`: checked by the new test and a search of the write, create, copy and rename calls. | WF-15 |
| PR description lists what changed: this description. | CI |

## PR #48

| Item | Covered by |
| --- | --- |
| Tests pass (`cargo test --workspace`). | CI |
| Tool schema snapshot refreshed (`mcp_tools_optional.json` added for post and ai tools; `commands.json` gains the new flags; the default `mcp_tools.json` is unchanged). | CI |
| Cannot post through MCP without both the flag and confirmation (`tests/mcp_post.rs`, on the GitHub mock). | WF-16 |
| End to end: review_open remote, comment_add, submit_dry_run, submit without confirm (refused), with confirm (posted), flag off (absent), elicitation accepted and declined (`tests/mcp_post.rs`). | WF-16 |
| Posting from a real MCP client with elicitation against a real host: needs human. | WF-16 |
| Posting tools against GitLab: needs human (only GitHub mocks are exercised over MCP). | WF-16 |

## PR #49

| Item | Covered by |
| --- | --- |
| `ci status`: states, per-job list, link, GitHub and GitLab normalised: mock tests. | WF-14 |
| `ci wait`: exit 0 / 10 / 11, progress on stderr, `--jsonl`: mock tests. | WF-14 |
| `watch`: events, ordering, `--until`, `--once`, `PERUSAL_POLL_SECS` default, shared change detection: mock and unit tests, code read. | WF-14 |
| `ci` guide, examples parse: docs-parse test. | WF-01 |
| Mock tests for pending to success/failed, timeout, event order, rate limit (exit 5 with `retry_after`). | WF-14 |
| Tests pass; `ci wait` works as a script gate; snapshot refreshed. | WF-14 |
| Run `ci status`, `ci wait` and `watch` against a real GitHub PR and a real GitLab MR: needs human. | WF-14 |

## PR #50

| Item | Covered by |
| --- | --- |
| `perusal-cli files --wizard` works interactively on a generated repo: run by hand (session above). | WF-19 |
| `perusal-cli --wizard` works interactively on a generated repo: run by hand (session above). | WF-19 |
| Tests pass: commands above. | CI |
| Recorded sample session in the description: above. | WF-19 |
| Posting through the wizard to a real GitHub or GitLab host: needs human (mock host only). | WF-19 |

## PR #51

| Item | Covered by |
| --- | --- |
| Tests pass: `cargo test --workspace`. | CI |
| A setting changed in the CLI is visible in the app after restart: on Xvfb with a temporary `HOME`, `onboarded` and `theme light` set by the CLI took effect when `perusal` started. `left_width` was not checked visually (needs human if wanted). | WF-18 |
| `commands.json` snapshot refreshed: updated in this branch, and the snapshot test passes. | CI |

## PR #52

| Item | Covered by |
| --- | --- |
| Tests pass: `cargo test --workspace`. | CI |
| With the desktop app open, a draft added through the CLI shows after `gui refresh` without restarting: checked on Xvfb. | WF-20 |
| Snapshot refreshed: `tests/snapshots/commands.json`. | CI |
| `gui refresh` message round trip against a test socket: `crates/cli/tests/system_cmds.rs`. | WF-20 |
| `cache prune` dry run on temp dirs: same file. | WF-20 |
| Completions generate for all five shells: same file. | WF-19 |
| `walk` driven by a scripted prompt backend: same file. | WF-09 |
| `walk` used by a person in their own terminal: needs human. | WF-09 |
| `gui register` followed by clicking a `perusal://` link on a real desktop: needs human. | WF-20 |
| Completion scripts sourced in an interactive shell: needs human. | WF-19 |

## PR #53

| Item | Covered by |
| --- | --- |
| The new test passes: `cargo test --workspace`. | CI |
| `session_err` and the auth helpers print the same hint: the new test compares the two. | WF-17 |
| No other command prints the old hint: searched `crates/*/src`, guides and the skill for `auth login`. | WF-17 |
| The hint never suggests a token as an argument: read each changed string. | WF-17 |
| The description lists what changed: above. | CI |

## PR #54

| Item | Covered by |
| --- | --- |
| A test runs `comment add` on a remote review (mock host) with `--home` and the changed line is commentable: the new test. | WF-10 |
| `--home` and `PERUSAL_HOME` behave the same for `comment add`: the same test runs both, on a changed and an unchanged line. | WF-10 |
| PR lists what changed: above. | CI |
| Against a real host: needs human. | WF-10 |

## PR #55

| Item | Covered by |
| --- | --- |
| App and CLI share a project preset for the same PR/MR: headless test, with the model's remote fields set directly (no `open_remote` against a mock host). | WF-21 |
| Same for a local repository without origin opened by relative path or symlink: headless test. | WF-21 |
| Old entries still load: core and session tests. | WF-05 |
| In the running app, project presets appear for a PR and survive closing Settings: needs human (compiled, not run in the GUI). | WF-21 |

## PR #56

| Item | Covered by |
| --- | --- |
| Presets saved by the CLI show when the menu opens: unit test and running app. | WF-21 |
| Presets saved by the CLI show when Settings opens: running app. | WF-21 |
| Desktop AI review after new commits on a local branch uses the new code: unit test and running app (fake agent). | WF-15 |
| PER-44 symlink protection kept: existing tests, plus the new test uses a tracked `.perusal-snapshot` symlink. | WF-15 |
| AI review with a real agent CLI: needs human. | WF-15 |

## PR #57

| Item | Covered by |
| --- | --- |
| Finished, failed and changed CI runs notify when on: automated, against a mock host and a fake `notify-send`. | WF-14 |
| Silent when off (master and per event): automated, same way. | WF-14 |
| B8 config and notify code reused: code review. | CI |
| A real notification daemon shows the message: needs human. | WF-14 |

## PR #58

| Item | Covered by |
| --- | --- |
| PER-56 reproduced by a failing test: command above. | CI |
| App save keeps presets other writers saved: tests and GUI. | WF-21 |
| App star and delete keep them: session tests; the buttons were not clicked in the GUI (needs human). | WF-21 |
| A file that does not parse is never overwritten: session and CLI tests. | WF-05 |
| The error is shown in the CLI (CLI test) and the app (GUI). | WF-05 |
| Tests for both. | CI |

## PR #59

| Item | Covered by |
| --- | --- |
| PER-55: AI review uses the commit the displayed diff was built from, with a test (`tests/pinned_head.rs`; running app as above). The test covers `Model`, not the call in `view.rs`, which only the manual run checked. | WF-15 |
| PER-58: reproduced with a test first (tracked `.perusal-snapshot`, export stopped by a missing git object). | WF-15 |
| PER-58: a partial copy is never reused (unit tests). | WF-15 |
| PER-44 symlink protections kept (existing tests pass). | WF-15 |
| PER-52 commit-named snapshots kept (existing test passes). | WF-15 |
| Real agent CLI in the desktop app: needs human. | WF-15 |

## PR #60

| Item | Covered by |
| --- | --- |
| Reproduced by a test first: commit `8f59150`. | CI |
| Broken file left as is, saves refuse: session and CLI tests, GUI run. | WF-18 |
| Reason shown in CLI and app: CLI tests, screenshots. | WF-18 |
| Read-modify-write under a lock: session and merge tests, GUI run. Two processes saving at the same instant was not tested. | WF-18 |
| PER-57 helpers reused: by review. | CI |
| Real desktop session (dragging panel widths, onboarding with a good file): needs human. | WF-18 |

## PR #61

| Item | Covered by |
| --- | --- |
| Refresh moves local drafts to their new lines: `local_staleness` test and the Xvfb run. | WF-13 |
| A draft that can't be placed stays visible: `local_staleness` test and the Xvfb run. | WF-13 |
| The resolved commit is pinned; a moved branch is detected on reopen and from the CLI: `local_staleness` and `local_review` tests. | WF-13 |
| Older saved reviews load: `a_review_saved_with_the_branch_name_still_loads_and_gets_pinned`. | WF-03 |
| Tests for both tickets. | CI |
| Banner when reopening from Home's Recent list: needs human (I checked the banner on an open review only). | WF-13 |

## PR #62

| Item | Covered by |
| --- | --- |
| Broken `keymap.toml`: Keyboard tab shows why, a rebind leaves the file unchanged (headless X display) | WF-18 |
| Broken `ui_state.toml`: changing a filter shows the notice, file unchanged (headless X display) | WF-05 |
| Reset all with a broken `keymap.toml` refuses (tested through `keys::reset`) | WF-18 |
| Settings save keeps comments and unknown keys (session tests) | WF-18 |

## PR #63

| Item | Covered by |
| --- | --- |
| PER-33 fixed in code: clippy `--all-targets`. | CI |
| PER-45 fixed without changing what the tests check: the diff only removes imports. | CI |
| PER-46 fails when the symlink is written through and passes when it isn't: run both ways, above. | CI |
| `clippy --all-targets` clean. | CI |
| No CI config or behaviour change: the diff touches test code and formatting only. | CI |
| CI green: see the checks on this PR. | CI |

## PR #64

| Item | Covered by |
| --- | --- |
| PER-47 fixed with a test: checked by the tests above. | WF-02 |
| PER-48 fixed with a test: checked by the tests above (SIGINT, SIGTERM, SIGHUP). | WF-02 |
| PER-62 fixed with a test: checked by the tests above. | WF-15 |

## PR #65

| Item | Covered by |
| --- | --- |
| PER-35: exact error message pinned in `tests/remote_review.rs` | WF-04 |
| PER-36: exact stderr note pinned in `tests/mr.rs` | WF-04 |
| PER-37: guide text pinned in `tests/docs.rs`; `diff`, `cat`, `search` and `commits` run on a remote review in `tests/remote_review.rs` | WF-08 |
| PER-38: run by hand on a local review; already covered by `relocate_moves_a_draft_to_a_line_of_the_diff` | WF-11 |
| Against a real GitHub/GitLab host: needs human | WF-11 |

## PR #66

| Item | Covered by |
| --- | --- |
| Local review, merge `main` into the branch, press Refresh: only the branch's changes show. Covered headless; needs a human in the GUI. | WF-13 |
| Remote review, two head moves with a draft that cannot be placed: it stays Outdated. Covered headless; needs a human in the GUI. | WF-13 |
| Open a local review with a non-default base, reopen it from Recent: same base. Covered headless; needs a human in the GUI. | WF-13 |

## PR #67

| Item | Covered by |
| --- | --- |
| PER-71 fixed, with a test that failed before the fix (automated) | WF-15 |
| PER-72 test no longer depends on `tar`, shown failing against a broken marker write (run by hand) | WF-15 |
| PER-73 `clippy --all-targets` clean without `#[allow]` (run by hand) | CI |
| CI green: "Build, test and lint" passed at 138bf33 | CI |

## PR #68

| Item | Covered by |
| --- | --- |
| Preview shows each comment's side and matches the real publish (mock GitHub test). | WF-11 |
| Completion uses `--home` / `--db` (tests drive the fish protocol). Trying it in a real interactive shell needs a human. | WF-19 |
| USER.md CLI section checked against the code (read, not generated). | CI |
| App: a renamed file's diff (screenshot on Xvfb). | WF-23 |
| App: Finish review and Publish on a remote request: needs human. The rules are tested in `perusal-session`; the clicks were not tried. | WF-24 |
| GitLab: comments on renamed files and unchanged lines against a real instance: needs human (mock and documentation only). | WF-11 |

## PR #69

| Item | Covered by |
| --- | --- |
| App and CLI treat `n` / `N` the same way (tests on both sides, and the GUI check above). | WF-18 |
| Comments and unknown keys survive a save of `keymap.toml` (tests, GUI). | WF-18 |
| Comments and unknown keys survive a save of `ui_state.toml` (tests only). | WF-18 |

## PR #70

| Item | Covered by |
| --- | --- |
| Format check, clippy and tests pass (commands above). | CI |
| No behaviour changes (token comparison above). | CI |

## PR #71

| Item | Covered by |
| --- | --- |
| `recipes` guide (triage, review for the user, answer feedback, CI gate, changing request, desktop hand-off): `every_line_of_guide_recipes_runs`, `tests/docs.rs`. | WF-01 |
| `admin` guide (doctor/--fix, cache, db, completions, version, commands --json, dev gen/bench, budgets): `every_line_of_guide_admin_runs`, `tests/docs.rs`. | WF-01 |
| End-to-end loop, GitHub-style and GitLab-style: `tests/e2e.rs`. | WF-02 |
| Every command in the skill and guides is in the clap tree, no "written in task" left: `tests/docs.rs`. | WF-01 |
| Warm `files --limit 20` under 200 ms on 10,000 files: measured by hand and by `dev bench`; `tests/file_index.rs` checks a warm call does not diff again (no timing assertion in `cargo test`). | WF-06 |
| USER.md, README, AGENTS.md, DECISIONS.md: read against the command tree. | WF-01 |
| Alias deprecation note with removal version: `CHANGELOG.md`, USER.md. | WF-01 |
| `commands --json` snapshot refreshed (only the `dev bench` description changed). | CI |
| Guides read well to a person: needs human. | WF-01 |

## Desktop regression checklist

| Item | Covered by |
| --- | --- |
| `perusal` with no arguments shows Home (recent reviews, local, URL, browse remote, my reviews). | WF-22 |
| `perusal /path/to/repo branch` opens a local review straight away; `--base <ref>` changes the base. | WF-22 |
| A pull/merge request URL pasted on Home opens a review tab; Enter opens, Tab/Shift+Tab move fields. | WF-22 |
| Several reviews stay open as tabs; middle-click closes one; Esc returns Home. | WF-22 |
| Search on Home filters Recent reviews and My reviews. | WF-22 |
| Files panel switches between List and Tree (`t`); folders collapse and show viewed/total. | WF-23 |
| `/` filter (for example `lines > 100`) narrows the files, with autocomplete and a clear error on bad input. | WF-23 |
| A multi-key sort changes the order; Next/Previous (`n`/`p`) follow the filter and sort. | WF-23 |
| A preset saves, reloads and applies (global and per project). | WF-05, WF-23 |
| Noisy files (lockfile, minified) are collapsed with a one-click expand. | WF-23 |
| `Ctrl+Shift+P` go-to-file jumps to the right batch. | WF-23 |
| Unified and split modes both render; markdown files toggle source/rendered. | WF-23 |
| `v` (eye checkbox) marks viewed and moves the progress bar; Next does not mark viewed by itself. | WF-23 |
| Ctrl/Shift-click groups files manually; `Enter` goes to the next batch and `Backspace` back. | WF-23 |
| Syntax highlighting and the whitespace-ignore setting work. | WF-23 |
| Select lines, Comment adds an inline draft; edit and delete it; Write/Preview and a suggestion block render. | WF-24 |
| A global comment from the Overview/bottom bar is saved as a draft. | WF-24 |
| Reply, Resolve and 👍 on an existing thread (mock host) work immediately. | WF-24 |
| Close and reopen the review: drafts and viewed marks are still there. | WF-21, WF-24 |
| Quit with drafts asks Submit / Keep for later / Discard; Finish review submits (mock host). | WF-24 |
| The commit graph lists the commits; clicking one scopes files and diff, Shift+click a second makes a range, `x` clears. | WF-25 |
| The CI icon shows running (breathing) or done (check/cross) and opens the pipeline in the browser. | WF-25 |
| Refresh (circular arrow, `R`/`F5`) and the "Move to latest" banner keep drafts where lines survive. | WF-25 |
| Ask AI on a selection streams activity with a Stop button and saves the chat (needs an agent CLI, or "needs human"). | WF-24 |
| An AI review lands as AI-tagged drafts that can be accepted, edited or discarded. | WF-24 |
| Settings opens, tabs switch, Done closes; changes (theme, fonts, zoom `Ctrl +/-/0`) apply live and persist after restart. | WF-26 |
| Hosts: adding a GitHub/GitLab host with a token works and the token file is mode 0600 (or the keychain). | WF-26 |
| Settings > Keyboard rebinding takes effect; `?` lists shortcuts and `Ctrl+P` opens the palette. | WF-26 |
| First run (fresh `PERUSAL_HOME`) shows onboarding. | WF-22 |

## Unverified notes (DECISIONS.md, docs/PROGRESS.md)

| Item | Covered by |
| --- | --- |
| Agent CLI flags for claude, codex, opencode and gemini were not all verified against the real CLIs | WF-15 |
| Cursor styles could not be verified visually | WF-26 |
| `glab auth status --show-token` parsing is unverified against the real CLI | WF-17 |
| OAuth device flow against a live OAuth app is unverified | WF-17 |
| Window chrome is unverified on real window managers | WF-26 |
| Release packaging steps after the Flatpak fix are unverified | WF-27 |
| Custom commands, gemini, codex and opencode launches are not verified against a branch with hooks | WF-15 |
| GitLab positions of unchanged lines were not tried against a live GitLab | WF-11 |
| A real GitHub or GitLab host is unverified for remote reviews, threads, submit, CI and watch | WF-04, WF-11, WF-12, WF-14 |
| Submitting from the desktop app was not tried | WF-24 |
