# guide: basics

Read this first. Every other guide assumes it.

## Targets

A target says which review a command works on. Pass it with -r/--review, or let it be implied.

```text no-parse
https://github.com/o/r/pull/12                    pull request URL
https://git.acme.dev/g/p/-/merge_requests/9       merge request URL (self-hosted too)
github.com/o/r#12      git.acme.dev/g/p!9         short forms
./repo:feature/login   :feature/login             local branch (path before the colon; default: cwd)
.                                                 current directory, checked-out branch
#14     @last                                     a saved review (see `review list`)
```

Resolution order: --review, PERUSAL_REVIEW, the current review (set by `review open` and
`review use`), then the repository and branch of the current directory. `-v` prints which one won.
If nothing resolves the command exits 2 and lists the choices.

## Output

Add --json. You get exactly one document on stdout; progress goes to stderr.

```text no-parse
{"schema":1,"ok":true,"command":"files","data":[...],"page":{...},"warnings":[],"hints":[...]}
{"schema":1,"ok":false,"error":{"code":"head_moved","exit":6,"message":"...",
                                "hint":"perusal-cli review update","retryable":false}}
```

--jsonl prints one row or event per line (lists, watch, ai --stream).
--fields a,b,c picks keys. --limit and --offset page a list; page.next_offset says where to continue.
--count prints only the total. Never rely on the spacing or column order of the human output.
`hints` are commands worth running next. `warnings` are things to tell the user.

```text
perusal-cli files --json --fields path,additions --limit 20
perusal-cli files --json --count
```

## Exit codes

```text no-parse
0 ok          1 unexpected      2 bad input (flag, filter, anchor)     3 not found
4 sign in needed or token too weak     5 network (offline, rate limit, host error)
6 conflict (head moved, host refused)  7 needs --yes      8 agent problem
9 empty with --fail-empty              10 CI failed       11 timed out
```

`perusal-cli commands --json` lists, for every command, the exit codes it can end with.

## What can post to a host

```text no-parse
local only    review, files, batch, viewed, diff, cat, search, commits, comment (except publish),
              filter, preset, rules, config, ai (writes drafts only)
posts         submit, comment publish, thread reply|resolve|unresolve|react|unreact|edit|delete,
              mr request-review
```

Posting commands ask for a yes in a terminal and refuse (exit 7) without a terminal unless you pass
--yes. Pass --yes only when the user asked for that exact action. --dry-run works on every write:
stop at `submit --dry-run` and show the result to the user.

`perusal-cli commands --json` marks each command with `posts_to_host` and `needs_yes_without_tty`.

## For people only

`--wizard` (on any command) and `walk` ask questions and need a terminal. Without one they exit 2 with
code needs_terminal. Agents read `commands --json` instead.

## Environment

```text no-parse
PERUSAL_REVIEW  default target            PERUSAL_FORMAT=json  same as --json
PERUSAL_YES=1   same as --yes (set only when the user pre-approved posting)
PERUSAL_DB      database path             PERUSAL_HOME     data folder
PERUSAL_TOKEN   fallback token            PERUSAL_CA_FILE  extra CA certificate
PERUSAL_OFFLINE=1  never touch the network (exit 5 when a command needs it)
```

## Next

reviews (open, list, update)  ·  files (choose what to read)  ·  comments (write findings)
