"""WF-11: threads on the host. Reading and dry runs on corpus request #2; everything that posts goes to a disposable
request the test makes (and removes)."""

import os
import re
import time

from harness.context import workflow


def threads(ctx, *args):
    return ctx.cli_json("thread", "list", "--state", "all", *args)


def bodies(thread):
    return [c["body"] for c in thread["comments"]]


@workflow("WF-11", forge=True)
def threads_on_the_host(ctx):
    """Steps 1 to 4 and 6; step 5 (a GitLab merge request) is the whole test run with --forge gitlab."""
    ctx.record(1, "review open", "review", "open", ctx.url(2), timeout=300)
    ctx.record(1, "all threads", "thread", "list", "--state", "all", expect=[r"(?i)resolved|bot"])
    ctx.record(1, "unresolved", "thread", "list", "--unresolved")
    ctx.record(1, "files with unresolved", "files", "--filter", "unresolved > 0", expect=[r"rates\.py"])
    listed = threads(ctx)
    # GitHub tells and changes a thread's resolved state through GraphQL only; some proxies refuse it
    resolvable = ctx.forge.resolves_threads()
    if resolvable:
        ctx.check(any(t["resolved"] for t in listed), "no resolved thread is marked")
    else:
        ctx.note(1, "resolved state", "GitHub's GraphQL API is refused here, so no thread is shown as resolved")

    first = next(t for t in listed if not t["resolved"] and not t["general"])["id"]
    before = threads(ctx)
    ctx.record(2, "reply dry run", "thread", "reply", first, "Thanks.", "--dry-run", expect=[r"(?i)dry run|would"])
    ctx.record(2, "resolve dry run", "thread", "resolve", first, "--dry-run",
               expect_exit=0 if resolvable else 6)
    ctx.record(2, "react dry run", "thread", "react", first, "--emoji", "rocket", "--dry-run")
    ctx.check(threads(ctx) == before, "a dry run changed the threads")
    ctx.shell(4, "reply without yes", f"perusal-cli thread reply {first} 'Thanks.' < /dev/null", expect_exit=7,
              expect=[r"--yes"])
    ctx.check(threads(ctx) == before, "a refused reply was posted")
    me = ctx.cli_json("mr", "show", ctx.url(2))["me"]
    bot = next((t for t in listed for c in t["comments"][:1] if c["author"] != me and not t["general"]), None)
    if bot:
        theirs = ["--comment", str(bot["comments"][0]["id"]), "--dry-run"]
        ctx.record(2, "edit a bot comment", "thread", "edit", bot["id"], "Edited.", *theirs, expect_exit=(2, 6))
        ctx.record(2, "delete a bot comment", "thread", "delete", bot["id"], *theirs, expect_exit=(2, 6))
    else:
        ctx.note(2, "bot comment", "the second reviewer of this project is the same account, so no comment is "
                 "someone else's")

    # an unchanged line, a relocated draft and a renamed file: drafts and dry runs only, so nothing is posted
    two = ["--review", ctx.url(2)]
    rates = "services/ingest/rates.py"
    ctx.record(3, "draft on an unchanged line", "comment", "add", *two, "--path", rates, "--line", "1",
               "An unchanged line.")
    draft = str(ctx.cli_json("comment", "list", *two)[-1]["id"])
    ctx.record(3, "publish unchanged dry run", "comment", "publish", *two, draft, "--dry-run", expect_exit=(0, 2))
    ctx.record(3, "relocate", "comment", "relocate", *two, draft, "--line", "13")
    ctx.record(3, "drop it", "comment", "delete", *two, draft, "--yes")
    ctx.record(3, "review open renames", "review", "open", ctx.url(4), timeout=300)
    renamed = next(f["path"] for f in ctx.cli_json("files", "--all")
                   if f["status"] == "renamed" and f["additions"] and not f["binary"])
    hunk = re.search(r"^@@ [^+]*\+(\d+)", ctx.cli("diff", renamed), re.M)
    ctx.record(3, "draft on a renamed file", "comment", "add", "--path", renamed, "--line", hunk.group(1), "In a renamed file.")
    draft = str(ctx.cli_json("comment", "list")[-1]["id"])
    ctx.record(3, "publish renamed dry run", "comment", "publish", draft, "--dry-run")
    ctx.record(3, "drop the renamed draft", "comment", "delete", draft, "--yes")

    # posting, on a request made for this test, which also renames a file
    made = ctx.disposable()
    push = os.path.join(ctx.sandbox, "push")
    made.rename(ctx.env, push)
    ctx.record(3, "review open disposable", "review", "open", made.url, timeout=300)
    moved = next(f for f in ctx.cli_json("files", "--all") if f["status"] == "renamed")
    path, old_path = moved["path"], moved["old_path"]
    rows = ctx.cli_json("diff", path)["files"][0]["rows"]
    changed = next(r["new_no"] for r in rows if r.get("new_no") and not r.get("old_no"))
    unchanged = next(r["new_no"] for r in rows if r.get("new_no") and r.get("old_no") and r["new_no"] > changed - 3)
    mark = f"qa {int(time.time())}"
    for label, line, body in (("renamed file", changed, f"Published by itself ({mark})."),
                              ("unchanged line", unchanged, f"On an unchanged line ({mark}).")):
        ctx.record(3, f"draft on the {label}", "comment", "add", "--path", path, "--line", str(line), body)
        draft = str(ctx.cli_json("comment", "list")[-1]["id"])
        ctx.record(3, f"publish dry run, {label}", "comment", "publish", draft, "--dry-run",
                   expect=[rf":{line} \(new side\)"])
        ctx.record(3, f"publish, {label}", "comment", "publish", draft, "--yes", timeout=300)
    thread = next(t for t in threads(ctx) if f"Published by itself ({mark})" in t["comments"][0]["body"])["id"]

    # a draft the request moves away from under
    ctx.record(3, "draft that will go stale", "comment", "add", "--path", path, "--line", str(changed),
               f"Goes stale ({mark}).")
    draft = str(ctx.cli_json("comment", "list")[-1]["id"])
    made.change_line(ctx.env, push, path, changed)
    ctx.record(3, "review update", "review", "update", timeout=300)
    ctx.check(ctx.cli_json("comment", "list")[-1]["stale"], "the draft on the changed line is not stale")
    ctx.record(3, "relocate the stale draft", "comment", "relocate", draft, "--line", str(changed))
    ctx.check(not ctx.cli_json("comment", "list")[-1]["stale"], "relocating left the draft stale")
    ctx.record(3, "drop it", "comment", "delete", draft, "--yes")

    # step 4: a person at a terminal is asked; "no" posts nothing
    ctx.record(4, "prompt answered no", "thread", "reply", thread, f"Not posted ({mark}).", expect_exit=7,
               expect=[r"\[y/N\]"], inputs=[(r"\[y/N\]", "n\r")], timeout=60)
    ctx.check(not any("Not posted" in b for t in threads(ctx) for b in bodies(t)), "a `no` still posted")
    ctx.record(4, "prompt answered yes", "thread", "reply", thread, f"Answered at the prompt ({mark}).",
               expect=[r"\[y/N\]"], inputs=[(r"\[y/N\]", "y\r")], timeout=120)
    later = str(ctx.cli_json("comment", "list")[-1]["id"]) if ctx.cli_json("comment", "list") else None
    ctx.check(later is None, "a draft is left over")
    ctx.record(4, "draft to publish", "comment", "add", "--path", path, "--line", str(changed), f"Unsent ({mark}).")
    draft = str(ctx.cli_json("comment", "list")[-1]["id"])
    # every posting command with no terminal and no --yes
    for name, command in (("publish", f"comment publish {draft}"), ("reply", f"thread reply {thread} x"),
                          ("resolve", f"thread resolve {thread}"), ("unresolve", f"thread unresolve {thread}"),
                          ("react", f"thread react {thread} --emoji rocket"),
                          ("unreact", f"thread unreact {thread} --emoji rocket"),
                          ("edit", f"thread edit {thread} x"), ("delete", f"thread delete {thread}")):
        if not resolvable and name in ("resolve", "unresolve"):
            continue
        before = threads(ctx)
        ctx.shell(4, f"{name} with no terminal", f"perusal-cli {command} < /dev/null", expect_exit=7,
                  expect=[r"--yes"])
        ctx.check(threads(ctx) == before, f"{name} without a yes changed the threads")
    ctx.cli("comment", "delete", draft, "--yes")

    for label, args in (("resolve", ["thread", "resolve", thread]), ("unresolve", ["thread", "unresolve", thread]),
                        ("react", ["thread", "react", thread, "--emoji", "rocket"]),
                        ("unreact", ["thread", "unreact", thread, "--emoji", "rocket"]),
                        ("edit", ["thread", "edit", thread, f"Edited ({mark})."]),
                        ("delete", ["thread", "delete", thread])):
        if not resolvable and label in ("resolve", "unresolve"):
            ctx.note(3, label, "GitHub's GraphQL API is refused here, so a thread cannot be resolved")
            continue
        ctx.record(3, f"{label} without yes", *args, expect_exit=7, inputs=[(r"\[y/N\]", "n\r")], timeout=60)
        ctx.record(3, label, *args, "--yes", timeout=120)

    # step 6: a comment on a whole file is listed by its path
    if ctx.has_web():
        ctx.web(6, "comment icon in the file header", "comment-file", made.url, path,
                f"About the whole file ({mark}).")
    else:
        made.file_comment(path, old_path, f"About the whole file ({mark}).")
    ctx.record(6, "thread list", "thread", "list", "--state", "all", expect=[re.escape(path)])
    whole = next(t for t in threads(ctx) if any(f"About the whole file ({mark})" in b for b in bodies(t)))
    shown = ctx.record(6, "the file thread", "thread", "show", whole["id"], expect=[re.escape(path)])
    ctx.check(whole["path"] == path and "outdated" not in shown.lower(), f"not listed by its path: {whole}")
