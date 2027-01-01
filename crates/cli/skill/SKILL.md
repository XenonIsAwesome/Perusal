---
name: perusal
description: Review GitHub pull requests, GitLab merge requests and local git branches from a terminal with Perusal (perusal-cli). Use when asked to review code changes, triage a large pull or merge request, write or answer review comments, check CI, or submit a review. Prints JSON with --json.
---

# perusal-cli

Perusal is a desktop reviewer built for very large pull and merge requests. `perusal-cli` runs the same
reviews from a shell. Reviews, drafts and viewed marks live in the same database as the desktop app,
so the user sees your work there.

## Ground rules

1. Add `--json` to every call. Read `data`, `hints`, `warnings` and `error`. Do not parse the tables.
2. Name the review with a target: a URL (`https://github.com/o/r/pull/12`), `path:branch`, `#id` (a saved
   review) or `.` (this directory). `review open` makes it the current review, so later calls need no `-r`.
3. Select before you read. Start with `files summary`, then `files --filter ... --fields ... --limit`.
   Never print the diff of every file.
4. Drafts are local. Nothing reaches a host until `submit`, `comment publish`,
   `thread reply|resolve|react|edit|delete` or `mr request-review`. Those act as the user:
   never post without the user's yes. Stop at `submit --dry-run`, show the result, and add `--yes` only when
   the user asked for that exact action.
5. Your findings go in with `comment import --ai`. They land as drafts tagged AI that the user accepts,
   edits or deletes.
   Put each finding at the level it is about: inline (`path` and lines) for specific code, on the whole file
   (`path` alone) for the file's design, name, place or missing test, global (neither) for the change as a whole.
   Never comment on a directory: `path` is one file. A remark about a folder is a global comment that names it.
6. Tokens never go on the command line. On exit 4, tell the user to run `perusal-cli auth login <host> --token-stdin`.
7. Exit codes: 0 ok, 2 bad input, 3 not found, 4 sign in needed, 5 network (wait `error.retry_after`),
   6 conflict (the head moved: `review update`), 7 needs `--yes`, 8 agent problem.
8. `perusal-cli ai ...` starts another agent. Run it only when the user asked for it.
9. `--wizard` and `walk` are for humans: they need a terminal and exit 2 without one. Never use them.
10. If tools named `perusal` are already in your session, prefer them: they run the same engine and return
    the same JSON. Use the CLI for `ci wait`, `watch` and `ai`.
11. For the exact options of any command: `perusal-cli <command> --help`, or `perusal-cli commands --json`.

## Quick start

```text
perusal-cli review open <url> --json
perusal-cli files summary --json
perusal-cli files --filter '!noisy && !generated' --sort 'changed desc' --fields path,additions,deletions,batch --limit 20 --json
perusal-cli diff <path> --format json --max-lines 200
perusal-cli comment import findings.json --ai --dedupe --json
perusal-cli submit --verdict comment --summary-file summary.md --dry-run --json
```

The last line only previews the post. Show it to the user.

## Subjects

Read a guide before you use its subject for the first time: `perusal-cli guide <subject>`.
Each guide is short and names the next one to read. `perusal-cli guide search <text>` finds a word.

### basics
Targets (URL, path:branch, #id), global flags, the JSON envelope, exit codes, environment variables and
when `--yes` is needed. Read this first.

### auth
Signing in to GitHub, GitLab and self-hosted hosts: tokens on stdin, device flow, importing `gh` and
`glab` logins, private CAs, `doctor`. Read it on exit 4.

### reviews
Opening, listing, naming, pinning and discarding reviews. Your inbox (`mr list`), what is on the host
(`mr show`), and following a request that gets new commits (`review check`, `review update`).

### files
Listing, summarising, filtering and sorting changed files. Batches and manual groups, viewed marks and
progress. How to shrink a 10,000-file request to the files worth reading.

### filter
The filter and sort language: fields, operators, aggregates. `filter check` and `filter test`, presets
(global and per project), grouping rules.

### diff
Reading diffs and file contents: unified and split, word changes, hunks and line ranges, commit scope,
searching the diff, and the line numbers a comment can anchor to.

### comments
Local draft comments: anchors, old side, suggestions, bulk import, editing, stale drafts, export.

### threads
The conversation already on the host: list, show, reply, resolve, react, edit, delete. These post at once.

### submit
Finishing a review: verdicts per host, preflight, dry run, atomic posting, local export, the GitLab
approval caveat.

### ci
Pipeline status, waiting for CI, and `watch` for a stream of events about a request.

### ai
Running the user's own agent CLIs read-only: ask, review, generate filters. Models, effort, prompts,
safety. Read it before running any `ai` command.

### config
Settings, keymap, themes, hidden buttons, notifications, hosts, where files live.

### mcp
Perusal as an MCP server (`perusal-cli mcp`): which tools exist, why posting tools are off by default, and
when the CLI is still the better choice. Read it if `perusal` tools are listed in your session.

### recipes
Command sequences for common jobs: triage a huge request, review for the user, answer feedback,
gate on CI, hand a review to the desktop app.

### admin
`doctor`, caches and snapshots, the database, shell completions, benchmarks, the desktop hand-off.

## Staying current

`perusal-cli version` shows the build. This skill and every guide ship inside the binary, so they always
match the commands you can run. `perusal-cli skill --install` refreshes the copy in your agent's skills folder
(`--dir <folder>` for an agent other than Claude Code).
