"""WF-09: grouping rules, batches, viewed marks and walk, shared with the app."""

import json
import os
import re
import time
import urllib.request

from harness.context import workflow
from harness.hybrid import current_path, gui_open, gui_refresh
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
    follow(ctx)
    ctx.record(1, "a manual group", "batch", "group", "native/codec.cpp", "proto/parcel.proto")
    after = batches(ctx)
    ctx.check(any({"native/codec.cpp", "proto/parcel.proto"} == set(b) for b in after),
              f"the manual group does not override the rules: {after}")
    ctx.record(1, "progress", "viewed", "progress")


def follow(ctx):
    """Next and Back walk the filtered, sorted files; only `--mark` marks."""
    ctx.record(1, "a filter and a sort", "review", "view", "--filter", "additions > 1", "--sort", "path desc")
    order = [f["path"] for f in ctx.cli_json("files", "--saved")]
    ctx.check(order == sorted(order, reverse=True) and len(order) < 16, f"the saved view is not applied: {order}")
    ctx.record(1, "show the first of the view", "batch", "show", "1")
    first = ctx.cli_json("batch", "show")["paths"]
    second = ctx.cli_json("batch", "next")["paths"]
    ctx.check(second != first and second[0] in order and order.index(second[0]) > order.index(first[0]),
              f"next does not follow the view: {first} then {second} of {order}")
    ctx.check(not ctx.cli_json("viewed", "list"), "`batch next` marked a file viewed by itself")
    ctx.record(1, "next and mark", "batch", "next", "--mark")
    marked = [f["path"] for f in ctx.cli_json("viewed", "list")]
    ctx.check(marked == second, f"`--mark` marked {marked}, not {second}")
    back = ctx.cli_json("batch", "back")["paths"]
    ctx.check(back == second, f"back went to {back}, not to {second}")
    ctx.record(1, "back once more", "batch", "back", expect=[re.escape(first[0])])
    ctx.cli("viewed", "unmark", "--all")
    ctx.cli("review", "view", "--clear")


def undo(ctx):
    ctx.record(2, "show the first batch", "batch", "show", "1")
    ctx.record(2, "ungroup", "batch", "ungroup", "native/codec.cpp")
    ungrouped = batches(ctx)
    ctx.check(not any({"native/codec.cpp", "proto/parcel.proto"} <= set(b) for b in ungrouped),
              f"`batch ungroup` left the manual group: {ungrouped}")
    ctx.cli("viewed", "mark", "native/ring.hpp")
    ctx.record(2, "viewed list", "viewed", "list", expect=[r"native/ring\.hpp"])
    ctx.record(2, "unmark all", "viewed", "unmark", "--all")
    ctx.check(not ctx.cli_json("viewed", "list"), "a viewed mark is left after `viewed unmark --all`")


def rules(ctx):
    ctx.record(3, "add the go rule", "rules", "add", "go", "--pattern", GO_RULE)
    ctx.record(3, "test it", "rules", "test", "go", expect=[r"router"])
    def go():
        return next((r for r in ctx.cli_json("rules", "list") if r["id"] == "go"), None)

    ctx.record(3, "disable", "rules", "disable", "go")
    ctx.check(go()["enabled"] is False, f"`rules disable` left the rule on: {go()}")
    ctx.record(3, "enable", "rules", "enable", "go")
    ctx.check(go()["enabled"] is True, f"`rules enable` left the rule off: {go()}")
    ctx.shell(3, "remove without yes", "perusal-cli rules remove go < /dev/null", expect_exit=7, expect=[r"--yes"])
    ctx.check("go" in {r["id"] for r in ctx.cli_json("rules", "list")}, "a refused removal dropped the rule")
    ctx.record(3, "remove", "rules", "remove", "go", "--yes")
    ctx.check(go() is None, f"`rules remove --yes` kept the rule: {go()}")


def walk(ctx):
    """Step 4, typed at a real terminal: mark, next, back, quit."""
    prompt = r"walk"
    start = ctx.cli_json("batch", "show")["batch"]
    ctx.record(4, "walk through batches", "walk", "--pager", "cat", timeout=180,
               inputs=[(prompt, "v\r"), (prompt, "\r"), (prompt, "\r"), (prompt, "b\r"), (prompt, "q\r")],
               expect=[r"viewed", r"native/|engine/|gateway/"])
    ctx.check(ctx.cli_json("viewed", "list"), "`v` in walk marked nothing")
    # two Enters forward and one back: the position `batch` commands read is the one walk left
    stopped = ctx.cli_json("batch", "show")["batch"]
    ctx.check(stopped == start + 1, f"walk left the position at batch {stopped}, expected {start + 1}")


def sync(ctx):
    """Step 5. GitHub keeps the mark (over GraphQL); GitLab has no viewed state to tell, so it only warns."""
    path = "native/ring.hpp"
    token = os.environ.get("PERUSAL_QA_GITHUB_VIEWED_TOKEN")
    if ctx.forge.name == "github" and token:
        viewed_box(ctx, path, token)
        return
    if ctx.forge.name == "gitlab":
        ctx.record(5, "mark and sync", "viewed", "mark", path, "--sync", expect=[r"(?i)warning"])
    elif not ctx.may_write():
        ctx.record(5, "mark and sync dry run", "viewed", "mark", path, "--sync", "--dry-run")
        ctx.unchecked("WF-09 step 5 changes the Viewed box on GitHub; set PERUSAL_QA_GITHUB_WRITES=1")
    elif ctx.forge.resolves_threads():
        ctx.record(5, "mark and sync", "viewed", "mark", path, "--sync", absent=[r"(?i)warning"])
        ctx.unchecked("WF-09 step 5: GitHub's Viewed box is not read back; a person looks at the request's page")
    else:
        ctx.record(5, "mark and sync", "viewed", "mark", path, "--sync", expect_exit=(0, 4, 6))
        ctx.unchecked("WF-09 step 5: the host refuses GraphQL to this token, so GitHub's Viewed box is not set")


def viewed_box(ctx, path, token):
    """GitHub's own Viewed box, set, read back and cleared with a token for that alone: the box is private to the token's
    owner, so it is also set on a run that only reads."""
    env = {"PERUSAL_TOKEN": token, "XDG_CONFIG_HOME": os.path.join(ctx.sandbox, "viewed-config")}
    ctx.record(5, "mark and sync", "viewed", "mark", path, "--sync", env=env, absent=[r"(?i)warning"], timeout=300)
    state = viewed_state(ctx, path, token, "VIEWED")
    ctx.check(state == "VIEWED", f"GitHub does not show {path} as Viewed: {state}")
    ctx.record(5, "unmark and sync", "viewed", "unmark", path, "--sync", env=env, absent=[r"(?i)warning"], timeout=300)
    state = viewed_state(ctx, path, token, "UNVIEWED")
    ctx.check(state == "UNVIEWED", f"GitHub still has {path} as {state} after unmarking")


def viewed_state(ctx, path, token, wanted):
    """What GitHub says of the file, asked a few times: a change can take a moment to be readable."""
    owner, repo = ctx.forge.project.split("/")
    query = ("query($o:String!,$r:String!,$n:Int!){repository(owner:$o,name:$r){pullRequest(number:$n){"
             "files(first:100){nodes{path viewerViewedState}}}}}")
    body = json.dumps({"query": query, "variables": {"o": owner, "r": repo, "n": ctx.forge.number(24)}}).encode()
    request = urllib.request.Request("https://api.github.com/graphql", data=body,
                                     headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json"})
    state = None
    for _ in range(5):
        with urllib.request.urlopen(request, timeout=60) as got:
            answer = json.load(got)
        ctx.check("errors" not in answer, f"GitHub refused the question: {answer.get('errors')}")
        nodes = answer["data"]["repository"]["pullRequest"]["files"]["nodes"]
        state = next((n["viewerViewedState"] for n in nodes if n["path"] == path), None)
        if state == wanted:
            break
        time.sleep(2)
    return state


def desktop(ctx):
    """Step 6, and that the app shares the groups, the position and the saved view with the command line."""
    ctx.cli("viewed", "unmark", "--all")
    ctx.cli("config", "set", "group_related", "false")  # one file per batch: the positions below count rows
    ctx.cli("review", "view", "--sort", "path desc")
    current = ctx.cli_json("batch", "next")["paths"][0]
    order = [f["path"] for f in ctx.cli_json("files", "--saved")]
    after = order[(order.index(current) + 1) % len(order)]
    app = gui_open(ctx, 6, "open the review in the app", ctx.url(24))
    app.key("o")
    ctx.screenshot(app, 6, "the command line's view and position", [CODE_TAB, *rows(16), BAR_READY])
    shown = current_path(ctx, app)
    ctx.check(shown == current, f"the app is on {shown!r}, the command line on {current!r}")
    app.key("Return")
    shown = current_path(ctx, app)
    now = ctx.cli_json("batch", "show")["paths"]
    ctx.check(shown == after and now == [after],
              f"after Enter the app shows {shown!r} and the command line {now}, expected {after!r}")

    ctx.cli("review", "view", "--clear")
    ctx.cli("batch", "group", "native/codec.cpp", "proto/parcel.proto")
    gui_refresh(ctx, 6, "refresh after a manual group", app)
    ctx.screenshot(app, 6, "the manual group in the app", [CODE_TAB, *rows(16)])
    ctx.cli("batch", "ungroup", "--all")
    gui_refresh(ctx, 6, "refresh after ungrouping", app)

    app.click(200, row(15))  # the current file is out of the way of the rows picked below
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
