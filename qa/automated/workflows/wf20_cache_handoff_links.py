"""WF-20: the cache and database commands after a huge review, `gui open` and `gui refresh` with and without a running
app, and the `perusal://` link the browser extension's button holds, run through the registered handler."""

import os
import shutil
import subprocess

from harness.context import workflow
from harness.hybrid import gui_open, gui_refresh, settled
from harness.layout import *  # noqa: F403
from pixels import at, has, lacks

DAYS = 5 * 24 * 3600


@workflow("WF-20", forge=True)
def cache_handoff_and_deep_links(ctx):
    """Steps 1 to 3 on #7 and #1."""
    huge, small = ctx.url(7), ctx.url(1)
    cache_and_database(ctx, huge, small)
    handoff(ctx, huge, small)
    link(ctx, huge, small)


def cache_and_database(ctx, huge, small):
    """Step 1."""
    ctx.record(1, "open the huge request", "review", "open", huge, expect=[r"10,000 files"], timeout=600)
    ctx.record(1, "open a small one", "review", "open", small, expect=[r"opened review"], timeout=300)
    # clones nobody uses, idle for five days: what `prune` is for
    cache = os.path.join(ctx.env["PERUSAL_HOME"], "cache")
    orphan = os.path.join(cache, "git.qa.invalid__nobody__uses-this")
    subprocess.run(["git", "init", "-q", "--bare", orphan], check=True)
    for folder, subfolders, names in os.walk(cache, topdown=False):
        for name in [*names, *subfolders]:
            path = os.path.join(folder, name)
            then = os.stat(path, follow_symlinks=False).st_mtime - DAYS
            os.utime(path, (then, then), follow_symlinks=False)
    listed = ctx.cli_json("cache", "list")
    ctx.record(1, "what the cache holds", "cache", "list", expect=[r"#2 #1|#1 #2"])
    used = [e for e in listed if e["reviews"]]
    ctx.check(used and max(listed, key=lambda e: e["bytes"]) == used[0] and sorted(used[0]["reviews"]) == [1, 2],
              f"the huge review's clone is not the largest entry: {listed}")
    ctx.record(1, "where it is", "cache", "path", expect=[r"cache", r"snapshots"])
    ctx.record(1, "what pruning would remove", "cache", "prune", "--older-than", "1d", "--dry-run",
               expect=[r"would remove 1 entr", r"uses-this"], absent=[r"perusal-corpus\s"])
    ctx.record(1, "prune it", "cache", "prune", "--older-than", "1d", "--yes", expect=[r"uses-this"])
    ctx.check(not os.path.exists(orphan) and os.path.exists(used[0]["path"]),
              "prune did not remove exactly what no review uses")
    ctx.record(1, "where the database is", "db", "path", expect=[r"\.sqlite"])
    ctx.record(1, "what is in it", "db", "stats", expect=[r"reviews\s+2"])
    ctx.record(1, "compact it", "db", "vacuum", "--yes", expect=[r"compacted"])


def handoff(ctx, huge, small):
    """Step 2: with no app `gui open` starts it; a running one is told of drafts and of another review."""
    app = gui_open(ctx, 2, "no app running: gui open starts one", small)
    ctx.screenshot(app, 2, "started on the small request", [OVERVIEW_TAB, BAR_READY, lacks((1140, 50, 90, 26), ACCENT,
                                                            "no draft yet", most=4, tolerance=40)])
    ctx.record(2, "add a draft from the command line", "comment", "add", "QA: added while the app is open.", "-r",
               small, expect=[r"draft"])
    gui_refresh(ctx, 2, "tell the app", app)
    ctx.screenshot(app, 2, "the draft is there without a restart", [ONE_DRAFT, BAR_READY])
    ctx.record(2, "no compacting under a running app", "db", "vacuum", "--yes", expect_exit=2, expect=[r"in use"])
    gui_open(ctx, 2, "open another in the running app", huge, app=app, timeout=600)
    app.key("o")
    ctx.screenshot(app, 2, "the huge request in a second tab", [CODE_TAB, BAR_READY,
                   badge(0, SUCCESS, "its files are listed, the lockfile first")], timeout=120)
    app.close()


def link(ctx, huge, small):
    """Step 3: the link of the extension's button (made by the extension's own code), through the handler `gui
    register` wrote. Clicking the button in a browser needs a person."""
    env = ctx.gui_env()
    env["XDG_DATA_HOME"] = os.path.join(ctx.sandbox, "share")
    ctx.record(3, "register the link handler", "gui", "register", env=env, expect=[r"perusal:// handler"])
    entry = os.path.join(env["XDG_DATA_HOME"], "applications", "perusal.desktop")
    with open(entry) as handle:
        keys = dict(line.rstrip("\n").split("=", 1) for line in handle if "=" in line)
    ctx.check(keys["MimeType"] == "x-scheme-handler/perusal;" and keys["Exec"].endswith(" %u"), f"entry: {keys}")
    program = keys["Exec"][:-len(" %u")]
    host = small.split("/")[2].split(":")[0]
    detect = os.path.join(os.path.dirname(__file__), "..", "..", "..", "extension", "detect.js")
    script = (f"console.log(require('{os.path.abspath(detect)}').detect(process.argv[1], "
              f"{{'{host}': '{ctx.forge.name}'}}))")
    links = {}
    for name, url in (("small", small), ("huge", huge)):
        out = ctx.terminal(3, f"the button's link for the {name} request", ["node", "-e", script, url],
                           expect=[r"perusal://open\?url=https%3A"])
        links[name] = next(line for line in out.split() if line.startswith("perusal://"))
    # no app is running: the handler starts it
    ctx.shell(3, "click the link with no app running", f"setsid -f {program} '{links['small']}' </dev/null >/dev/null 2>&1",
              env=env)
    app = ctx.started_app()
    settled(app)
    ctx.screenshot(app, 3, "the link opened the request", [OVERVIEW_TAB, BAR_READY, ONE_DRAFT])
    # one is running: the handler hands the link over and ends
    # one is running: the button in a real browser; the browser hands its link to the registered handler
    click_button(ctx, env, huge)
    app.wait_stable(quiet=4, timeout=600)
    app.wait_for([BAR_READY], timeout=600)
    app.key("o")
    ctx.screenshot(app, 3, "the running app opened it", [CODE_TAB, BAR_READY,
                   badge(0, SUCCESS, "the huge request's files")], timeout=120)
    app.close()


def click_button(ctx, env, url):
    """The extension as `extension/build.sh` makes it, in Chromium, on the request's address. The browser opens the
    link with the system's `xdg-open`, which finds the handler `gui register` wrote: nothing here is faked."""
    repo = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "..")
    copy = os.path.join(ctx.sandbox, "extension")
    shutil.copytree(os.path.join(repo, "extension"), copy, ignore=shutil.ignore_patterns("dist"))
    subprocess.run(["bash", os.path.join(copy, "build.sh")], check=True, capture_output=True, timeout=120)
    browsers = os.environ.get("PLAYWRIGHT_BROWSERS_PATH") or os.path.expanduser("~/.cache/ms-playwright")
    modules = subprocess.run(["npm", "root", "-g"], check=True, capture_output=True, text=True).stdout.strip()
    # the real xdg-open, not the one that only writes down what the app wanted opened
    path = f"{ctx.bin_dir}{os.pathsep}{os.environ['PATH']}"
    script = os.path.join(repo, "qa", "automated", "harness", "browser.js")
    ctx.shell(3, "click the extension's button in a browser",
              f"node {script} {copy}/dist/chromium {ctx.sandbox}/browser-profile '{url}' {ctx.forge.name}",
              # CHROMIUM_KEEP_HOME: some machines wrap Chromium to give it a home of its own, where the handler is not
              env=dict(env, PATH=path, NODE_PATH=modules, PLAYWRIGHT_BROWSERS_PATH=browsers, CHROMIUM_KEEP_HOME="1"),
              expect=[r"button: Open in Perusal -> perusal://open\?url=https%3A"], timeout=180)
