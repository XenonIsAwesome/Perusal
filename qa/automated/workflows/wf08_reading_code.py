"""WF-08: reading code: diffs, removed code and the old side, commits and scopes."""

import os
import subprocess

from harness.context import workflow

LANGUAGES = [".rs", ".py", ".ts", ".go"]  # at least these must be in the request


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
    by_language = {}
    for found in ctx.cli_json("files", "--all"):
        if not found["binary"] and found["status"] != "deleted":
            by_language.setdefault(found["language"] or found["ext"], found["path"])
    ctx.check(all(s in {os.path.splitext(p)[1] for p in by_language.values()} for s in LANGUAGES),
              f"not every language is there: {sorted(by_language)}")
    for language, path in sorted(by_language.items()):
        ctx.record(5, f"cat {language}", "cat", path, "--lines", "1-20")

    # one commit and a range of several, on the request with more than one commit
    ctx.record(5, "review open commits", "review", "open", ctx.url(8), timeout=300)
    shas = [c["sha"] for c in ctx.cli_json("commits", "list") if c["in_review"]]
    ctx.check(len(shas) > 1, f"no range to take: {shas}")
    repo = ctx.cli_json("review", "show")["repo"]

    def names(*args):
        return set(subprocess.run(["git", "-C", repo, "diff", "--name-only", *args], check=True, capture_output=True,
                                  text=True).stdout.split())

    def shown(*args):
        return {f["path"] for f in ctx.cli_json("diff", *args)["files"]}

    whole = shown("--all")
    # a commit that touches only part of what the request changes, so a scope that is ignored shows up
    commit = next(sha for sha in shas[1:] if names(f"{sha}^", sha) and names(f"{sha}^", sha) < whole)
    ctx.record(5, "diff one commit", "diff", "--commit", commit, "--max-lines", "40", expect=[r"(?m)^@@ "])
    one = shown("--commit", commit)
    ctx.check(one == names(f"{commit}^", commit),
              f"the commit scope shows {one}, the commit changes {names(f'{commit}^', commit)}")
    ctx.record(5, "diff range", "diff", "--range", f"{commit}..{shas[0]}", "--max-lines", "40", expect=[r"(?m)^@@ "])
    several = shown("--range", f"{commit}..{shas[0]}")
    ctx.check(one < several <= whole, f"the range shows {several}, one commit {one}, the review {whole}")

    # step 6: colour and columns on a terminal
    ctx.record(6, "review open colour", "review", "open", ctx.url(1), timeout=300)
    for label, args in (("colour diff", ["diff", "--all"]), ("colour split", ["diff", "--all", "--format", "split"])):
        ctx.record(6, label, *args, "--color", "always", expect=[r"tracker\.py"])
