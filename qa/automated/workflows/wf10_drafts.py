"""WF-10: draft comments: add every kind, edit, delete, export, import."""

import os
import re
import time

from harness.context import workflow


def drafts(ctx):
    return ctx.cli_json("comment", "list")


@workflow("WF-10", forge=True)
def draft_comments(ctx):
    """Steps 1 to 6."""
    ctx.record(1, "review open", "review", "open", ctx.url(3), timeout=300)
    ctx.record(1, "comment on removed line", "comment", "add", "--path", "web/src/format.js", "--line", "5", "--old",
               "On a removed line.")
    ctx.record(1, "general comment", "comment", "add", "General note.")
    ctx.record(1, "list", "comment", "list", expect=[r"On a removed line", r"General note"])
    ctx.record(1, "export json", "comment", "export", "--format", "json", expect=[r"web/src/format\.js"])
    ctx.record(1, "export md", "comment", "export", "--out", "drafts.md")
    with open(ctx.path("drafts.md")) as handle:
        markdown = handle.read()
    ctx.check("On a removed line." in markdown and "web/src/format.js:5" in markdown, markdown)

    # step 2: a range with a suggestion, renamed and deleted files, a rendered Markdown block
    kept = next(f for f in ctx.cli_json("files", "--all") if f["status"] == "modified" and f["additions"] > 1)
    rows = ctx.cli_json("diff", kept["path"])["files"][0]["rows"]
    lines = [r["new_no"] for r in rows if r.get("commentable") and r.get("new_no")][:2]
    ctx.record(2, "range with suggestion", "comment", "add", "--path", kept["path"], "--lines",
               f"{lines[0]}-{lines[1]}", "--suggest", "replacement", "Suggested change.")
    ctx.record(2, "review open renames", "review", "open", ctx.url(4), timeout=300)
    renamed = next(f for f in ctx.cli_json("files", "--all") if f["status"] == "renamed" and f["additions"])
    ctx.record(2, "comment on renamed file", "comment", "add", "--path", renamed["path"], "--line", "1",
               "On a renamed file.")
    ctx.record(2, "review open removed code", "review", "open", ctx.url(3), timeout=300)
    deleted = next(f for f in ctx.cli_json("files", "--all") if f["status"] in ("deleted", "removed"))
    ctx.record(2, "comment on deleted file", "comment", "add", "--path", deleted["path"], "--line", "1", "--old",
               "On a deleted file.")
    ctx.record(2, "review open markdown", "review", "open", ctx.url(23), timeout=300)
    doc = next(f for f in ctx.cli_json("files", "--all") if f["path"].endswith(".md"))
    ctx.record(2, "comment on markdown block", "comment", "add", "--path", doc["path"], "--lines", "1-3",
               "On a rendered block.")

    # step 3: edit, delete, import twice, AI tag
    ctx.record(3, "review open removed code", "review", "open", ctx.url(3), timeout=300)
    general = next(d for d in drafts(ctx) if d["body"] == "General note.")
    ctx.record(3, "edit", "comment", "edit", str(general["id"]), "General note, edited.")
    ctx.record(3, "export for import", "comment", "export", "--format", "json", "--out", "drafts.json")
    exported = len(drafts(ctx))
    ctx.record(3, "delete", "comment", "delete", str(general["id"]), "--yes")
    ctx.record(3, "import", "comment", "import", "drafts.json", "--dedupe", "--ai")
    after = drafts(ctx)
    ctx.check(len(after) == exported, f"the import did not restore exactly the deleted draft: {after}")
    ctx.record(3, "import again", "comment", "import", "drafts.json", "--dedupe", "--ai")
    ctx.check(len(drafts(ctx)) == len(after), "a second --dedupe import added drafts")
    ctx.check(any(d["ai"] for d in after), "--ai did not tag the imported draft")
    ctx.record(3, "list after import", "comment", "list", expect=[r"General note, edited"])
    ctx.note(3, "old database", "loading drafts of an old database is covered by the unit tests of perusal-core; "
             "the harness has no old database file")

    # step 4: a line outside the diff is folded into the summary
    big = next(f for f in ctx.cli_json("files", "--all") if f["status"] == "modified")
    ctx.record(4, "comment outside the diff", "comment", "add", "--path", big["path"], "--line", "1",
               "Far from any hunk.")
    ctx.record(4, "submit dry run", "submit", "--dry-run", expect=[r"[1-9]\d* folded into the summary"])

    # step 5: old-side and far lines on the renames request; what `comment add` says is what `submit` counts
    ctx.record(5, "review open renames", "review", "open", ctx.url(4), timeout=300)
    ctx.cli("comment", "delete", "--all", "--yes")
    routes = "gateway/routes.go"
    ctx.record(5, "removed lines, new name", "comment", "add", "--path", routes, "--lines", "28-29", "--old",
               "A removed range.")
    ctx.record(5, "removed line, new name", "comment", "add", "--path", routes, "--line", "28", "--old",
               "A removed line.")
    ctx.record(5, "unchanged far line", "comment", "add", "--path", routes, "--line", "1", "Far from any change.")
    outside = sum(not d["commentable"] for d in drafts(ctx))
    ctx.record(5, "renames dry run", "submit", "--dry-run", expect=[rf"{outside} folded into the summary"])

    # and submitted for real, on a request made for this test that renames a file
    made = ctx.disposable()
    made.rename(ctx.env, os.path.join(ctx.sandbox, "push"))
    ctx.record(5, "review open disposable", "review", "open", made.url, timeout=300)
    moved = next(f["path"] for f in ctx.cli_json("files", "--all") if f["status"] == "renamed")
    rows = ctx.cli_json("diff", moved)["files"][0]["rows"]
    removed = next(r["old_no"] for r in rows if r.get("old_no") and not r.get("new_no"))
    ctx.cli("comment", "delete", "--all", "--yes")
    mark = f"qa {int(time.time())}"
    ctx.record(5, "on a removed line", "comment", "add", "--path", moved, "--line", str(removed), "--old",
               f"Inline, old side ({mark}).")
    ctx.record(5, "on a far line", "comment", "add", "--path", moved, "--line", "1", f"Folded ({mark}).")
    said = {d["body"]: d["commentable"] for d in drafts(ctx)}
    ctx.check(sorted(said.values()) == [False, True], f"one line should be in the diff and one not: {said}")
    ctx.record(5, "disposable dry run", "submit", "--dry-run", expect=[r"1 inline", r"1 folded into the summary"])
    ctx.record(5, "submit", "submit", "--yes", timeout=300)
    ctx.record(5, "as the host shows it", "thread", "list", "--state", "all", expect=[re.escape(moved)])
    listed = ctx.cli_json("thread", "list", "--state", "all")
    for body, inline in said.items():
        where = [t for t in listed if any(body in c["body"] for c in t["comments"])]
        anchored = [t for t in where if not t["general"]]  # the summary is at most a general comment
        ctx.check(len(anchored) == (1 if inline else 0), f"`comment add` said commentable={inline}, the host has {where}")
    if ctx.has_web():
        ctx.web(5, "web page", "see", made.url, f"Inline, old side ({mark}).", f"Folded ({mark}).")
    else:
        ctx.note(5, "web page", "the web page is looked at on the local GitLab; the host's threads are read above")

    # step 6: --home and PERUSAL_HOME behave the same
    other = os.path.join(ctx.sandbox, "other-home")
    ctx.record(6, "open with --home", "--home", other, "review", "open", ctx.url(1), timeout=300)
    ctx.record(6, "add with --home", "--home", other, "comment", "add", "Kept in the other home.")
    ctx.record(6, "read with PERUSAL_HOME", "comment", "list", env={"PERUSAL_HOME": other},
               expect=[r"Kept in the other home"])
