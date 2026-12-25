"""The terminal example: the local branch review loop, offline on the fixture."""

from harness.context import workflow


@workflow("WF-03")
def local_branch_review(ctx):
    """Step 1: open two local branches, filter, sort, batch, mark viewed, rename."""
    repo = ctx.corpus_clone()

    def cli(label, *args, **kwargs):
        return ctx.terminal(1, label, ["perusal-cli", *args], cwd=repo, **kwargs)

    cli("open grouping", "review", "open", ".:corpus/pr/grouping", "--base", "corpus/trunk")
    cli("open multi commit", "review", "open", ".:corpus/pr/multi-commit", "--base", "corpus/trunk")
    cli("files summary", "files", "summary")
    cli("filter and sort", "files", "--filter", "additions > 10", "--sort", "changed desc, path asc")
    cli("batch next", "batch", "next")
    cli("mark batch viewed", "viewed", "mark", "--batch")
    cli("review list", "review", "list", expect=[r"corpus/pr/grouping", r"corpus/pr/multi-commit"])
    cli("rename", "review", "rename", "my local review")
    cli("show renamed", "review", "show", expect=[r"my local review"])

    files = ctx.cli_json("files", cwd=repo)
    ctx.check(files, "the review lists no files")
    ctx.check(any(f["viewed"] for f in files), "`viewed mark --batch` marked nothing")
