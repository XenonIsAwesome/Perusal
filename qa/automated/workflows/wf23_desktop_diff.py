"""The GUI example: the files panel and the diff of a local review."""

from harness.context import workflow


# The body of the Files panel in the app's default 1480x900 window.
FILES_PANEL = (0, 258, 380, 600)
DIFF_PANE = (385, 230, 750, 560)  # without the scrollbar and the floating bar


@workflow("WF-23")
def files_panel_and_diff(ctx):
    """Parts of steps 1 and 3 on the grouping branch: tree view, a filter, split diff."""
    repo = ctx.corpus_clone()
    with ctx.app(repo, "corpus/pr/grouping", "--base", "corpus/trunk") as app:
        ctx.screenshot(app, 1, "files list")
        listed = app.pixels(FILES_PANEL)
        app.key("t")
        ctx.screenshot(app, 1, "files tree")
        tree = app.pixels(FILES_PANEL)
        ctx.check(listed != tree, "`t` did not switch the files panel")
        app.key("slash")
        app.type("deletions > 0")  # only modified files, so that there are two sides to show
        app.key("Return")
        ctx.screenshot(app, 1, "filtered")
        ctx.check(app.pixels(FILES_PANEL) != tree, "the filter did not narrow the files panel")
        app.click(760, 700)  # click away: the filter box keeps the keyboard after Enter
        unified = app.pixels(DIFF_PANE)
        app.key("u")
        ctx.screenshot(app, 3, "split diff")
        ctx.check(app.pixels(DIFF_PANE) != unified, "`u` did not switch to the split diff")
