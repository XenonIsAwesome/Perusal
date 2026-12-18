# perusal-cli ticket workflow

Read this file before you start any `perusal-cli` ticket. It is the single set of rules every session follows, because many sessions work in parallel and the owner does QA once, on the integration branch.

## Scope

- This applies only to `perusal-cli` tickets: IDs like `A1`, `A2`, `B1`–`B8`, `C1`–`C5`, `D1`–`D3`, `E1`, `E2`, plus "fix" tickets opened by the orchestrator.
- Other work (desktop UI, releases, anything outside a ticket) keeps using the normal rules in `CLAUDE.md`.

## Branches

- Integration branch: `feat/perusal-cli`. It is protected. The owner merges it into `main` by hand at the very end. Never push to it, never open a PR against `main`.
- Cut your branch from the latest `origin/feat/perusal-cli` (run `git fetch origin` first).
- Name it `cli/<ID>-<slug>` (for example `cli/B3-files-command`). Fix tickets use `fix/<ID>-<slug>`.
- The PR base is always `feat/perusal-cli`.

## Sync with the integration branch

- Merge, never rebase: `git fetch origin && git merge --no-edit origin/feat/perusal-cli`.
- Do it at the start of the work, before every push, and again right before you open the PR. Another session may have merged a fix you need.
- Never force-push (not even `--force-with-lease`). If a push is rejected, fetch and merge, then push again.

## Stay in your ticket's area

- Other tickets run in parallel. Do not touch files owned by another running ticket.
- If you find a bug in code that belongs to another ticket, do NOT fix it in your branch. Record it under "Bugs found elsewhere" in the PR description and in your final message: file, symptom, how to reproduce. The orchestrator opens a fix ticket from that.
- Work around such a bug only if it blocks you, keep the workaround minimal, and say so in the PR (under "Deviations from the ticket").

## Bug-fix tickets

- Write a test that fails before the fix and passes after it. Commit the failing test first when practical, and state in the PR which command shows it failing on the old code.

## Hot files

These files are edited by many tickets: the command registration list, `Cargo.lock`, the guide index, and the docs-parse tests.

- On a merge conflict in them, keep both sides (every ticket's additions stay). For `Cargo.lock`, resolve the manifests first, then let cargo regenerate the lock file.
- After resolving, re-run the full test suite (`cargo test --workspace`) before you commit the merge.

## Before you open the PR

All three must pass, from a tree that has just merged the latest `origin/feat/perusal-cli`:

```bash
cargo fmt --all
cargo clippy --workspace -- -D warnings
cargo test --workspace
```

Then start a verification sub-agent. Give it only the ticket's "Done when" list and your branch diff against `origin/feat/perusal-cli`. It must report only important gaps (missing or differently implemented items). Fix them and run it again, repeating until it reports none.

Update `DECISIONS.md`, `docs/PROGRESS.md` and `docs/USER.md` when behaviour changes, as `CLAUDE.md` says.

## Pull request

Open the PR with base `feat/perusal-cli`. The description has exactly these sections:

1. **Summary**: what the ticket delivers.
2. **What was tested**: the exact commands you ran and their results.
3. **QA checklist**: copied from the ticket. Mark each item with how you checked it, or "needs human".
4. **Bugs found elsewhere**: file, symptom, how to reproduce (or "none").
5. **Deviations from the ticket**: anything you did differently, including workarounds (or "none").

Do not merge your own PR. The orchestrator merges it (squash, one commit per ticket) once CI is green.

## When you are blocked

- If you are completely blocked, stop and put one precise question in your final message.
- Do not guess on anything destructive or irreversible (deleting data, rewriting history, changing protected branches, touching a user's real database).
- Real GitHub/GitLab hosts are unreachable from the sandbox; use the mock servers and fixtures (see `CLAUDE.md`).
