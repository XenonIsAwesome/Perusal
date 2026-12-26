"""WF-09: grouping rules, batches, viewed marks and walk, shared with the app."""

from harness.context import workflow
from harness.hybrid import gui_open, gui_refresh
from harness.layout import *  # noqa: F403
from pixels import at, has, lacks

GO_RULE = r"^(?P<stem>.*?)(_test)?\.go$"
BELOW = 15  # the selection banner pushes the rows down


@workflow("WF-09", forge=True)
def grouping_batches_and_walk(ctx):
    """Steps 1 to 6 on #24 (#7 gives the large review of the sync and the walk)."""
    group_and_step(ctx)
    undo(ctx)
    rules(ctx)
    walk(ctx)
    sync(ctx)
    desktop(ctx)


def batches(ctx):
    return [b["paths"] for b in ctx.cli_json("batch", "list")]


def group_and_step(ctx):
    ctx.record(1, "review open", "review", "open", ctx.url(24), timeout=300)
    ctx.record(1, "turn grouping on", "config", "set", "group_related", "true")
    ctx.record(1, "rules", "rules", "list", expect=[r"c-cpp", r"ts-tests"])
    ctx.record(1, "grouped files", "files", "--group", expect=[r"native/codec\.h"])
    ctx.record(1, "batches", "batch", "list")
    before = batches(ctx)
    ctx.check(any(len(b) > 1 for b in before), f"no name-stem pair grouped together: {before}")
    ctx.record(1, "next and mark", "batch", "next", "--mark")
    ctx.record(1, "back", "batch", "back")
    ctx.record(1, "a manual group", "batch", "group", "native/codec.cpp", "proto/parcel.proto")
    after = batches(ctx)
    ctx.check(any({"native/codec.cpp", "proto/parcel.proto"} == set(b) for b in after),
              f"the manual group does not override the rules: {after}")
    ctx.record(1, "progress", "viewed", "progress")


def undo(ctx):
    ctx.record(2, "show the first batch", "batch", "show", "1")
    ctx.record(2, "ungroup", "batch", "ungroup", "native/codec.cpp")
    ctx.record(2, "viewed list", "viewed", "list")
    ctx.record(2, "unmark all", "viewed", "unmark", "--all")
    ctx.check(not ctx.cli_json("viewed", "list"), "a viewed mark is left after `viewed unmark --all`")


def rules(ctx):
    ctx.record(3, "add the go rule", "rules", "add", "go", "--pattern", GO_RULE)
    ctx.record(3, "test it", "rules", "test", "go", expect=[r"router"])
    ctx.record(3, "disable", "rules", "disable", "go")
    ctx.record(3, "enable", "rules", "enable", "go")
    ctx.shell(3, "remove without yes", "perusal-cli rules remove go < /dev/null", expect_exit=7, expect=[r"--yes"])
    ctx.check("go" in {r["id"] for r in ctx.cli_json("rules", "list")}, "a refused removal dropped the rule")
    ctx.record(3, "remove", "rules", "remove", "go", "--yes")


def walk(ctx):
    """Step 4, typed at a real terminal: mark, next, back, quit."""
    prompt = r"walk"
    ctx.record(4, "walk through batches", "walk", "--pager", "cat", timeout=180,
               inputs=[(prompt, "v\r"), (prompt, "\r"), (prompt, "\r"), (prompt, "b\r"), (prompt, "q\r")],
               expect=[r"viewed", r"native/|engine/|gateway/"])
    ctx.check(ctx.cli_json("viewed", "list"), "`v` in walk marked nothing")


def sync(ctx):
    """Step 5. GitHub keeps the mark (over GraphQL); GitLab has no viewed state to tell, so it only warns."""
    path = "native/ring.hpp"
    if ctx.forge.name == "gitlab":
        ctx.record(5, "mark and sync", "viewed", "mark", path, "--sync", expect=[r"(?i)warning"])
    elif not ctx.may_write():
        ctx.record(5, "mark and sync dry run", "viewed", "mark", path, "--sync", "--dry-run")
        ctx.unchecked("WF-09 step 5 changes the Viewed box on GitHub; set PERUSAL_QA_GITHUB_WRITES=1")
    elif ctx.forge.resolves_threads():
        ctx.record(5, "mark and sync", "viewed", "mark", path, "--sync", absent=[r"(?i)warning"])
    else:
        ctx.record(5, "mark and sync", "viewed", "mark", path, "--sync", expect_exit=(0, 4, 6))
        ctx.unchecked("WF-09 step 5: the host refuses GraphQL to this token, so GitHub's Viewed box is not set")


def desktop(ctx):
    """Step 6, and that the app shares the groups, the position and the saved view with the command line."""
    ctx.cli("viewed", "unmark", "--all")
    ctx.cli("config", "set", "group_related", "false")  # one file per batch: the positions below count rows
    ctx.cli("review", "view", "--sort", "path desc")
    ctx.cli("batch", "next")
    app = gui_open(ctx, 6, "open the review in the app", ctx.url(24))
    app.key("o")
    ctx.screenshot(app, 6, "the command line's view and position", [CODE_TAB, *rows(16), BAR_READY])

    ctx.cli("review", "view", "--clear")
    ctx.cli("batch", "group", "native/codec.cpp", "proto/parcel.proto")
    gui_refresh(ctx, 6, "refresh after a manual group", app)
    ctx.screenshot(app, 6, "the manual group in the app", [CODE_TAB, *rows(16)])
    ctx.cli("batch", "ungroup", "--all")
    gui_refresh(ctx, 6, "refresh after ungrouping", app)

    app.click(200, row(2), modifier="ctrl")
    app.click(200, row(4) + BELOW, modifier="ctrl")
    app.move(760, 700)  # the hover colour would hide the picked one
    ctx.screenshot(app, 6, "ctrl click selection", [at(370, row(2) + BELOW - 10, PICKED, "row 3 is picked"),
                                                    at(370, row(4) + BELOW - 10, PICKED, "row 5 is picked"),
                                                    has((170, 236, 160, 30), BUTTON, "Review together", least=1500)])
    app.click(200, row(6) + BELOW, modifier="shift")
    app.move(760, 700)
    ctx.screenshot(app, 6, "shift click selection", [at(370, row(5) + BELOW - 10, PICKED, "row 6 is in the range")])
    app.click(250, 250)  # Review together
    ctx.screenshot(app, 6, "reviewed together", [has(DIFF, ADDED, "the lines of several files", least=5000),
                                                 lacks((170, 236, 160, 30), BUTTON, "the banner is gone", most=0),
                                                 CODE_TAB])
    grouped = batches(ctx)
    ctx.check(any(len(b) >= 4 for b in grouped), f"the app's group is not in the command line's batches: {grouped}")
    ctx.record(6, "the group on the command line", "batch", "list")
    app.click(200, row(0))
    app.key("Return")
    ctx.screenshot(app, 6, "enter goes to the next batch", [*selected(1), lacks(PROGRESS, SUCCESS, "nothing viewed",
                                                                               tolerance=12)])
    app.key("BackSpace")
    ctx.screenshot(app, 6, "backspace goes back", [*selected(0)])
    app.key("v")
    ctx.screenshot(app, 6, "v marks viewed", [has(BAR, SUCCESS, "the eye is on", least=300)])
    ctx.record(6, "the mark on the command line", "viewed", "list", expect=[r"engine/filter/src/depot\.rs"])
