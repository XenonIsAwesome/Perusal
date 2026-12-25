"""WF-25: the commit graph, the CI icon and the banner that offers the latest commits."""

from harness.context import workflow
from harness.corpus import git
from harness.layout import *  # noqa: F403

FIRST, SECOND = (1290, 290), (1290, 340)  # the two newest commits of the Commits panel
HEADER_BOX = (400, 45, 700, 34)


@workflow("WF-25", forge=True)
def commit_graph_ci_and_refresh(ctx):
    """Steps 1-4 on #8, #2, #11 and #9."""
    graph(ctx)
    avatars(ctx)
    ci_and_link(ctx)
    refresh(ctx)


def opened(ctx, number):
    app = ctx.app(ctx.url(number))
    app.wait_for([OVERVIEW_TAB, BAR_READY], timeout=180)
    return app


def graph(ctx):
    """Step 1 on #8, and the commit that only drops a file."""
    with opened(ctx, 8) as app:
        app.key("o")
        ctx.screenshot(app, 1, "whole request")
        app.click(*FIRST)
        ctx.screenshot(app, 1, "one commit")
        app.click(*SECOND, modifier="shift")
        ctx.screenshot(app, 1, "a range of commits")
        app.key("x")
        ctx.screenshot(app, 1, "x clears the range")
        app.click(*SECOND)
        ctx.screenshot(app, 1, "a commit that only drops a file")
        app.key("x")
        ctx.screenshot(app, 2, "commit authors")


def avatars(ctx):
    with opened(ctx, 2) as app:
        ctx.screenshot(app, 2, "thread authors on the overview")
        app.key("o")
        ctx.screenshot(app, 2, "thread authors in the diff")


def ci_and_link(ctx):
    with opened(ctx, 11) as app:
        ctx.screenshot(app, 3, "failed pipeline icon")
        app.click(*app.find(DANGER, HEADER_BOX))
        app.wait_stable()
        ctx.screenshot(app, 3, "after clicking the icon")
        app.click(650, 62)
        app.wait_stable()
        ctx.screenshot(app, 3, "after clicking the link")
    with open(ctx.opened) as handle:
        ctx.note(handle.read())


def refresh(ctx):
    first = git(ctx.corpus.build(), "rev-parse", "corpus/pr/new-commits")
    ctx.cli("review", "open", ctx.url(9), "--head", first)
    ctx.cli("comment", "add", "-r", ctx.url(9), "--path", "services/ingest/poll.py", "--line", "4",
            "Cap the backoff.")
    with opened(ctx, 9) as app:
        ctx.screenshot(app, 4, "pinned at an older head")
        app.key("r")
        ctx.screenshot(app, 4, "after refresh")
        app.key("F5")
        ctx.screenshot(app, 4, "after f5")
