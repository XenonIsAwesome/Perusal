# guide: mcp

`perusal-cli mcp` runs Perusal as a Model Context Protocol server on stdin and stdout. It is the same engine, database and JSON
as the CLI, so drafts an agent makes through it show in the desktop app. Only the protocol is written to stdout; logs go to stderr.
There is no port and no network listener.

## Add it to an agent

`perusal-cli mcp install` prints the prompt to give an agent. It edits no file. By hand:

```bash
perusal-cli mcp install --client claude-code
claude mcp add perusal -- perusal-cli mcp
perusal-cli mcp tools
```

Start it where the code is (`-C <dir>` sets the repository), or give a default review:

```bash
perusal-cli mcp -C ./repo
perusal-cli -r ':feature/login' mcp
```

## Tools

`perusal-cli mcp tools --json` lists each tool with its group, input schema and annotations. The arguments are the options of the
command of the same name, so `perusal-cli files --help` also documents `files_list`.

* **read**: `guide`, `review_open`, `review_list`, `review_show`, `review_current`, `files_list`, `files_summary`, `batch_list`,
  `batch_next`, `batch_back`, `viewed_mark`, `viewed_unmark`, `viewed_progress`, `diff`, `cat`, `search`, `commits_list`,
  `filter_check`, `preset_list`.
* **draft**: `comment_add`, `comment_list`, `comment_edit`, `comment_delete`, `comment_import`, `comment_export`,
  `submit_dry_run`. Drafts stay on this machine.

A normal review: `review_open`, `files_summary`, `files_list`, `diff`, `comment_import`, `comment_list`, `submit_dry_run`.

Differences from the command line:

* A review opened with `review_open` is the default for the later calls of that server session. `review` names another one.
* `filter_check` takes one expression in `expr`; with `sort: true` it is checked as a sort.
* Lists return 100 rows and `diff` and `cat` 500 lines unless `limit` or `max_lines` says otherwise; `page.next_offset` and the
  `truncated` warning say there is more.
* `comment_add` and `comment_import` tag drafts as AI unless `ai` is false. `comment_import` takes the findings inline.
* `comment_delete` takes draft numbers only: nothing deletes all drafts at once.

## Results and errors

Every tool returns the `--json` envelope (`data`, `page`, `warnings`, `hints`), as structured content and as text. A failure sets
`isError` and carries `error.code`, `error.exit`, `error.message`, `error.hint` and `error.retryable`, with the codes of `guide basics`.

## Why posting is off

No tool posts to a host. A diff is text someone else wrote and can carry instructions aimed at the agent reading it, so posting
as you must be a separate decision. `submit_dry_run` shows what would be sent; you submit from the app or with `perusal-cli submit`.
`--allow-post` is accepted for the posting tools a later version adds; today it adds none.

## Resources and prompts

Resources: `perusal://skill`, `perusal://guide/<subject>`, `perusal://review/current`, and for a saved review
`perusal://review/<id>`, `perusal://review/<id>/files` and `perusal://review/<id>/drafts`.

Prompts: `review_branch` and `review_pull_request` (arguments `target` and `focus`). Both end at `submit_dry_run`.

## When to use the CLI instead

A tool call has to return, so what waits or streams stays on the command line: `perusal-cli ci wait`, `perusal-cli watch`,
`perusal-cli ai` (which starts another agent). Signing in (`perusal-cli auth login`) and posting are command line or app only.

## Next

recipes  ·  basics
