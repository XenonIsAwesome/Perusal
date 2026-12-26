"""WF-14: CI states, waiting, watching and desktop notifications, then the CI icon in the app. The notifications go to a
real daemon (dunst), which is asked what it received."""

import os
import threading
import time

from harness.context import workflow
from harness.hybrid import gui_open
from harness.layout import *  # noqa: F403
from pixels import at, has, lacks

MUTED = "#8d96a0"
HEADER_BOX = (400, 45, 700, 34)


@workflow("WF-14", forge=True)
def ci_watch_and_notifications(ctx):
    """Steps 1 to 5."""
    daemon = ctx.notification_daemon()
    states(ctx)
    running(ctx)
    watching(ctx)
    notifications(ctx, daemon)
    desktop(ctx, daemon)


def states(ctx):
    """Step 1: every state."""
    for number, state in ((1, "success"), (14, "canceled"), (15, "none")):
        ctx.record(1, f"status of {number}", "ci", "status", ctx.url(number), expect=[rf"checks {state}"],
                   timeout=300)
    ctx.record(1, "wait for a failed pipeline", "ci", "wait", ctx.url(11), "--jsonl", expect_exit=10,
               expect=[r'"ci_finished"'], timeout=300)
    ctx.record(1, "wait that times out", "ci", "wait", ctx.url(12), "--timeout", "1m", expect_exit=11,
               expect=[r"timeout"], timeout=300)
    split = (f"perusal-cli ci wait {ctx.url(12)} --jsonl --timeout 1m > out 2> err; code=$?; "
             "echo '-- stdout'; cat out; echo '-- stderr'; cat err; exit $code")
    ctx.shell(1, "progress goes to stderr", split, expect_exit=11, timeout=300)
    with open(ctx.path("out")) as out, open(ctx.path("err")) as err:
        printed, progress = out.read(), err.read()
    ctx.check("checks pending:" in progress and "checks pending:" not in printed
              and all(line.startswith("{") for line in printed.splitlines()),
              f"progress is not on stderr alone: stdout {printed[:200]!r}, stderr {progress[:200]!r}")


def running(ctx):
    """Step 2. New commits go to a numbered request only on the throwaway local GitLab, which is reset afterwards."""
    pushed = ctx.forge.name == "gitlab" and ctx.may_write()
    if pushed:
        ctx.activity("push-more", "ci-running")
    else:
        ctx.unchecked("WF-14 step 2: new commits on the numbered request #13 are pushed only on the local GitLab")
    try:
        ctx.record(2, "wait for a running pipeline", "ci", "wait", ctx.url(13), "--timeout", "1m",
                   expect_exit=11 if pushed else (0, 11), timeout=300)
    finally:
        if pushed:
            ctx.reset_corpus("ci-running")


def once(ctx, step, label, url, **kwargs):
    return ctx.record(step, label, "watch", url, "--once", "--jsonl", timeout=300, **kwargs)


def watching(ctx):
    """Step 3: the numbered requests are only watched; events are made on a request of the test's own."""
    once(ctx, 3, "first watch of a closed request", ctx.url(19), absent=[r'"event"'])
    once(ctx, 3, "watch 9 once", ctx.url(9), absent=[r'"event"'])
    ctx.unchecked("WF-14 step 3: #19 is closed already, so `--until closed` on it would never end; `--until` is run on "
                  "a request of the test's own")
    if not ctx.may_write():
        ctx.unchecked("WF-14 step 3 events (push, reply, close, reopen, merge) need writes; set "
                      "PERUSAL_QA_GITHUB_WRITES=1")
        return
    made = ctx.disposable(fresh=True)
    url = made.url
    once(ctx, 3, "start watching", url, absent=[r'"event"'])
    for label, activity, events in (("new commits", ("push-more",), ["new_commits"]),
                                    ("a force push", ("force-push",), ["force_pushed"]),
                                    ("a reply", ("reply",), [r"new_thread|thread_reply"])):
        ctx.activity(*activity, made.slug, *((ctx.posted("QA: a reply."),) if activity == ("reply",) else ()))
        once(ctx, 3, f"watch after {label}", url, expect=events)
        # another event (the pipeline starting) may still follow; this one must not come again
        once(ctx, 3, f"{label} is reported once", url, absent=events)
        # a change of checks is an event: on GitHub the pipeline of the push, on GitLab (where this request has no
        # pipeline) a status set on its head
        if label == "new commits" and ctx.forge.name == "gitlab":
            made.commit_status("success")
            once(ctx, 3, "watch after a check passed", url, expect=[r'"ci_(changed|finished)"'])
        if label == "new commits" and ctx.forge.name == "github":
            ctx.record(3, "wait for the checks of the push", "watch", url, "--until", "ci_changed", "--interval", "5",
                       "--jsonl", expect=['"ci_changed"'], timeout=600)
    later = threading.Timer(15, lambda: ctx.activity("close", made.slug))
    later.start()
    ctx.record(3, "wait until closed", "watch", url, "--until", "closed", "--interval", "5", "--jsonl",
               expect=['"closed"'], timeout=300)
    later.join()
    # `--until` blocks until the event it waits for: the request is reopened while it waits
    later = threading.Timer(15, lambda: ctx.activity("reopen", made.slug))
    later.start()
    ctx.record(3, "wait until reopened", "watch", url, "--until", "reopened", "--interval", "5", "--jsonl",
               expect=['"reopened"'], timeout=300)
    later.join()
    later = threading.Timer(15, lambda: ctx.activity("merge", made.slug))
    later.start()
    ctx.record(3, "wait until merged", "watch", url, "--until", "merged", "--interval", "5", "--jsonl",
               expect=['"merged"'], timeout=300)
    later.join()


def notifications(ctx, daemon):
    """Step 4 on the command line: what is switched on is sent, nothing else is."""
    ctx.record(4, "notification switches", "notify", "list", expect=[r"ci_failed"])
    ctx.record(4, "switch one off and on", "notify", "set", "ci_failed", "off")
    ctx.record(4, "switch it on", "notify", "set", "ci_failed", "on")
    before = len(daemon.shown())  # the watches above notified too
    ctx.record(4, "test notification", "notify", "test")
    received = daemon.shown()[before:]
    ctx.check(len(received) == 1 and received[0].startswith("Perusal: "), f"`notify test` showed {received}")
    if not ctx.may_write():
        ctx.unchecked("WF-14 step 4: notifications of real events need writes; set PERUSAL_QA_GITHUB_WRITES=1")
        return
    made = ctx.disposable(fresh=True)
    watch = ["watch", made.url, "--once", "--jsonl"]
    ctx.record(4, "start watching", *watch, timeout=300)
    for label, switch, expected in (("on", ("new_commits", "on"), 1), ("off", ("new_commits", "off"), 0)):
        ctx.record(4, f"new commits {label}", "notify", "set", *switch)
        before = len(daemon.shown())
        ctx.activity("push-more", made.slug)
        ctx.record(4, f"watch with the event {label}", *watch, expect=[r"new_commits"], timeout=300)
        ctx.check(len(daemon.shown()) - before == expected,
                  f"with new_commits {label}: {daemon.shown()[before:]} was shown, expected {expected}")
    ctx.record(4, "event on again", "notify", "set", "new_commits", "on")
    ctx.record(4, "everything off", "notify", "set", "all", "off")
    before = len(daemon.shown())
    ctx.activity("push-more", made.slug)
    ctx.record(4, "watch with notifications off", *watch, expect=[r"new_commits"], timeout=300)
    ctx.check(len(daemon.shown()) == before, f"shown although all notifications are off: {daemon.shown()[before:]}")
    ctx.record(4, "everything on", "notify", "set", "all", "on")


def header_marks(app):
    """The runs of green in the header, left to right: the "Open" badge, then the CI icon of a passed pipeline."""
    runs = []
    for x in sorted({x for x, _ in app.image().matches(HEADER_BOX, SUCCESS, 30)}):
        if runs and x - runs[-1][-1] <= 12:
            runs[-1].append(x)
        else:
            runs.append([x])
    return runs


def breathing_icon(ctx, app, number, colour, label):
    """The icon right of the "Open" badge: it is drawn in `colour` and keeps changing."""
    gui_open(ctx, 5, f"open a {label} request", ctx.url(number), app=app)
    app.wait_for([has(HEADER_BOX, SUCCESS, "the Open badge", least=40, tolerance=30)])
    badge = header_marks(app)[0][-1]
    box = (badge + 18, HEADER_BOX[1], 36, HEADER_BOX[3])
    app.wait_for([has(box, colour, f"the {label} icon", least=10, tolerance=45)])
    ctx.screenshot(app, 5, f"{label} pipeline icon", [OVERVIEW_TAB])
    frames = set()
    for _ in range(6):
        frames.add(app.pixels(box))
        time.sleep(0.35)
    ctx.check(len(frames) > 2, f"the {label} icon does not breathe")


def icons(ctx, app):
    """Step 5: a check when done; while queued a clock and while running a spinner, both breathing."""
    gui_open(ctx, 5, "open a passed request", ctx.url(1), app=app)
    app.wait_for([has(HEADER_BOX, SUCCESS, "the Open badge and the check", least=150, tolerance=30)])
    ctx.screenshot(app, 5, "passed pipeline icon", [OVERVIEW_TAB])
    runs = header_marks(app)
    ctx.check(len(runs) == 2 and len(runs[1]) >= 10, f"no check mark beside the Open badge: {[len(r) for r in runs]}")
    breathing_icon(ctx, app, 12, MUTED, "queued")
    if ctx.forge.name == "gitlab":
        breathing_icon(ctx, app, 13, AMBER, "running")
    else:
        ctx.unchecked("WF-14 step 5: no request of the corpus on GitHub stays running; the running icon is checked on "
                      "the local GitLab")


def desktop(ctx, daemon):
    """Steps 4 and 5 in the app: it notifies of new commits, and the icon of a failed pipeline opens it."""
    app = gui_open(ctx, 5, "open the failing request in the app", ctx.url(11))
    failed = has(HEADER_BOX, DANGER, "the pipeline failed", least=40)
    ctx.screenshot(app, 5, "failed pipeline icon", [failed, OVERVIEW_TAB])
    app.click(*app.find(DANGER, HEADER_BOX))
    ctx.screenshot(app, 5, "the icon opens the pipeline", [failed])
    pipeline = f"{ctx.url(11)}/{'pipelines' if ctx.forge.name == 'gitlab' else 'checks'}"
    with open(ctx.opened) as handle:
        opened = handle.read().split()
    ctx.check(opened == [pipeline], f"the icon opened {opened}, expected {pipeline}")
    icons(ctx, app)
    app.close()
    if not ctx.may_write():
        return
    made = ctx.disposable(fresh=True)
    ctx.env["PERUSAL_POLL_SECS"] = "5"
    app = gui_open(ctx, 4, "open a request of the test's own", made.url)
    app.wait_stable(quiet=8, timeout=60)  # the first poll records where the request stands
    before = len(daemon.shown())
    ctx.activity("push-more", made.slug)
    app.wait_for([has((800, 96, 200, 40), "#292519", "the banner", least=3000)])
    app.wait_stable(quiet=4, timeout=60)
    ctx.screenshot(app, 4, "the app notices new commits", [has((800, 96, 200, 40), "#292519", "the banner",
                                                              least=3000)])
    ctx.check(len(daemon.shown()) > before, "the app sent no desktop notification of the new commits")
