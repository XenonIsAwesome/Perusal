"""The hybrid example: state made with the CLI shows in the desktop app, and the other way round."""

import os

from harness.context import workflow


@workflow("WF-21")
def cli_and_app_share_a_review(ctx):
    """Steps 1 to 3 on a local branch: a CLI draft appears in the app, the app's viewed mark in the CLI."""
    repo = ctx.corpus_clone()
    target = [".:corpus/pr/grouping", "--base", "corpus/trunk"]
    ctx.terminal(1, "review open", ["perusal-cli", "review", "open", *target], cwd=repo)
    ctx.terminal(1, "add draft",
                 ["perusal-cli", "comment", "add", "--path", "engine/filter/src/depot.rs", "--line", "2",
                  "Draft written on the command line."], cwd=repo)
    before = ctx.cli_json("viewed", "list", cwd=repo)
    ctx.check(not before, f"nothing is viewed yet: {before}")

    with ctx.app(os.path.realpath(repo), "corpus/pr/grouping", "--base", "corpus/trunk") as app:
        ctx.screenshot(app, 2, "app shows the CLI draft")
        app.key("v")  # the eye: mark the current batch viewed
        ctx.screenshot(app, 3, "marked viewed in the app")

    ctx.terminal(3, "viewed list", ["perusal-cli", "viewed", "list"], cwd=repo,
                 expect=[r"engine/filter/src/depot\.rs"])
