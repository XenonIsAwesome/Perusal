# Using Perusal

## The command line (`perusal-cli`)

`perusal-cli` does the review work of the app from a shell, for people and for AI agents. It shares the desktop app's database, so a review, its drafts and its viewed marks are the same in both.

```bash
perusal-cli review open https://github.com/o/r/pull/3     # or ~/src/app:feature for a local branch
perusal-cli files summary                                 # how big is it, where is the change
perusal-cli diff src/lib.rs
perusal-cli comment add --path src/lib.rs --line 12 'Why?'   # a draft, local until you submit
perusal-cli submit --verdict comment --summary 'One question.' --dry-run   # then --yes to post
```

* **For people:** tables, colour and a pager; `--wizard` builds any command by asking (see Guided mode), `walk` steps through batches.
* **For scripts and agents:** `--json` (one envelope), fixed exit codes, `commands --json`, the embedded `skill` and `guide` pages and an MCP server (`perusal-cli mcp`).
* **Nothing posts to a host unless asked:** posting commands confirm on a terminal and need `--yes` without one.

`perusal-cli guide` lists the guides; `guide recipes` has command sequences for common jobs (triage a huge request, review for someone, answer feedback, gate on CI, follow a changing request, hand off to the app) and `guide admin` covers `doctor`, caches, the database, completions and benchmarks.

The database is `~/.local/share/perusal/perusal.sqlite` (or `$XDG_DATA_HOME/perusal`; `--home`/`PERUSAL_HOME` move the folder, `--db`/`PERUSAL_DB` the file). The base of a local review is the merge-base with the repository's default branch (`origin/HEAD`, else `main`, `master` or `develop`); `--base` overrides it. The per-file stats of a review are cached in the database per base and head, so later commands on a 10,000-file review answer in well under 200 ms.

The first CLI's forms (`files <repo> <branch>`, `view`, `draft`, `export`, `mr <URL>`, `gen` and `bench`) still work as hidden aliases, print a one-line pointer to the new form on stderr (`--quiet` hides it) and **will be removed in 0.4.0**; see `CHANGELOG.md`.

Reviews from the command line, of a local branch or of a pull or merge request (`--json` on any of them prints one stable JSON document):

```
perusal-cli review open ~/src/app:feature --title 'Login'   # also makes it the current review
perusal-cli review open https://github.com/o/r/pull/3       # asks the host once: fetches the code and pins the head
perusal-cli review list --unfinished                        # the Recent list; review show / use / rename / pin / discard / expire
perusal-cli files summary                                   # totals, progress, biggest directories (--by dir|ext|language|status)
perusal-cli review view --filter '!noisy && !generated' --sort 'changed desc'   # the saved view the app restores
perusal-cli files --saved --group                           # files with their batch numbers (--tree for a directory tree)
perusal-cli batch next --mark                               # walk the batches; the position is saved with the review
perusal-cli viewed mark 'docs/**'                           # PATH globs, --filter, --all, --exclude-noisy; with nothing named: the current batch
perusal-cli rules test go-tests                             # how a grouping rule would batch this review
perusal-cli submit --verdict comment --summary 'Two fixes needed.' --dry-run --json   # preflight (draft counts, unviewed files); changes nothing
perusal-cli submit --verdict approve --out review.md         # local branch: write the Markdown export, mark the review submitted, delete the drafts
```

Every command that takes files accepts the same selecting options: `PATH...`, `--filter`, `--sort`, `--preset`, `--saved`, `--commit`, `--range`, `--batch`, `--all`, `--hide-ws`, `--unviewed` and `--exclude-noisy` (see `perusal-cli guide files`). Removing things (`review discard`, `review expire`, `rules remove`) asks first; without a terminal it exits 7 unless `--yes` is given, and `--dry-run` lists what would go. A pull or merge request works like a local branch once `review open <URL>` has saved it: the commands above read the saved state and the cached code, and `review check`, `review update` and `review refresh` ask the host again. Before that they exit 3, and most name the `review open` to run. `submit` on a local branch writes the same Markdown the app's Finish review writes (stdout or `--out`), deletes the drafts unless `--keep-drafts`, and marks the review submitted; it asks for nothing because nothing leaves the machine. A comment needs a summary or a draft, request-changes needs a summary (exit 2 otherwise). New drafts or viewed marks reopen a submitted review. Not submitting is "Keep for later". On a pull or merge request `submit` posts to the host as you: GitHub gets one review call (general comments follow it as conversation comments; with nothing but general comments and the verdict `comment` there is no review call), GitLab draft notes and one bulk publish, removed again if nothing got out. When GitLab publishes only part (a line it cannot place, or a failure half way), the posted drafts are deleted, the rest are kept and the message says which; the app does the same. GitLab has no `request-changes` (exit 2). It first checks that the pinned head is still the host's, that the token can write (where the host reports its scopes; an empty list, as GitHub App tokens have, counts as not reported), and (GitHub) that you are not approving or requesting changes on your own request; `--dry-run` stops there. It asks before posting (without a terminal: exit 7 unless `--yes`). A comment on a whole file (a draft with a path and no lines) is posted on the file itself: GitHub through a pending review when there is one, GitLab as a file note (a GitLab older than 16.4 gets a thread that names the file). Comments on lines or files outside the diff, and stale ones, join the summary. If GitLab refuses the approval after publishing, or a GitHub general comment fails after the review, do not submit again: the posted drafts are deleted (unless `--keep-drafts`).

### AI from the terminal (`ai`)

```bash
perusal-cli ai agents                              # which agent CLIs are installed; `ai models [AGENT]` lists models and effort levels
perusal-cli ai ask 'Could this overflow?' --path src/a.rs --lines 40-44 --as-draft
perusal-cli ai review --min-severity major --replace --dedupe   # findings become AI drafts; nothing is posted
perusal-cli ai generate filter 'big unviewed Rust files' --apply   # also sort and rule
perusal-cli ai chat show | ai chat new             # the same chat the desktop app shows
perusal-cli ai prompts list | show review | set chat --file my.md | reset chat
```

The agent is your own CLI, run read-only where it has such a mode, in a copy of the code at the pinned head, without tokens in its environment. It uses the agent, model and effort from the settings (`--agent`, `--model`, `--effort`, `--timeout` override). A missing, failing, timed-out or stopped agent exits 8, and `ai` refuses to run from inside an agent's snapshot. `perusal-cli guide ai` has the details.

### Skill, guides and the command schema (for agents)

```
perusal-cli skill                 # one short page for an agent: ground rules, quick start, guide subjects
perusal-cli skill --install       # write it to ~/.claude/skills/perusal/SKILL.md (--dir <folder> for another agent; --dry-run previews)
perusal-cli guide                 # list the guide subjects; `guide basics` prints one, `guide --all` every one, `guide search <text>` finds a word
perusal-cli commands --json       # every command, argument, option and exit code; marks the commands that post to a host
perusal-cli version               # version, git commit, JSON schema number
perusal-cli mcp install           # prints a prompt an agent follows to register `perusal-cli mcp` in its own config (edits nothing)
```

The skill and the guides are embedded in the binary (`crates/cli/skill/SKILL.md`, `crates/cli/guides/*.md`), so they always match the commands you can run.

### Settings from the terminal

`perusal-cli config list|get|set|unset|path|reset` reads and changes every setting of the app (window-only ones are marked `gui_only`), `keys list|set|reset` the keymap, `theme list|check|path|docs|use` the themes, `controls list|hide|show|reset` the hidden buttons and `notify list|set|test` the desktop notifications (of the app and of `watch`). Values are validated before saving (exit 2). The app reads these files when it starts, so restart it to see a change, and close it first: a running app writes its own copy back when you change something in it. `perusal-cli guide config` has the details.

## MCP server (for agents)

```
perusal-cli mcp                   # an MCP server on stdio; only the protocol goes to stdout, logs go to stderr
perusal-cli mcp tools             # the tools it offers (`--json`: input schemas and annotations)
claude mcp add perusal -- perusal-cli mcp
```

It uses the same database as the app, so drafts an agent writes show up there. The tools cover opening and reading a review and writing local drafts, ending at a dry run of submit. No tool posts to a host unless the server is started with `--allow-post`, which adds `submit`, `comment_publish`, the thread actions and a few host reads; each post needs `confirm: true`, and a client that can ask you does. `--allow-ai` adds `ai_ask` and `ai_review`. Waiting and streaming commands stay on the command line. `perusal-cli guide mcp` lists the tools, resources and prompts.

### Checks and watching (`ci`, `watch`)
```
perusal-cli ci status github.com/o/r#5            # none, pending, running, success, failed or canceled, the jobs and the page
perusal-cli ci wait --timeout 30m                 # script gate: exit 0 success, 10 failed or canceled, 11 timeout
perusal-cli watch --jsonl                         # one line per change: commits, force-push, checks, threads, merge, close
```

On GitHub the state covers check runs and commit statuses (also the desktop app's icon). `watch` polls every `PERUSAL_POLL_SECS` (else 30 s) and remembers what it saw, so `--once` from a script reports what changed since last time. It also sends a desktop notification for each event switched on under `perusal-cli notify` (the app's Settings > Notifications): passed, failed or canceled and newly started checks, new commits, force-push, merge, close and reopen. Thread events do not notify, and with the master switch off it is silent. A rate limit ends either command with exit 5 and `retry_after`. `perusal-cli guide ci` has the details.

### Reading code (`diff`, `cat`, `search`, `commits`)
```
perusal-cli diff src/lib.rs --context 5            # unified diff; --format split, --full, --ignore-ws, --words
perusal-cli diff --with-comments                   # your drafts under the lines they are about
perusal-cli diff --commit 3f9a2c1                  # one commit's own change (also --range OLD..NEW, --saved)
perusal-cli cat src/lib.rs --at base --lines 10-40 # a file at head, base or any commit
perusal-cli search 'TODO|FIXME' --context 2        # changed lines; --side old|both, --whole-files, -F, -i
perusal-cli commits list | commits files SHA | commits scope [SHA|OLD..NEW | --clear]
```
`diff` takes the same file selection as `files`; with none it shows the current batch. `--json` rows have `kind`, `old_no`, `new_no`, `text` and `commentable` (whether a comment can be anchored there). Output stops at `--max-lines` (default 2000) with an explicit `truncated` row; `0` never cuts. The saved commit scope applies only with `--saved`. `perusal-cli guide diff` has the details.

### Guided mode (`--wizard`)
`perusal-cli --wizard` opens a searchable command picker (type to filter, arrows, Enter; your last wizard commands are listed first). `perusal-cli files --wizard` starts at that command, and a group such as `thread --wizard` asks for the subcommand. It asks for the required inputs, then the common options, then offers one checklist for the rest; reviews, changed files, presets and verdicts are picked from lists (a verdict the host would refuse is greyed out with the reason). After each step it shows the command being built. Nothing runs before the final `Run this command?`; for a command that posts, that question says where and as whom, and your yes is the confirmation. `--wizard --print` prints the command and stops; `--wizard --dry-run` runs it as a dry run. Ctrl+C (or Esc) cancels with exit 130. It needs a terminal: scripts and agents get exit 2 `needs_terminal` and should use `commands --json`. The history is `wizard_history.json` in the data folder.

### Options every command accepts
`-r/--review TARGET` (`PERUSAL_REVIEW`), `-C/--repo DIR`, `--json` (`PERUSAL_FORMAT=json`), `--jsonl`, `--fields a,b,c`, `--limit N`, `--offset N`, `--count`, `-q/--quiet`, `-v/--verbose`, `--color auto|always|never` (`NO_COLOR`), `--no-pager`, `--yes` (`PERUSAL_YES=1`), `--dry-run`, `--wizard` (`--print`), `--offline` (`PERUSAL_OFFLINE=1`), `--db PATH`, `--home DIR`.

`filter check EXPR` (`--sort` for a sort) says what is wrong and where (exit 2; `--json` puts `{code, column, length, message, suggestions}` in `error.item`), `filter test EXPR` counts and samples the matches in the current review (`--limit`, default 5), `filter fields|functions|reference` describe the language, and `filter suggest PARTIAL` completes it. `preset list|show|save|delete|default|apply|resolve` manage the presets of the app's presets menu (`presets.toml`): global, or `--project` for the review's repository. `perusal-cli guide filter` has the details.

A target is a URL (`https://github.com/o/r/pull/12`, `https://git.acme.dev/g/p/-/merge_requests/9`), a short form (`github.com/o/r#12`, `git.acme.dev/g/p!9`), `path:branch`, `:branch`, `.`, `#14` (a saved review) or `@last`. Without `-r` the CLI uses `PERUSAL_REVIEW`, then the current review (`cli_state.toml` in the data folder), then the repository and branch of the working directory; otherwise it exits 2 and lists these choices.

Output is a table on a terminal (colour, pager) or one JSON envelope with `--json`: `{schema, ok, command, review, data, page, warnings, hints, error}`; progress and prompts go to stderr. Errors read `error[code] message` with a `next:` hint and use these exit codes: 1 internal/not_implemented, 2 invalid_input/needs_terminal, 3 not_found, 4 auth_required, 5 offline/rate_limited, 6 head_moved/host_refused/approval_refused, 7 needs_confirmation, 8 agent_missing/agent_failed, 9 empty, 10 ci_failed, 11 timeout. A command that posts or deletes asks `[y/N]` on a terminal and exits 7 without one unless `--yes`.

## Filter language

`content` is the text of a file's added and removed lines, so `content ~ "TODO"` or `content ~ /(?i)unwrap\(/` finds files by what changed inside them (read once, the first time a filter or sort uses it).
Fields: name path ext language status binary generated additions deletions net ratio hunks size viewed comments unresolved ai noisy changed.
`comments` counts your drafts and the host's comments, `unresolved` the host's open threads; the CLI reads the threads when a filter or sort names either, and offline it counts only drafts (warning `threads_not_loaded`).
Operators: `&& || ! == != < <= > >= + - * / %`, regex match `~ /re/`, substring `~ "text"`.
Aggregates over all files: `avg() sum() max() min() count() top(n, expr) bottom(n, expr)`.
Examples: `additions > avg(additions)`, `name ~ /test/ && !viewed`, `top(10, additions + deletions)`.
Sort: any expressions, comma separated, each optionally `asc` or `desc`.

## Presets, keys, themes
Presets are TOML (global and per project, keyed by normalized remote URL, or by the canonical path for a repository without an origin remote); a project default auto-applies. The presets menu and Settings read the file each time they open, so presets saved by `perusal-cli` or another window show without a restart. A request's presets belong to its repository, and `perusal-cli` shares them. Each save, star or delete reads the file again and changes only that one preset, so nothing saved in the meantime by the CLI or another window is lost. If `presets.toml` does not parse, it is left exactly as it is: the app says why (a notification, the presets menu and Settings), `perusal-cli preset` fails with exit 2, other `perusal-cli` commands warn that presets are ignored, and nothing is saved until you fix or remove the file.
Keymap overrides go in `keymap.toml` under `[keys]`. Themes: see `crates/app/themes/AGENTS.md`; check with `perusal theme check`.

## Hosts and tokens
GitHub/GitLab (cloud and self-hosted). Tokens go to the OS keychain when `secret-tool` is available, otherwise to a mode-0600 file outside the database.
Self-hosted hosts with a private CA work once the CA is in the system trust store (`update-ca-certificates`, or `SSL_CERT_FILE`/`SSL_CERT_DIR`); `PERUSAL_CA_FILE` adds one more. SSH keys only cover git transport; commenting needs a token.

## Agents
Agents run read-only in a checkout of the reviewed head, with a minimal environment (no tokens). Their output is only ever
saved as AI-tagged drafts. Every prompt (chat, review, filter/sort/rule generation) is an editable Markdown template in `~/.config/perusal/prompts/` (Settings, AI, Open prompts folder); see the `AGENTS.md` there.

## Browser extension
`extension/build.sh` builds Chromium and Firefox zips. The **Open in Perusal** button appears on pull/merge request pages of github.com, gitlab.com and any site you enable.
For a self-hosted GitLab or GitHub Enterprise, open a merge request there and click the Perusal toolbar icon: the extension guesses the type from the URL and page content, you can override it, and **Enable here** asks the browser for permission for that one site.
The extension settings page also picks which of the four page corners holds the button (default bottom right), and lists every site with its type (Auto-detect, GitHub or GitLab), and lets you edit, re-grant or remove it.
Releases also include a signed Chromium `.crx` when the `CRX_PRIVATE_KEY` secret is set (install by dragging it onto `chrome://extensions`; the key fixes the extension ID, so never change it).
Firefox release builds only install signed add-ons: the release workflow signs the `.xpi` through Mozilla (unlisted) with the `AMO_JWT_ISSUER` / `AMO_JWT_SECRET` secrets, for final tags only (pre-releases get just the unsigned zip, because Mozilla accepts each version number once). If Mozilla has not approved it in time, the release is published without the `.xpi` and the job warns. The unsigned zip is always published, which loads temporarily (`about:debugging`) or in Developer/Nightly/ESR with `xpinstall.signatures.required=false`. On Firefox, MV3 sites also need the permission granted (toolbar icon or settings page).

## Files panel
Switch between **List** and **Tree** in the Files header (or press `t`; the choice is remembered). Tree mode groups files by directory,
folders first, compresses single-child chains (`crates/ui/src`), and shows `viewed/total` and `+/−` for each folder.
Click a folder to collapse or expand it; **Collapse all** and **Expand all** act on every folder. Moving with `n`/`p`/Enter follows the
order shown in the tree and expands folders to reveal the current file.

## Settings
Open **Settings** in the review header (or press `s`). Everything is saved to `~/.config/perusal/settings.toml`. Saving changes only what you changed, so comments and settings written by a newer version stay in the file.

A save reads the file again and applies only what you changed, so changes made meanwhile by `perusal-cli` or another window are kept; the panel reads the file each time it opens. If the file does not load (it is not TOML, or a value does not fit its setting) or cannot be read, the app and the CLI use the defaults and leave it exactly as it is. The app says why (at start, in Settings and when a save is refused) and skips first-run setup; changes you make then last until you quit. `perusal-cli` refuses commands that would change the file (exit 2 for a file that does not load), and commands that use it warn `settings_unreadable`. Fix or delete the file to save again.
- **Appearance > Buttons:** *Button labels* (on by default) shows a name next to each icon button, on the review screen, Home and in Settings, with a small preview under the switch. A toolbar that has no room drops names on its own, the least important first, until everything fits; tooltips (with their shortcuts) stay. Close buttons, fold arrows, window buttons, the comment formatting buttons, the rename / pin / delete buttons of Home rows, the CI icon and gutter markers stay icons. With labels on, the Files panel buttons sit on a second row under the *Files* title.
- **Appearance:** theme (the four built-ins plus any valid file in `~/.config/perusal/themes/`), and an option to follow the OS light/dark setting with a chosen pair.
- **Review:** group related files automatically, and List or Tree for the Files panel.
- **Diff:** default diff view (Unified or Split), whether batched files open in split panes or one column, the pane layout, and whether Markdown files open as a source diff or rendered. Both can still be switched per file in the file header (`u` toggles Unified/Split, `m` toggles Markdown Diff/Preview).
- **AI:** which agent CLI to use (Claude Code, Gemini CLI, Codex, opencode) or a custom command.

## Filter autocomplete
Press `/` and type. Suggestions with descriptions appear for fields, functions and values (`status == "ad` offers `added`). Up/Down choose, Tab accepts, Enter runs the filter, Esc closes.

## Selecting lines, grouping files
Click a diff line, drag across several, or Shift+click to extend. A bar offers **Comment** and **Ask AI** for exactly those lines (`c` and `a` also work).
In the Files panel, Ctrl+click toggles files and Shift+click selects a range; **Review together** turns them into one batch, and **Ungroup** undoes it. A batch (manual or rule-based) opens in **split panes** by default, one per file, or stacked in one column; switch with the floating bar or `w`, and set the default in Settings. Pane layout (automatic, side by side, rows, grid) is the bar's layout button. Drag a divider to resize; it snaps to halves, thirds, quarters and to dividers in other rows (turns green). Drag a pane's grip (left of its header) onto another pane: the middle swaps the two, while a side of the target (a blue half previews it) splits that pane and puts the dragged one there, the other panes filling the gap. The layout button then shows a **custom** icon; click it or the reset button to return to a preset. Corner handles move two dividers at once; double-click a divider or use the reset button to even out sizes. **Full screen** (`F11` or the bar button, Esc leaves) gives the whole window to the diff. **Ctrl + mouse wheel** zooms like Ctrl +/-. Manual groups last for the session. By default zoom resizes only the diff area (code, comments, rendered Markdown); the side panels, bars and filter row keep their size. Turn off Settings > Appearance > *Zoom only the code* to zoom everything.

## AI
**Ask AI** (`a`) opens a chat in the right panel with the selected lines as context. Answers can be saved as AI-tagged drafts with **Add as draft**.
**AI review** starts a new chat (so does `perusal-cli ai review`) and runs the review prompt template (`prompts/review.md`) and adds its findings as AI-tagged drafts you can edit or remove. Nothing is posted to the host. The agent is also told about the discussion already on the merge request and your local drafts (so it does not repeat them) and gets the merge request link to fetch the overview itself.
Agents run headless in a read-only snapshot of the reviewed head (the commit the diff on screen was built from; new commits reach both on Refresh), with a minimal environment: only PATH, HOME, LANG, TERM, TMPDIR and XDG_RUNTIME_DIR are passed, and any variable whose name looks like a credential (TOKEN, KEY, SECRET...) is dropped, including API keys such as `ANTHROPIC_API_KEY`. Agents that need such a variable must use their own stored login.

## Layout and controls (v2)
- **File header:** the path has a copy button (a toast confirms). Side-by-side shows a single column for files with nothing on one side (added, deleted, only additions, only deletions).
- **Floating bar** at the bottom of the diff: previous/next batch, a comment on the whole merge request, Unified/Split, Diff/Preview for Markdown, and **Finish review**.
- **Disable AI features** (Settings, AI tab, off by default): one switch that turns off AI review, Ask AI (button, tab and `a`) and every Generate with AI box, without touching your hidden-button choices. Stored as `ai_enabled`. The first time it is switched off a small popup appears once (`ai_egg_seen` in `settings.toml`, no UI control); the picture is embedded in the app, so nothing is fetched.
- **Keyboard in Settings and Home:** with no text field focused, Settings takes `1`-`7` (tab), `[` `]` or Left/Right (previous/next tab) and Enter (Done). Home takes `1`/`2` (Recent / My reviews), `/` (search), `u` `l` `b` (open by URL, local branch, browse), `s` (Settings), `r` (reload My reviews), Up/Down or `j`/`k` to move through Recent reviews and Enter to open the selected one. Esc leaves a text field first.
- **Hidden buttons** (Settings, Appearance, Interface, Customize): opens a miniature skeleton of a review. Click any button in it to hide or show that button in real reviews; hidden ones are grayed out with a dashed border, and Show all restores everything. Stored as `hidden_controls` in `settings.toml`. Settings and Home can't be hidden, and keyboard shortcuts keep working for hidden buttons.
- **Publish comments instantly** (Settings, off by default): on remote reviews each new comment is posted as soon as you add it and Finish review (and `f`) is hidden; turn it off to approve or to post a summary. Leftover drafts show a publish icon.
- **Finish review** (`f`) posts your drafts plus an optional summary and a verdict (Comment, Approve, Request changes; GitLab has no Request changes). You can finish before viewing every file. For a local review it copies your drafts as Markdown and saves a file.
- **Sidebars** collapse with their chevron buttons and resize by dragging the divider; the right panel's Commits and Drafts sections collapse too. Layout is remembered.
- **Commit scope:** click a commit to review only that commit. A chip above the file list shows it; click it again or the close button to show everything.
- **Symlinks** are shown in italics with a link icon and a note about the old and new target.
- **Markdown preview** is a rich diff like GitHub's: added text is green, removed text is red and struck through, and edited words inside a paragraph, heading, list item or table row are marked word by word. It supports commenting at the finest grain: click a paragraph, list item, table row or single code line (Shift+click to extend) and press `c`. The comment anchors to the source lines. Added and deleted files show plain. Switching to the preview (or opening a file rendered) scrolls to the first change instead of the top of the file.
- **Filters:** `ai` lists files with AI drafts and `comments > 0` files with any draft.
- **Text fields** support mouse selection: click to place the caret, drag to select, double-click for a word, triple-click for all.
- **AI:** while an agent works you see a loading indicator, the elapsed time and what it is doing (for Claude Code: files read, searches, web lookups). **Stop** ends it immediately. Settings has the agent, model, effort/variant and the response timeout (15 minutes by default, or No limit).

## Grouping rules
Settings has the built-in rules (C/C++ headers and sources, TS/JS tests, Python tests, Rust tests, Protobuf with generated files) with an on/off switch each, and lets you add your own: a regular expression with a named `(?P<stem>...)` group. Files matching the same rule with the same stem, even in different folders, are batched. The first matching rule wins and very generic names (main, lib, index...) are ignored.

## Custom themes
Settings > Appearance > **Open themes folder** opens `~/.config/perusal/themes/` in your file manager and creates an `AGENTS.md` there that explains the format to an AI agent. Open your agent in that folder and ask, for example: "Read AGENTS.md, then create a warmer dark theme called warm.toml and validate it with `perusal theme check warm.toml`."

## v3 additions
- **Remembered:** My reviews filters are remembered between runs; each review remembers its own file filter and sort. **Leaving a review:** closing a tab or the window with unsubmitted drafts or a partly viewed list asks to Submit/Finish, Keep for later or Discard. **Find:** Ctrl+F searches the diff or the overview (Enter / Shift+Enter or F3 step through matches, Esc closes). **Reordering:** drag tabs to change their order. Saving keeps the comments and unknown keys of their file (`ui_state.toml`). If it does not parse, it is left as it is and the app says so when you change a filter.
- **Publish now:** the comment box on a pull or merge request has a Publish now button next to Add draft; it posts that comment to the host immediately instead of keeping it as a draft (if posting fails it stays a draft).
- **Panels:** drag the bar between Commits and Drafts in the review panel to resize them. **Errors:** every error message has a copy button.
- **Local reviews and new commits:** a local review stays on the commit it was opened at. When the branch moves, the app shows a banner with a Refresh button, also when you reopen the review. Refresh moves your drafts with their lines and unmarks viewed files that changed. It also takes the merge-base with the base branch again, so after merging that branch in, only your branch's own changes show. A base branch you picked is remembered for the review (also from Recent); name another one when opening it to change it. Comments on removed lines move with the base the same way, for requests too. A draft whose lines were rewritten keeps its old line numbers and is marked **Outdated**. On the command line, reading commands warn `branch_moved` and stay on the same commit; `perusal-cli review open <path>:<branch>` takes the new ones. Reviews saved by an older version move to the branch's current commit the first time they are opened again.
- **Refresh:** the circular arrow in the review header (or R / F5) fetches new commits, CI and comments and brings the review up to date, keeping drafts, filter and sort; a spinner and a progress bar show it is working. Files you had marked viewed that changed in the update are unmarked (also when you reopen a review whose request has new commits).
- **Tabs:** every review opens in its own tab next to Home (Ctrl+Tab and Ctrl+Shift+Tab switch, Ctrl+W closes). Esc goes to Home; reviews keep running in the background and are saved continuously.
- **Home:** the start tab (Recent reviews or My reviews) is a setting under Settings, Home; with no recent reviews it always starts on My reviews. *Recent reviews* and *My reviews* tabs. Recent reviews refreshes the Open/Merged/Closed state of remote reviews when the app starts, when you open the tab and about every minute while the app runs, and shows the state an open review tab has just seen. Opening a recent review puts you back on the file and commit you were last looking at. Pictures (PNG, JPEG, GIF, WebP, BMP, TIFF, ICO, SVG) are shown as Before and After side by side instead of the binary-file note; shift + mouse wheel scrolls long lines sideways. Zooming with Ctrl + / Ctrl - / Ctrl + wheel briefly shows (fading in and out, above the floating panel) the zoom level with a button that resets it to 100% (Ctrl 0 does the same). My reviews lists every pull and merge request in the projects you are a member of and can review in (GitHub: repositories you can push to; GitLab: projects where you are at least Developer; the 30 newest per project, 40 most recently active projects), across every account you signed in to. Filters, modelled on GitHub's issue browser: Author, Assignee and Label dropdowns (multi-select; choices in one dropdown are OR-ed, different filters are AND-ed; Me is the first choice of the people dropdowns), an *Assigned to me as reviewer* toggle (GitLab reviewer lists; GitHub has no dependable reviewer list so it still lists everything you can review), Remote (All/GitHub/GitLab) and State chips. Dropdowns only offer values that exist on the requests left after the other filters, and have a Filter box. Recent reviews has the same Remote/State filters. Rename, pin and delete reviews from the list; rename the open review with the pencil next to its title.
- **Open a review:** URL, local branch (with an optional base branch or commit), or browse a repository. Public repositories work without a token.
- **Accounts and setup:** Settings > Accounts, or the first-run setup. Sign in with a pasted token, your `gh`/`glab` login, or the browser (OAuth device flow; needs an OAuth app client ID for the host). Settings is also available from Home.
- **Sort and presets:** next to the filter there is a sort field (`additions + deletions desc, name asc`) with autocomplete, and a presets menu to save filter+sort per project or globally and make one the default.
- **Comments:** a Markdown editor (bold, italic, code, quote, list, link, suggestions, Preview tab). Comments, including other people's, appear under their line in the diff; collapse one or all of them, and switch a comment between rich and raw. Hovering a comment highlights the lines it is about. A collapsed comment shrinks to a comment icon in the line-number gutter (click it to expand), and resolved threads start collapsed. Edit your own drafts, including AI ones, from the card or the Drafts list.
- **Next vs viewed:** Next no longer marks files viewed. The eye box in the floating bar does.
- **CI and updates:** a CI icon in the header (click for the checks page). Merged, closed, new commits and CI results appear as in-app notifications and as desktop notifications (Settings > Notifications).

## Testing against a mock host
`PERUSAL_API_BASE` replaces the API base URL, `PERUSAL_GIT_BASE` replaces the clone base (for example `file:///srv/git`), and `PERUSAL_POLL_SECS` sets the update interval. Useful for GitHub Enterprise proxies and for tests.

## v4 additions
- **Sort** is a button that opens a tier panel: add tiers from field chips or write an expression, flip asc/desc, reorder, remove. **Generate with AI** (sparkle next to the filter, inside the sort panel, and in Settings > Review > Grouping rules) turns a plain description into a filter, sort or rule using your agent.
- **Hide whitespace-only changes** (space-bar button in the filter row, default in Settings > Review). Filter fields `whitespace` and `meaningful` work in filters and sorts.
- Settings has tabs: Appearance (themes, built-in title bar), Accounts (Import all logins from gh/glab, including enterprise/self-hosted hosts), Notifications (per-event desktop notifications), Review, Presets (global and per-project), AI (model and effort dropdowns with a Custom option).
- Grouping rules can be duplicated (built-ins too) and custom ones edited; the C/C++ rule covers .h .hh .hpp .hxx .inl .ipp .tpp .txx .c .cc .cpp .cxx .cu .cuh .m .mm.
- Files in a grouped batch can be collapsed from their header. Next wraps from the last batch to the first. A symlink always shows "Go to the original" (it says so when the target is not part of the change). The merge request link in the header opens it in the browser.
- Comments render bold, italic, mono code, clickable links and highlighted code blocks; suggestions are shown as a diff against the original lines.
- Settings > AI has an Agent executable field (full path) that overrides the PATH lookup, with a line showing which executable will be used.
- With opencode selected, the Model dropdown lists the models from `opencode models` (free opencode/ ones first); Custom still lets you type any name.

## Releases
Push a tag like `v1.2.3` to build and publish: `.deb`, `.rpm`, AppImage, Flatpak bundle, a tarball, both browser extensions and `SHA256SUMS`. The package version is the tag without the `v`. Each package type is built by its own job: if one fails, the release is published without that type and the run's summary names it ("Re-run failed jobs" adds it later). A failing test blocks the whole release. Pull requests run the test suite and clippy.

## v5 additions
- **Keys:** `?` lists every shortcut and `Ctrl+P` opens a command palette (type to filter, Enter runs). Rebind keys in `~/.config/perusal/keymap.toml`:
  ```toml
  [keys]
  comment = "z"
  next_file = "j"
  ```
  A single character is case sensitive (`n` and `N` are two keys, Shift+n types `N`); names such as `Enter` or `Ctrl+P` are not. Tooltips and the footer show the keys in effect. A key bound twice or an unknown action name makes the whole file ignored, with a warning. Settings > Appearance > Keyboard has a vim preset (j/k) and opens the config folder.
- **Quitting:** closing the window (or Ctrl+Q) with an unfinished review asks: Submit (remote reviews), Keep for later (drafts are saved either way), Discard.
- **Existing threads:** each thread card has Reply, Resolve/Unresolve and a thumbs-up; your own comments and replies also have Edit and Delete. These go to the host at once and are not part of the pending review. The person icon in the header requests a review from the usernames you type.
- **New commits:** when the host head changes a banner offers Move to latest. Drafts follow their lines where those survive (the toast says how many need a new place), and files that changed are marked unviewed again. A force-push is reported as such. Until you move, the review stays on the commit it was opened at, also after you close and reopen it or open it with `perusal-cli gui open`.
- **Commits:** Shift+click a second commit in the graph to scope the review to the range.
- **Comments on a whole file:** the comment button on a file's header writes a draft about the file as a whole. It shows under the header and is posted on the file when you finish the review. Comments come at three levels: on lines, on a file, on the whole merge request.
- **Comments on removed lines** are posted on the old side of the diff.
- **Manual file groups** are saved with the review.
- **Fonts and motion:** Settings > Appearance has UI font, code font, code line height, ligatures and Reduce motion.
- **Tokens** go to the OS keychain when `secret-tool` is available (GNOME Keyring, KWallet); existing token files are moved there on first use.
- **Links:** `perusal <link>` opens in the running window. For an AppImage, Settings > Appearance > Links registers it as the `perusal://` handler.
- **GitLab sign-in** also works through the browser (OAuth device flow) once you enter the client ID of an OAuth application with device flow enabled.
- **Overview:** pull/merge request reviews have two screens in the centre pane, switched with the Overview / Changes tabs or the `O` key. The Overview shows title, state, branches, the Markdown description and the general conversation (comments not tied to a line, plus your own global drafts), with a button to add a global comment and one to jump to the changes. It is the first screen by default; Settings > Review > First screen can open on the code instead. Selecting a file, `n`/`p`, `Enter` and the like jump to the code. Local branch reviews have no overview.

- **User pictures:** people show with their host picture (overview author, assignees and reviewers, comment authors and replies, commits in the graph, My reviews rows). When a picture is unavailable or does not apply, such as a local git committer, you get a generated badge: two letters of the name (`XenonIsAwesome` is `XA`) on a colour picked from the name.
- **My reviews search:** free text also searches the overview text; qualifiers `author:bob`, `assignee:alice`, `reviewer:carol`, `label:bug`, `project:grp/app`, `host:corp`, `state:open`, `kind:gitlab`, `is:draft`, `user:name` (any role) work too, and a leading `-` excludes.
- **Publish now:** the comment box on a pull or merge request has a Publish now button next to Add draft; it posts that comment to the host immediately instead of keeping it as a draft (if posting fails it stays a draft).
- **Panels:** drag the bar between Commits and Drafts in the review panel to resize them. **Errors:** every error message has a copy button.
- **Refresh:** the circular arrow in the review header (or R / F5) fetches new commits, CI and comments and brings the review up to date, keeping drafts, filter and sort; a spinner and a progress bar show it is working. Files you had marked viewed that changed in the update are unmarked (also when you reopen a review whose request has new commits).
- **Tabs:** middle-click a review tab to close it. **Whole-request comments** (the overview Comment button) are drafts like any other and are posted as separate conversation threads when you finish the review.
- **Search on Home:** Recent reviews and My reviews each have a search box above the filters. Every word you type must match (case-insensitive) the title, repository/branch or host, project, number, author or state, and it combines with the Remote and State chips. The clear button empties it.

## Keyboard, search and reactions (v5.1)
- **Go to file:** `Ctrl+Shift+P` opens a file search (file-name matches first); Enter jumps to the batch that holds the file. Files hidden by the current filter say so.
- **Rebinding in the app:** Settings > Keyboard lists every shortcut; click one and press the new key (Esc cancels, conflicts and keys the app keeps for itself are refused). Changes apply at once and are written to `keymap.toml`, which gets only your overrides; its comments and unknown keys stay (a comment on an override that is removed goes with it). If `keymap.toml` does not load, the app uses the default keys and says why, and neither a rebind nor Reset all touches the file; fix it, delete it or run `perusal-cli keys reset`.
- **👍 toggle:** the 👍 button on a thread card is highlighted when you already liked that comment and then removes your reaction; otherwise it adds one.

## Signing in from the command line

`perusal-cli auth login HOST --token-stdin` (token piped in), `--from-cli` / `auth import` (gh and glab logins) or `--device` save a token in the same place the app uses, so both are signed in. `auth status` shows hosts, users, token source and scopes; `auth logout HOST` removes the token; `auth token-page HOST` prints where to create one (GitHub `repo`, GitLab `api`). `host add HOST --kind github|gitlab` adds a self-hosted host (private CA: `PERUSAL_CA_FILE`). `doctor` checks the environment and `doctor --fix` repairs what is safe. Exit status 4 means sign in first.

### The desktop app, disk space, completions and the walk

`gui open [TARGET]` shows a review in the desktop app (the running one, else a new one), `gui refresh` makes a running app re-read the database after changes made on the command line (it does not move the pinned head), and `gui register` makes `perusal://` links open the app (Linux). `PERUSAL_GUI` names the app program when it is not next to `perusal-cli` or on `PATH`. `cache list|path|prune` shows and removes the clones and agent snapshots no saved review uses; `db path|stats|vacuum` inspects and compacts the database (not while the app runs). `completions bash|zsh|fish|powershell|elvish` prints a shell completion script. `walk` is an interactive walk through the batches in the terminal for people (Enter next, `b` back, `v` viewed, `c` comment, `q` quit); it keeps the same position as `batch next`. See `perusal-cli guide admin` and `guide files`.

### Reviewing a pull or merge request from the command line

A merged request shows the changes it merged. Files over 1 MB count as noisy. `perusal-cli review open <URL>` opens a request (once, with network and a signed-in host); `files`, `batch`, `viewed`, `diff` and the rest then work on it offline, and the desktop app shows the same review. The review stays pinned to the head it was opened at: `review check` says whether the host has new commits, was force-pushed, merged or closed, and `review update` moves the pin (drafts follow their lines, viewed marks stay on files that did not change; `--dry-run` shows what would happen first). `mr list` lists what waits for you, `mr show`, `mr find`, `mr url` and `mr open` look at one request, and `mr request-review` asks people to review it. See `perusal-cli guide reviews`.

### Discussion on the host from the command line

`thread list` and `thread show <ID>` (with the code around the line) read the conversation on the request. `thread reply`, `resolve`, `unresolve`, `react`, `unreact`, `edit` and `delete` answer it, and `comment publish <ID>` posts one local draft as a single comment. All of these are public at once, not part of the pending review: they ask on a terminal, need `--yes` without one (exit status 7), and `--dry-run` shows what would be posted and as whom. You can edit and delete only your own comments. `comment relocate <ID> --lines A-B` gives a draft that lost its place a new one. See `perusal-cli guide threads`.
