# guide: ci

Pipeline status, wait, watch events.

All three commands ask the host about a pull or merge request: a URL, `github.com/o/r#5`, `git.acme.dev/g/p!7`, a saved review
(`#14`), or nothing for the current review. They change nothing on the host and need the network (exit 5 with `--offline`).

## One look

    perusal-cli ci status
    perusal-cli ci status github.com/o/r#5 --json

`data` has `state`, `finished`, `head` (the commit the checks ran on, the request's newest), `ci_url`, and `jobs`
(`name`, `state`, `detail` = the host's own word, `group`, `url`). The exit code is 0 whatever the state.

States: `none`, `pending`, `running`, `success`, `failed`, `canceled`.

* GitHub: check runs and commit statuses together. A failure wins, then anything running or waiting, then a cancellation.
  `timed_out`, `action_required` and `startup_failure` are failures, `stale` is canceled. Skipped checks are listed with
  state `none` and do not count against success. `group` is `check` or `status`.
* GitLab: the state of the head pipeline. `manual` (blocked on a job someone has to start) and `skipped` pipelines count as
  `canceled`. `group` is the stage. A pipeline still belonging to the previous head counts as `none`.

`finished` is false while anything is running or waiting, also when `state` already is `failed`. If the token may not read
check runs or commit statuses, `unreadable` names them and a `ci_incomplete` warning is printed.

## Wait: the script gate

    perusal-cli ci wait
    perusal-cli ci wait github.com/o/r#5 --timeout 20m --interval 30
    perusal-cli ci wait --jsonl

Blocks until everything has finished. Progress goes to stderr, so stdout stays clean. A push during the wait is followed: the
newest head is what counts. No checks at all is not success (right after a push the host has none yet): it keeps waiting.
Success is confirmed by a second look up to 10s later, because a host can add checks after the first ones pass. A check the host
creates later than that is not waited for.

Exit codes: `0` success · `10` `ci_failed` (failed or canceled) · `11` `timeout` (default 60m) · `4` not signed in, or the
checks passed but the token could not read all of them · `5` offline, or rate limited (`error.retry_after` in seconds).

With `--json` a failure carries the status in `error.item`. With `--jsonl` there is one `ci_state` line per change and a final
`ci_finished` line.

## Watch: one event per change

    perusal-cli watch
    perusal-cli watch --jsonl --until ci_failed
    perusal-cli watch github.com/o/r#5 --once --jsonl
    perusal-cli watch --until new_commits --interval 60

Events: `merged`, `closed`, `reopened`, `new_commits`, `force_pushed`, `ci_changed`, `ci_failed`, `new_thread`,
`thread_reply`, `thread_resolved`. A JSON line is `{"event", "url", "at", "detail"}`; `detail` carries the old and new head,
`from`/`to` for `ci_changed`, `failed_jobs`, or the thread, comment, author and body. Your own comments are events too: check
`detail.author`.

* The interval is `--interval`, else `PERUSAL_POLL_SECS`, else 30 seconds.
* `--until EVENT` exits after the poll that saw it: `0`, or `10` for `ci_failed` (a canceled run counts). It reacts to changes,
  not to the current state: for "is CI green now" use `ci wait` or `ci status`.
* `--once` polls once and exits.
* What was last seen is saved per request, so the next watch (also `--once`) reports what happened while none was running. The
  first watch of a request only records the starting point and prints nothing.
* A rate limit ends the watch with exit 5 and `retry_after`; a short loss of the network is retried.

### Desktop notifications

`watch` also sends a desktop notification (`notify-send` on Linux, `osascript` on macOS) for the events that are switched on in
`perusal-cli notify`, the same switches the app uses. `notify set all off` silences it, and `--dry-run` sends nothing.

* `ci_passed` and `ci_failed` cover a finished run; a canceled one counts as failed.
* A run that starts or restarts (`ci_changed` to `pending` or `running`) notifies while either of those two is on.
* `merged`, `closed`, `reopened`, `new_commits` and `force_push` cover the other events. Thread events never notify.

If a notification cannot be sent, the watch says so once (warning `notification_failed`) and carries on. A job started by cron
usually has no `DBUS_SESSION_BUS_ADDRESS`, which `notify-send` needs; `notify test` shows whether it works there.

## As an agent loop trigger

    perusal-cli watch --until thread_reply --jsonl
    perusal-cli watch --once --jsonl

Run one of these, act on the lines it printed, and start it again: nothing that happens in between is lost. `--until` waits
for that one event: a force-push is `force_pushed`, not `new_commits`, so to follow the head run `--once` on your own interval
and react to either. After a push of
your own, gate on the result:

    perusal-cli ci wait --timeout 30m && perusal-cli review check

## Next

threads  ·  reviews
