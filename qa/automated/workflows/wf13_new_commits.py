"""WF-13: new commits, a force-push and drafts that cannot be placed. #9 and #10 are pinned to the heads they were opened
on (the same SHAs in the offline fixture and on both hosts), so the host has moved on without anything being posted."""

import os
import time

from harness.context import workflow
from harness.corpus import git
from harness.hybrid import gui_open, gui_refresh, settled
from harness.layout import *  # noqa: F403
from pixels import at, has, lacks

BANNER = (800, 96, 200, 40)  # the strip under the header that offers the latest commits
BANNER_FILL = "#292519"
MOVE = (1345, 110)  # "Move to latest"
MOVE_BUTTON = (1270, 95, 160, 30)
BANNERED = [has(BANNER, BANNER_FILL, "the banner", least=3000), has(MOVE_BUTTON, BUTTON, "Move to latest", least=2000)]
NO_BANNER = lacks(BANNER, BANNER_FILL, "no banner")
RECENT_ROWS = (285, 354, 422, 490, 559)
KEEP_FOR_LATER = (821, 548)


@workflow("WF-13", forge=True)
def new_commits_and_force_push(ctx):
    """Steps 1 to 4."""
    repo = ctx.corpus_clone()
    heads = {n: git(repo, "rev-parse", f"corpus/pr/{n}") for n in ("new-commits", "force-push")}
    pinned_and_updated(ctx, heads["new-commits"])
    app = in_the_app(ctx, heads)
    activity(ctx, app)
    app.close()  # still on the request of its own, it could reorder Recent under step 4
    time.sleep(1.1)  # Recent is ordered by the second a review was last opened
    recent(ctx, repo, heads["new-commits"])


def pinned_and_updated(ctx, first):
    """Step 1: #9 on its first head."""
    ctx.record(1, "open the first head", "review", "open", ctx.url(9), "--head", first, expect=[r"review update"],
               timeout=300)
    ctx.record(1, "add a draft", "comment", "add", "--path", "services/ingest/poll.py", "--line", "1",
               "A draft that should move with its line.")
    ctx.record(1, "mark a file viewed", "viewed", "mark", "config/carriers.json")
    ctx.record(1, "check", "review", "check", expect=[r"2 new commits on the host"])
    ctx.record(1, "strict check", "review", "check", "--strict", expect_exit=6, expect=[r"head_moved"])
    ctx.record(1, "dry run", "review", "update", "--dry-run",
               expect=[r"1 kept", r"1 changed and unmarked: config/carriers\.json"])
    ctx.record(1, "update", "review", "update",
               expect=[r"1 kept", r"1 changed and unmarked: config/carriers\.json"])
    draft = ctx.cli_json("comment", "list")[0]
    ctx.check(draft["where"] == "services/ingest/poll.py:2" and not draft["stale"],
              f"the draft did not move with its line: {draft}")
    ctx.check(not ctx.cli_json("viewed", "list"), "the changed file kept its viewed mark")


def pin(ctx, step, label, url, head):
    ctx.record(step, label, "review", "open", url, "--head", head, expect=[r"review update"], timeout=300)


def in_the_app(ctx, heads):
    """Steps 2 and 3 on the numbered requests: the banner, Move to latest, and twice with a draft that cannot be placed."""
    pin(ctx, 3, "pin 9 to its first head again", ctx.url(9), heads["new-commits"])
    app = gui_open(ctx, 3, "open 9 in the app", ctx.url(9))
    ctx.screenshot(app, 3, "new commits are offered", BANNERED)
    app.click(*MOVE)
    app.wait_stable(quiet=5, timeout=90)
    ctx.screenshot(app, 3, "moved to latest", [NO_BANNER, ONE_DRAFT])
    moved = ctx.cli_json("comment", "list", "-r", ctx.url(9))
    ctx.check(len(moved) == 1 and not moved[0]["stale"], f"the draft was lost by the move: {moved}")

    force = ctx.url(10)
    pin(ctx, 2, "pin 10 to its old head", force, heads["force-push"])
    ctx.record(2, "check a force push", "review", "check", expect=[r"force-pushed"])
    ctx.record(2, "draft on a file the rewrite drops", "comment", "add", "--path", "web/src/debug.js", "--line", "1",
               "This file should not be here.")
    gui_open(ctx, 3, "open 10 in the app", force, app=app)
    app.move(760, 700)  # the pointer is still where "Move to latest" was, which lights the button
    ctx.screenshot(app, 3, "a force push is offered", BANNERED)
    for time_, label in ((1, "moved with a draft left behind"), (2, "moved a second time")):
        if time_ == 2:
            app.key("ctrl+w")  # an open tab would be shown as it is
            app.click(*KEEP_FOR_LATER)  # closing a review with drafts asks what to do with them
            pin(ctx, 3, "pin 10 to the old head once more", force, heads["force-push"])
            gui_open(ctx, 3, "open 10 again", force, app=app)
        app.click(*MOVE)
        app.wait_stable(quiet=5, timeout=90)
        ctx.screenshot(app, 3, label, [NO_BANNER, ONE_DRAFT])
        left = ctx.cli_json("comment", "list", "-r", force)
        ctx.check(len(left) == 1 and left[0]["stale"] and left[0]["body"] == "This file should not be here.",
                  f"the draft that cannot be placed is not kept as outdated: {left}")
    ctx.record(3, "the outdated draft", "comment", "list", "-r", force, expect=[r"web/src/debug\.js"])
    return app


def activity(ctx, app):
    """Step 2 as it happens: commits pushed and force-pushed while the review is open, on a request of the test's own."""
    if not ctx.may_write():
        ctx.unchecked("WF-13 step 2, pushing while a review is open, needs writes; set PERUSAL_QA_GITHUB_WRITES=1")
        return
    made = ctx.disposable(fresh=True)
    ctx.record(2, "review open disposable", "review", "open", made.url, timeout=300)
    path = ctx.cli_json("files", "-r", made.url)[0]["path"]
    ctx.record(2, "draft on it", "comment", "add", "--path", path, "--line", "1", "Kept across the pushes.")
    ctx.record(2, "a viewed mark on a file the pushes leave alone", "viewed", "mark", path, "-r", made.url)
    gui_open(ctx, 2, "open the disposable request", made.url, app=app)
    for kind, label, said in (("push-more", "new commits", r"new commit"), ("force-push", "a force push",
                                                                          r"force-pushed")):
        ctx.activity(kind, made.slug)
        ctx.record(2, f"check after {label}", "review", "check", "-r", made.url, expect=[said])
        app.wait_stable(quiet=2, timeout=30)
        app.key("F5")  # Refresh: fetch the new commits, CI and comments
        app.wait_stable(quiet=5, timeout=90)
        ctx.screenshot(app, 2, f"after {label}", [ONE_DRAFT, BAR_READY, NO_BANNER])
        pinned = ctx.cli_json("review", "show", "-r", made.url)["head"]
        ctx.check(made.head().startswith(pinned), f"Refresh did not move the review: {pinned}, host {made.head()}")
        marked = [f["path"] for f in ctx.cli_json("viewed", "list", "-r", made.url)]
        ctx.check(path in marked, f"the unchanged file lost its viewed mark: {marked}")


def recent(ctx, repo, first):
    """Step 4: from Home's Recent list, a review whose head has moved, and one with a base that is not the default."""
    pin(ctx, 4, "pin 9 before reopening", ctx.url(9), first)
    base = git(repo, "rev-parse", "corpus/pr/multi-commit~2")
    ctx.record(4, "a local review with another base", "review", "open", ".:corpus/pr/multi-commit", "--base",
               "corpus/pr/multi-commit~2", cwd=repo, expect=[base[:7]])
    narrowed = len(ctx.cli_json("files", "-r", ".:corpus/pr/multi-commit", cwd=repo))
    default = len(git(repo, "diff", "--name-only", "corpus/trunk...corpus/pr/multi-commit").split())
    ctx.check(narrowed != default, f"the other base lists as many files as the default one ({default})")
    with ctx.app() as app:
        # newest first: the local review (the command line just read it), then #9
        ctx.screenshot(app, 4, "the recent list", [has((131, RECENT_ROWS[0] - 8, 22, 16), ACCENT, "the local one",
                                                       least=1)])
        app.click(400, RECENT_ROWS[0])
        settled(app)
        ctx.screenshot(app, 4, "the local review keeps its base",
                       [BAR_READY, NO_BANNER, *rows(narrowed)])
        app.key("Escape")
        app.click(56, 17)  # Home
        app.click(400, RECENT_ROWS[1])
        settled(app)
        app.move(760, 700)
        ctx.screenshot(app, 4, "reopened after the head moved", BANNERED)
    ctx.record(4, "the base is unchanged", "review", "show", "-r", ".:corpus/pr/multi-commit", cwd=repo,
               expect=[base[:7]])
