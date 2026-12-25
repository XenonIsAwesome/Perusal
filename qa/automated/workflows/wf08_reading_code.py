"""WF-08: reading code: diffs, removed code and the old side, commits and scopes."""

from harness.context import workflow

LANGUAGES = [".rs", ".py", ".ts", ".go"]


@workflow("WF-08", forge=True)
def reading_code(ctx):
    """Steps 1 to 6."""
    ctx.record(1, "review open", "review", "open", ctx.url(1), timeout=300)
    ctx.record(1, "diff", "diff", "--all", expect=[r"services/ingest/(test_)?tracker\.py", r"(?m)^@@ "])
    ctx.record(1, "diff split", "diff", "--all", "--format", "split", expect=[r"tracker\.py"])
    ctx.record(1, "diff words", "diff", "--all", "--words", "-U", "0", expect=[r"\{\+|\[-"])
    ctx.record(1, "diff full", "diff", "--all", "--full", expect=[r"tracker\.py"])
    ctx.record(1, "diff json", "diff", "--all", "--json", expect=[r'"ok":\s*true', r'"commentable"'])

    ctx.record(2, "review open removed code", "review", "open", ctx.url(3), timeout=300)
    ctx.record(2, "search old side", "search", "formatWeight", "--side", "old", expect=[r"formatWeight"])
    ctx.check(not ctx.cli_json("search", "formatWeight"), "removed text also matches on the new side")
    ctx.record(2, "search whole files", "search", "unwrap", "--whole-files", "--context", "2")

    ctx.record(3, "review open merge commit", "review", "open", ctx.url(8), timeout=300)
    listed = ctx.record(3, "commits list", "commits", "list", expect=[r"(?i)merge"])
    commits = ctx.cli_json("commits", "list")
    ctx.record(3, "commits scope clear", "commits", "scope", "--clear")

    own = [c for c in commits if c["in_review"] and len(c.get("parents", [])) == 1]
    ctx.check(own and listed, f"no plain commit of the request: {commits}")
    sha = own[0]["sha"]
    ctx.record(4, "review open again", "review", "open", ctx.url(8), timeout=300)
    ctx.record(4, "commits files", "commits", "files", sha, expect=[r"(?m)^(added|modified|removed|renamed)"])

    ctx.record(5, "review open languages", "review", "open", ctx.url(25), timeout=300)
    paths = [f["path"] for f in ctx.cli_json("files", "--all")]
    for suffix in LANGUAGES:
        path = next((p for p in paths if p.endswith(suffix)), None)
        if path:
            ctx.record(5, f"cat {suffix[1:]}", "cat", path, "--lines", "1-20")
    commits = [c for c in ctx.cli_json("commits", "list") if c["in_review"]]
    ctx.record(5, "diff one commit", "diff", "--commit", commits[0]["sha"], "--max-lines", "40")
    ctx.record(5, "diff range", "diff", "--range", f"{commits[-1]['sha']}..{commits[0]['sha']}",
               "--max-lines", "40", expect_exit=(0, 2))
    ctx.record(5, "diff range other way", "diff", "--range", f"{commits[0]['sha']}..{commits[-1]['sha']}",
               "--max-lines", "40", expect_exit=(0, 2))

    # step 6: colour and columns on a terminal
    ctx.record(6, "review open colour", "review", "open", ctx.url(1), timeout=300)
    for label, args in (("colour diff", ["diff", "--all"]), ("colour split", ["diff", "--all", "--format", "split"])):
        ctx.record(6, label, *args, "--color", "always", expect=[r"tracker\.py"])
