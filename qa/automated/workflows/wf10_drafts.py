"""WF-10: draft comments: add every kind, edit, delete, export, import."""

import os

from harness.context import workflow


def drafts(ctx):
    return ctx.cli_json("comment", "list")


@workflow("WF-10", forge=True)
def draft_comments(ctx):
    """Steps 1 to 5."""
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

    # step 5: --home and PERUSAL_HOME behave the same
    other = os.path.join(ctx.sandbox, "other-home")
    ctx.record(5, "open with --home", "--home", other, "review", "open", ctx.url(1), timeout=300)
    ctx.record(5, "add with --home", "--home", other, "comment", "add", "Kept in the other home.")
    ctx.record(5, "read with PERUSAL_HOME", "comment", "list", env={"PERUSAL_HOME": other},
               expect=[r"Kept in the other home"])
