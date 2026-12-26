"""WF-07: noisy, very large, odd and binary files, read on the command line and then in the app."""

from harness.context import workflow
from harness.hybrid import gui_open
from harness.layout import *  # noqa: F403
from pixels import at, has, lacks

COLLAPSED = has((386, 270, 744, 20), HUNK, "the collapsed note", least=9000)
NO_LINES = lacks((386, 295, 744, 450), ADDED, "no lines yet")
SHOW_ANYWAY = (1066, 280)


@workflow("WF-07", forge=True)
def odd_and_noisy_files(ctx):
    """Steps 1 to 4 on #6, #21, #22, #5 and #4."""
    command_line(ctx)
    desktop(ctx)


def opened(ctx, step, number):
    ctx.record(step, f"review open {number}", "review", "open", ctx.url(number), timeout=300)


def paths(ctx, *args):
    return {f["path"] for f in ctx.cli_json("files", *args)}


def command_line(ctx):
    opened(ctx, 1, 6)
    big = {"data/depot_table.py", "data/events.csv"}
    ctx.record(1, "over one megabyte", "files", "--filter", "size > 1000000", expect=sorted(big))
    ctx.record(1, "without noisy", "files", "--exclude-noisy", absent=sorted(big))
    ctx.record(1, "placeholder over five megabytes", "diff", "data/events.csv", expect=[r"too large to show as lines"])
    ctx.record(1, "rows left out", "diff", "data/rewrite_me.py", "--max-lines", "50", expect=[r"rows were left out"])
    ctx.record(1, "first lines", "cat", "data/depot_table.py", "--lines", "1-20", expect=[r"ROW_00000"])
    listed = {f["path"]: f for f in ctx.cli_json("files")}
    ctx.check(paths(ctx, "--filter", "size > 1000000") == big, "`size > 1000000` is not the two big files")
    ctx.check(all(listed[p]["noisy"] and listed[p]["size"] > 1_000_000 for p in big), f"not noisy: {listed}")

    opened(ctx, 2, 21)
    noisy = ["Cargo.lock", "vendor/geo/geo.py", "web/dist/bundle.js", "web/package-lock.json", "web/public/app.js.map",
             "web/public/app.min.js"]
    ctx.record(2, "all files", "files", expect=noisy)
    ctx.record(2, "without noisy", "files", "--exclude-noisy", absent=noisy)
    ctx.check(paths(ctx) - paths(ctx, "--exclude-noisy") == set(noisy), "other files than these are noisy")

    opened(ctx, 3, 22)
    ctx.record(3, "odd files", "diff", "--all", "--max-lines", "0",
               expect=[r"file with spaces\.txt", r"Überblick", r"config/empty\.keep", r"tools/deploy\.sh"])
    opened(ctx, 3, 5)
    ctx.record(3, "binary files", "diff", "--all", "--max-lines", "0",
               expect=[r"(?i)binary", r"assets/poster\.png", r"[0-9.]+ [KM]B"])
    opened(ctx, 3, 4)
    ctx.record(3, "renames", "diff", "--all", "--max-lines", "0",
               # read from the old name: only the lines that changed are counted, or nothing at all
               expect=[r"gateway/routes\.go\s+renamed from gateway/router\.go\s+\+2 -2",
                       r"renamed from docs/guide\.md, content unchanged",
                       r"services/pricing/rates\.py\s+renamed from services/ingest/rates\.py"])


def go_to(app, name):
    app.key("ctrl+shift+p")
    app.type(name)
    app.key("Return")


def desktop(ctx):
    """Step 4: the same requests in one window, and a collapsed file expanded."""
    app = gui_open(ctx, 4, "open the large files request in the app", ctx.url(6))
    app.key("o")
    go_to(app, "depot_table")
    ctx.screenshot(app, 4, "a very large file starts collapsed", [COLLAPSED, CODE_TAB])
    app.click(*SHOW_ANYWAY)
    ctx.screenshot(app, 4, "expanded", [has(DIFF, ADDED, "its changed lines", least=3000), CODE_TAB])
    go_to(app, "events")
    ctx.screenshot(app, 4, "a file over five megabytes starts collapsed", [COLLAPSED, NO_LINES])
    gui_open(ctx, 4, "open the noisy files request", ctx.url(21), app=app)
    app.key("o")
    go_to(app, "Cargo.lock")
    ctx.screenshot(app, 4, "a lockfile starts collapsed", [COLLAPSED, NO_LINES])
    app.click(*SHOW_ANYWAY)
    ctx.screenshot(app, 4, "the lockfile expanded", [has(DIFF, ADDED, "its lines", least=100000)])

    gui_open(ctx, 4, "open the binary files request", ctx.url(5), app=app)
    app.key("o")
    go_to(app, "logo.png")
    ctx.screenshot(app, 4, "a picture before and after", [
        has((386, 270, 370, 260), "#102030", "the old logo on the left", least=1000),
        has((760, 270, 370, 260), "#b4283c", "the new logo on the right", least=3000)])
    go_to(app, "firmware")
    ctx.screenshot(app, 4, "a binary file", [has((386, 270, 744, 22), HUNK, "a note instead of lines", least=9000)])

    gui_open(ctx, 4, "open the odd files request", ctx.url(22), app=app)
    app.key("o")
    go_to(app, "file with spaces")
    ctx.screenshot(app, 4, "a name with spaces", [has(DIFF, ADDED, "its line", least=3000), CODE_TAB])
    go_to(app, "long-line")
    ctx.screenshot(app, 4, "a very long line", [has(DIFF, ADDED, "the line", least=3000), CODE_TAB])
    go_to(app, "deploy.sh")
    ctx.screenshot(app, 4, "a mode change says so", [has((386, 270, 744, 20), HUNK, "a note, not an empty panel",
                                                          least=9000), CODE_TAB])
