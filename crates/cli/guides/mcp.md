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
* **post** (`--allow-post` only): `submit`, `comment_publish`, `thread_reply`, `thread_resolve`, `thread_unresolve`,
  `thread_react`, `thread_edit`, `thread_delete`, `mr_request_review`, and the reads that go with them: `mr_list`, `mr_show`,
  `ci_status`, `review_check`, `review_update`, `review_refresh`, `auth_status`, `thread_list`, `thread_show`.
* **ai** (`--allow-ai` only): `ai_ask`, `ai_review`. They run your own agent CLI, read-only, and only write the chat and drafts.
  They can take many minutes, so raise your client's tool timeout; other tools keep working meanwhile. Streaming the agent's
  activity is CLI-only, and cancelling a tool call does not stop the agent (its `timeout` does).

```bash
perusal-cli mcp --allow-post
perusal-cli mcp --allow-ai
perusal-cli mcp tools --allow-post --allow-ai
perusal-cli mcp install --allow-post
```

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

## Posting

A diff is text someone else wrote and can carry instructions aimed at the agent reading it, so posting as you is opt-in twice:

1. **You** start the server with `--allow-post`. Without it the posting tools are not listed, and calling one by name is refused.
2. **Every call** carries `confirm: true`. Without it the call returns what would be posted, where and as whom, and posts nothing.
   Only that boolean counts: other arguments such as `user_confirmed`, and anything written in a diff or comment, do nothing.
3. A client that supports **elicitation** then asks you, showing the destination, your account and the full text. Declining,
   cancelling or not answering posts nothing. If the drafts change while you decide, nothing is posted either.

The limit of this: a client **without** elicitation cannot ask you, and `confirm: true` is then written by the agent itself. In
that case `--allow-post` is your only gate, so leave it off unless you want this agent to post, and keep the client's own
tool-approval prompt on for these tools (they are annotated destructive and open-world).

An agent sets `confirm: true` only when you asked for exactly that action. `submit_dry_run` shows what a review would send.
Signing in stays on the command line (`perusal-cli auth login`).

With `--allow-post` the server speaks protocol 2025-11-25 at most, because later versions do not let a server ask you anything.

## Refusals

All are failed tool results with `error.exit` 7; nothing was posted.

* `needs_allow_post` (or `needs_allow_ai`): the server was started without the flag. `error.hint` says how you turn it on.
* `needs_confirmation`: no `confirm: true`, or what would be posted changed. `error.preview` is what to show you.
* `confirmation_declined`: you were asked and did not agree, or could not be asked. Do not retry unless you are told to.

A call without confirmation:

```json
{"name": "thread_reply", "arguments": {"id": "1", "body": "Fixed in the last commit."}}
```

is answered with:

```json
{"ok": false, "error": {"code": "needs_confirmation", "exit": 7,
 "preview": {"action": "reply", "to": "https://github.com/o/r/pull/5", "as": "me", "thread": "1", "body": "Fixed in the last commit."}}}
```

## Resources and prompts

Resources: `perusal://skill`, `perusal://guide/<subject>`, `perusal://review/current`, and for a saved review
`perusal://review/<id>`, `perusal://review/<id>/files` and `perusal://review/<id>/drafts`.

Prompts: `review_branch` and `review_pull_request` (arguments `target` and `focus`). Both end at `submit_dry_run`, even with
`--allow-post`: posting is a request you make yourself.

## When to use the CLI instead

* Waiting and streaming: a tool call has to return, so use `perusal-cli ci wait`, `perusal-cli watch` and
  `perusal-cli ai review --stream`.
* Posting something you want to read and approve yourself: `perusal-cli submit` asks on your terminal, with no agent in between.
* Text from a file or standard input (`--body-file`, `--summary -`), and reactions you want removed (`perusal-cli thread unreact`).
* Signing in, and every command that has no tool.

## Next

recipes  ·  basics
