"""WF-06: a very large review on the command line, then the same requests in the app, opened with `gui open`."""

import os
import time

from harness import ocr
from harness.context import workflow
from harness.hybrid import current_path, gui_open
from harness.layout import *  # noqa: F403
from pixels import at, has, lacks


TREE_PANEL = (0, 260, 380, 600)


def compressed(ctx, app):
    """Step 3 on a request with single-child folders (#7 has none): one row names the whole chain."""
    app = gui_open(ctx, 3, "open a request with single-child folders", ctx.url(24), app=app)
    app.key("o")
    app.key("t")
    ctx.screenshot(app, 3, "compressed folders", [CODE_TAB, BAR_READY])
    shown = ocr.read(app, TREE_PANEL, ctx.sandbox)
    for text in ("engine/filter/src", "services/ingest", "web/src"):
        ctx.check(text in shown, f"the app's tree does not name {text!r} in one row: {shown[:300]}")
    app.key("t")


# where the folder icon of a folder two levels down is in the tree
TREE_DEPTH = (60, 325, 30, 20)


@workflow("WF-06", forge=True)
def very_large_review(ctx):
    """Steps 1 to 4 on #7 and #6."""
    command_line(ctx)
    app = gui_open(ctx, 3, "open the huge request in the app", ctx.url(7))
    huge(ctx, app)
    large_file(ctx, app)
    compressed(ctx, app)


def timed(ctx, label, *args):
    started = time.monotonic()
    ctx.cli(*args)
    spent = time.monotonic() - started
    return f"{label}: {spent * 1000:.0f} ms", spent


def command_line(ctx):
    huge = ctx.url(7)
    cold = time.monotonic()
    ctx.record(1, "open cold", "review", "open", huge, expect=[r"10,000"], timeout=600)
    cold = time.monotonic() - cold
    again = time.monotonic()
    ctx.record(1, "open again", "review", "open", huge, expect=[r"10,000"], timeout=600)
    again = time.monotonic() - again
    ctx.record(1, "first page", "files", "--limit", "20", expect=[r"20 of 10000 shown"])
    # one folder per line, `a/b/` for single-child chains, each with its viewed count
    ctx.record(1, "tree", "files", "--tree", "--limit", "40", expect=[r"records/  588 files, 0 viewed"])
    ctx.record(1, "summary by extension", "files", "summary", "--by", "ext", expect=[r"files\s+10,000"])
    # #7 has no folder with a single child, #24 does; opened last so the large review's timings are its own
    ctx.record(1, "open 24", "review", "open", ctx.url(24), timeout=300)
    ctx.record(1, "single-child folders", "files", "--tree", expect=[r"engine/filter/src/  2 files, 0 viewed"])
    ctx.record(1, "back to the large one", "review", "open", huge, expect=[r"10,000"], timeout=600)
    listed, warm = timed(ctx, "warm `files --limit 20`", "files", "--limit", "20")
    filtered, narrowing = timed(ctx, "warm filter", "files", "--filter", "additions > 3", "--limit", "20")
    ctx.shell(1, "timings", f"echo 'cold open: {cold:.1f} s'; echo 'cached open: {again:.1f} s'; echo '{listed}'; "
              f"echo '{filtered}'")
    # the budgets are for a release build; a debug build gets ten times each. "About a second" for a cached open has
    # the calls to the host in it (head, threads), so it gets two
    slack = 1 if "release" in ctx.bin_dir else 10
    ctx.check(again < 2.0 * slack and warm < 0.2 * slack and narrowing < 0.1 * slack,
              f"a cached review is slow: cached open {again:.2f} s, {listed}, {filtered}")
    if slack > 1:
        ctx.unchecked("WF-06 timing budgets are for a release build (--bin-dir target/release)")

    ctx.record(2, "generate", "dev", "gen", "./big", "--files", "10000", "--lines", "500000", timeout=900)
    os.sync()  # the bench times the CPU: the generator's half a million lines are written out first
    time.sleep(10)
    ctx.record(2, "bench", "dev", "bench", expect_exit=0 if "release" in ctx.bin_dir else (0, 1), timeout=900)


def huge(ctx, app):
    """Step 3: list, tree, filter and go to a file."""
    app.key("o")
    ctx.screenshot(app, 3, "ten thousand files as a list", [CODE_TAB, *selected(0), BAR_READY])
    app.key("t")
    ctx.screenshot(app, 3, "as a tree", [has((10, row(0) - 10, 45, 20), AMBER, "a folder row", least=20), CODE_TAB,
                   has(TREE_DEPTH, AMBER, "a folder two levels down", least=5, tolerance=30)])
    shown = ocr.read(app, TREE_PANEL, ctx.sandbox)
    for text in ("archive", "records", "0/600", "0/588"):
        ctx.check(text in shown, f"the app's tree does not show {text!r}: {shown[:300]}")
    app.click(30, row(0))
    ctx.screenshot(app, 3, "a folder collapsed", [CODE_TAB, BAR_READY,
                   lacks(TREE_DEPTH, AMBER, "the folders under it are gone", most=0, tolerance=30)])
    app.click(30, row(0))
    app.key("t")
    app.click(700, 155)
    app.type('path ~ "record_00074"')
    app.key("Return")
    app.click(760, 700)
    ctx.screenshot(app, 3, "filtered", [*rows(1, shift=-28), CODE_TAB])  # one file: no hint about picking several
    app.click(700, 155)
    app.key("ctrl+a", "BackSpace", "Return")
    app.click(760, 700)
    app.key("ctrl+shift+p")
    app.type("record_04000")
    ctx.screenshot(app, 3, "go to file", [has((431, 130, 618, 36), "#1a2c45", "the best match is picked", least=15000)])
    app.key("Return")
    ctx.screenshot(app, 3, "went to the file", [CODE_TAB, BAR_READY])
    shown = current_path(ctx, app)
    ctx.check(shown == "records/json/shard04/record_04000.json", f"go to file landed on {shown!r}")


def large_file(ctx, app):
    """Step 4: the 50,000-line file of #6, opened in the same window."""
    app = gui_open(ctx, 4, "open the large files request", ctx.url(6), app=app)
    app.key("o")
    app.key("ctrl+shift+p")
    app.type("depot_table")
    app.key("Return")
    shown = current_path(ctx, app)
    ctx.check(shown == "data/depot_table.py", f"go to file landed on {shown!r}")
    ctx.screenshot(app, 4, "the fifty thousand line file is collapsed",
                   [has((386, 270, 744, 20), HUNK, "the collapsed note", least=9000), CODE_TAB])
    app.click(1066, 280)  # Show anyway
    app.wait_stable(quiet=4, timeout=90)
    ctx.screenshot(app, 4, "expanded", [has(DIFF, ADDED, "its changed lines", least=3000), CODE_TAB])
    top = app.pixels()
    app.click(760, 500, button=5, repeat=60)  # the wheel
    ctx.check(app.pixels() != top, "scrolling the large file changed nothing")
    ctx.screenshot(app, 4, "scrolled down", [CODE_TAB, BAR_READY])
