# Desktop regression checklist

**DRAFT: owner to edit.** Derived from `README.md`, `docs/USER.md` and the code. These are the existing desktop features that must keep working while `perusal-cli` grows. The whole list should take a human under 5 minutes. Run it with `scripts/qa-build.sh` so your real database stays safe.

Tip: for a remote review without a real host, point `PERUSAL_API_BASE` / `PERUSAL_GIT_BASE` at a mock host (see `docs/USER.md`, "Testing against a mock host").

## Start and open

- [ ] `perusal` with no arguments shows Home (recent reviews, local, URL, browse remote, my reviews).
- [ ] `perusal /path/to/repo branch` opens a local review straight away; `--base <ref>` changes the base.
- [ ] A pull/merge request URL pasted on Home opens a review tab; Enter opens, Tab/Shift+Tab move fields.
- [ ] Several reviews stay open as tabs; middle-click closes one; Esc returns Home.
- [ ] Search on Home filters Recent reviews and My reviews.

## Files, filter and sort

- [ ] Files panel switches between List and Tree (`t`); folders collapse and show viewed/total.
- [ ] `/` filter (for example `lines > 100`) narrows the files, with autocomplete and a clear error on bad input.
- [ ] A multi-key sort changes the order; Next/Previous (`n`/`p`) follow the filter and sort.
- [ ] A preset saves, reloads and applies (global and per project).
- [ ] Noisy files (lockfile, minified) are collapsed with a one-click expand.
- [ ] `Ctrl+Shift+P` go-to-file jumps to the right batch.

## Diff and batches

- [ ] Unified and split modes both render; markdown files toggle source/rendered.
- [ ] `v` (eye checkbox) marks viewed and moves the progress bar; Next does not mark viewed by itself.
- [ ] Ctrl/Shift-click groups files manually; `Enter` goes to the next batch and `Backspace` back.
- [ ] Syntax highlighting and the whitespace-ignore setting work.

## Comments

- [ ] Select lines, Comment adds an inline draft; edit and delete it; Write/Preview and a suggestion block render.
- [ ] A global comment from the Overview/bottom bar is saved as a draft.
- [ ] Reply, Resolve and 👍 on an existing thread (mock host) work immediately.
- [ ] Close and reopen the review: drafts and viewed marks are still there.
- [ ] Quit with drafts asks Submit / Keep for later / Discard; Finish review submits (mock host).

## Git graph and CI

- [ ] The commit graph lists the commits; clicking one scopes files and diff, Shift+click a second makes a range, `x` clears.
- [ ] The CI icon shows running (breathing) or done (check/cross) and opens the pipeline in the browser.
- [ ] Refresh (circular arrow, `R`/`F5`) and the "Move to latest" banner keep drafts where lines survive.

## AI

- [ ] Ask AI on a selection streams activity with a Stop button and saves the chat (needs an agent CLI, or "needs human").
- [ ] An AI review lands as AI-tagged drafts that can be accepted, edited or discarded.

## Hosts and settings

- [ ] Settings opens, tabs switch, Done closes; changes (theme, fonts, zoom `Ctrl +/-/0`) apply live and persist after restart.
- [ ] Hosts: adding a GitHub/GitLab host with a token works and the token file is mode 0600 (or the keychain).
- [ ] Settings > Keyboard rebinding takes effect; `?` lists shortcuts and `Ctrl+P` opens the palette.
- [ ] First run (fresh `PERUSAL_HOME`) shows onboarding.

## How to add a check when a bug is found

1. Fix the bug with an automated test first (headless crate when possible, see `CLAUDE.md`).
2. If a human still has to see it (GUI behaviour), add one line to the matching section above, written as an action plus the expected result.
3. Keep it to one line and keep the whole list under 5 minutes: merge or drop a weaker check when you add one.
4. Mention the new line in the PR that fixes the bug.
