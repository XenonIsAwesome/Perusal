"""WF-26: settings, keys, hidden buttons, panes, text fields, the window and accounts in the desktop app."""

import time

from harness.context import workflow
from harness.layout import *  # noqa: F403
from pixels import at, has, lacks

# Settings, over a 1480x900 window.
TABS = ("appearance", "accounts", "notifications", "review", "presets", "ai", "keyboard")
THEME, THEME_FIRST, UI_FONT, FONT_FIRST = (998, 235), (920, 305), (998, 662), (920, 733)
VIM, CUSTOMIZE, TITLE_BAR = (1071, 261), (1027, 426), (1071, 534)  # with Appearance scrolled to its end
NEXT_KEY = (997, 262)
HIDE_AI, HIDE_SORT, SHOW_ALL, CUSTOMIZE_DONE = (1087, 229), (1137, 294), (1067, 781), (1174, 781)
IMPORT_ALL = (996, 257)
# The add-a-host row, and then the new host's "Paste a token". On GitLab the local host has a card of its own, and on
# GitHub the signed-in github.com card is shorter than one that offers to sign in.
HOST_ROW = {"gitlab": 670, "github": 556}
NEW_HOST_Y = {"gitlab": 690, "github": 576}
FILTER = (700, 155)
LONG_FILTER = ('additions > 0 && deletions >= 0 && path != "a" && status != "removed" && additions < 1000 && path != "'
               + "b" * 60 + '"')


# The underline of each tab, and what a picture shows where.
UNDERLINE = dict(zip(TABS, (443, 545, 647, 743, 821, 882, 949)))
ADDED_LIGHT = "#dafbe1"  # an added line in the light theme
AI_LABEL = (1270, 45, 110, 34)  # where the header's "AI review" is
FILES_AREA = (300, 300, 80, 200)  # the Files panel's right edge: the diff once the panel is narrower
ANSWER_AREA = (390, 200, 720, 590)  # the Accounts tab's list of hosts
NEXT_FIELD = (943, 245, 120, 35)  # the key button of "Next file"


def tab(name):
    return at(UNDERLINE[name], 163, ACCENT, f"the {name} tab is open")


def green_rows(least, most):
    """How much of the diff is the fill of added lines: more when the rows are taller."""
    box = (386, 270, 744, 500)
    return [has(box, ADDED_LIGHT, "the added lines", least=least),
            *([lacks(box, ADDED_LIGHT, "no larger than that", most=most)] if most else [])]


def window_buttons(app):
    """The built-in title bar's buttons at the right end of the tab strip."""
    return (app.geometry()[2] - 161, 5, 160, 26)


@workflow("WF-26", forge=True)
def settings_keys_window_and_accounts(ctx):
    """Steps 1-5 on #1. The app runs under a window manager, which step 4 needs."""
    url = ctx.url(1)
    ctx.sign_in()
    app = appearance(ctx, url)
    keys(ctx, app)
    interface(ctx, app)
    window(ctx, app)
    accounts(ctx, app)


def started(ctx, url, ready=(OVERVIEW_TAB, BAR_READY)):
    app = ctx.app(url, window_manager="openbox")
    app.wait_for(list(ready), timeout=180)
    return app


def config(ctx, key):
    return ctx.cli("config", "get", key).strip()


def to_end_of_tab(app):
    app.click(740, 600, button=5, repeat=40)  # the wheel


def appearance(ctx, url):
    """Step 1: every tab, theme, font, zoom, and what is left after a restart."""
    app = started(ctx, url)
    app.key("s")
    for number, name in enumerate(TABS, 1):
        app.key(str(number))
        ctx.screenshot(app, 1, f"tab {name}", [tab(name)])
    app.key("1")
    app.click(*THEME)
    app.type("light")
    app.click(*THEME_FIRST)
    ctx.screenshot(app, 1, "the light theme",
                   [at(443, 163, LIGHT["accent"], "the tab, in the light theme"),
                    has((870, 345, 30, 26), "#ffffff", "a light dialog", least=400)])
    app.click(*UI_FONT)
    app.type("Mono")
    app.click(*FONT_FIRST)
    ctx.screenshot(app, 1, "another font",
                   [has((870, 345, 30, 26), "#f6f8fa", "the wider font has reflowed the dialog", least=400)])
    ctx.check("Mono" in config(ctx, "ui_font"), f"the font was not saved: {config(ctx, 'ui_font')!r}")
    app.key("Escape", "o")
    ctx.screenshot(app, 1, "the diff before zoom",
                   green_rows(34000, 37500))
    app.key("ctrl+equal", "ctrl+equal")
    ctx.screenshot(app, 1, "zoomed in",
                   green_rows(41000, 0))
    app.key("ctrl+minus")
    ctx.screenshot(app, 1, "zoomed out one step",
                   green_rows(38000, 41000))
    app.key("ctrl+0")
    ctx.screenshot(app, 1, "zoom reset",
                   green_rows(34000, 37500))
    app.close()
    ctx.check(config(ctx, "theme") == "light", f"theme: {config(ctx, 'theme')!r}")
    app = started(ctx, url, [at(455, 221, LIGHT["accent"], "Overview, in the light theme")])
    ctx.screenshot(app, 1, "still light after a restart",
                   [has((0, 400, 370, 200), "#f6f8fa", "a light Files panel", least=60000),
                    at(455, 221, LIGHT["accent"], "Overview")])
    ctx.check("Mono" in config(ctx, "ui_font"), "the font was lost with the restart")
    app.key("s")
    app.click(*THEME)
    app.type("dark")
    app.click(*THEME_FIRST)
    app.click(UI_FONT[0], UI_FONT[1] + 18)  # the wider font has pushed the row down
    app.type("Default")
    app.click(FONT_FIRST[0], FONT_FIRST[1] + 18)  # the later steps click where things are with the default font
    ctx.check(config(ctx, "ui_font") in ("", "\"\""), f"the default font is not back: {config(ctx, 'ui_font')!r}")
    app.key("Escape")
    ctx.screenshot(app, 1, "dark and the default font again",
                   [has((0, 400, 370, 200), SURFACE, "a dark Files panel", least=60000), OVERVIEW_TAB])
    return app


def keys(ctx, app):
    """Step 2: rebind a key, the shortcut list, the palette, the vim preset."""
    app.key("s", "7")
    app.click(*NEXT_KEY)
    ctx.screenshot(app, 2, "waiting for the new key",
                   [has(NEXT_FIELD, ACCENT, "the key button is waiting", least=150)])
    app.key("e")
    ctx.screenshot(app, 2, "next file is e",
                   [tab("keyboard"), lacks(NEXT_FIELD, ACCENT, "it is done"),
                    has((1045, 250, 30, 25), "#8d96a0", "the button that undoes the change", least=8)])
    app.key("Escape", "o")
    app.key("e")
    ctx.screenshot(app, 2, "e moves to the next file",
                   [*selected(1), CODE_TAB])
    app.type("?")
    ctx.screenshot(app, 2, "the shortcut list",
                   [has((440, 100, 30, 25), ACCENT, "the list of shortcuts", least=20, tolerance=10)])
    app.key("Escape", "ctrl+p")
    ctx.screenshot(app, 2, "the command palette",
                   [has((480, 140, 500, 25), "#1a2c45", "the first command is picked", least=8000)])
    app.key("Escape", "s", "1")
    to_end_of_tab(app)
    app.click(*VIM)
    ctx.screenshot(app, 2, "the vim preset on",
                   [has((1055, 250, 35, 22), "#3fb950", "the switch is on", least=200, tolerance=10)])
    app.key("Escape", "k")
    ctx.screenshot(app, 2, "k moves to the file before",
                   [*selected(0), CODE_TAB])
    app.key("s")
    app.click(*VIM)
    app.key("Escape")


def interface(ctx, app):
    """Step 3: hidden buttons, pane sizes, a text field. The pointer's shape is not in a picture of the window."""
    ctx.unchecked("WF-26 step 3 cursor shapes: a picture of the app's window has no pointer")
    app.key("s", "1")
    to_end_of_tab(app)
    app.click(*CUSTOMIZE)
    app.click(*HIDE_AI)
    app.click(*HIDE_SORT)
    app.move(740, 781)
    ctx.screenshot(app, 3, "two buttons hidden in the preview",
                   [has((461, 276, 558, 384), SURFACE, "the preview of the review", least=20000)])
    app.click(*CUSTOMIZE_DONE)
    app.key("Escape")
    ctx.screenshot(app, 3, "the review without them",
                   [lacks(AI_LABEL, "#e6edf3", "no AI review button", most=15), BAR_READY])
    app.key("s")
    to_end_of_tab(app)
    app.click(*CUSTOMIZE)
    app.click(*SHOW_ALL)
    app.click(*CUSTOMIZE_DONE)
    app.key("Escape")
    ctx.screenshot(app, 3, "shown again",
                   [has(AI_LABEL, "#e6edf3", "the AI review button is back", least=28), BAR_READY])
    app.drag((382, 500), (300, 500))
    app.drag((1138, 500), (1080, 500))
    ctx.screenshot(app, 3, "both sidebars resized",
                   [has(FILES_AREA, BG, "the diff reaches further left", least=5000)])
    app.drag((300, 500), (382, 500))
    app.drag((1080, 500), (1138, 500))
    app.click(*FILTER)
    app.type(LONG_FILTER)
    ctx.screenshot(app, 3, "a long filter scrolls",
                   [has((17, 137, 1350, 38), ACCENT, "the focused filter box", least=1500, tolerance=8)])
    app.key("Home")
    app.drag((60, FILTER[1]), (220, FILTER[1]))
    ctx.screenshot(app, 3, "a selection with the mouse",
                   [has((60, 142, 160, 26), "#1e3f6c", "the selected text", least=1500)])
    app.key("ctrl+a", "BackSpace")
    app.click(700, 520)
    ctx.screenshot(app, 3, "clicking away leaves the field",
                   [lacks((17, 137, 1350, 38), ACCENT, "no focus ring", tolerance=8)])


def window(ctx, app):
    """Step 4, on openbox: the built-in title bar off and on, move, maximize, minimize, resize."""
    x, y, width, height = app.geometry()
    app.drag_window((900, 17), (-40, -30))
    moved = app.geometry()
    ctx.check(moved[0] < x and moved[1] < y, f"dragging the tab strip did not move the window: {(x, y)} -> {moved[:2]}")
    app.drag_window((moved[2] - 2, 450), (-120, 0))
    narrow = app.geometry()
    ctx.check(narrow[2] < width - 80, f"dragging the right edge did not resize: {width} -> {narrow[2]}")
    ctx.screenshot(app, 4, "moved and narrower",
                   [has(window_buttons(app), "#e6edf3", "the window buttons at the new edge", least=5, tolerance=30)])
    app.double_click(700, 17)
    big = app.geometry()
    ctx.check(big[2] > width, f"double click did not maximize: {big}")
    ctx.screenshot(app, 4, "maximized by a double click",
                   [has(window_buttons(app), "#e6edf3", "the window buttons at the screen's edge", least=5,
                        tolerance=30)])
    app.click(big[2] - 69, 17)
    ctx.check(app.geometry()[2] == narrow[2], f"the restore button did not restore: {app.geometry()}")
    app.click(narrow[2] - 69, 17)
    ctx.check(app.geometry()[2] > width, "the maximize button did not maximize")
    app.click(app.geometry()[2] - 69, 17)
    app.click(narrow[2] - 115, 17, settle=False)
    time.sleep(2)
    ctx.check(not app.mapped(), "the minimize button did not minimize")
    app.activate()
    ctx.check(app.mapped(), "the window did not come back")
    ctx.screenshot(app, 4, "back from minimized",
                   [has(window_buttons(app), "#e6edf3", "drawn again", least=5, tolerance=30), CODE_TAB])
    left = (app.geometry()[2] - 1480) // 2  # the dialog stays in the middle
    app.key("s", "1")
    to_end_of_tab(app)
    app.click(TITLE_BAR[0] + left, TITLE_BAR[1])
    app.key("Escape")
    ctx.screenshot(app, 4, "without the built-in title bar",
                   [lacks(window_buttons(app), "#e6edf3", "no window buttons of its own", tolerance=30),
                    CODE_TAB])
    ctx.check(config(ctx, "custom_titlebar") == "false", "the setting was not saved")
    app.key("s")
    to_end_of_tab(app)
    app.click(TITLE_BAR[0] + left, TITLE_BAR[1])
    app.key("Escape")
    ctx.screenshot(app, 4, "the built-in title bar is back",
                   [has(window_buttons(app), "#e6edf3", "the window buttons", least=5, tolerance=30)])
    app.drag_window((app.geometry()[2] - 2, 450), (1480 - app.geometry()[2], 0))


def accounts(ctx, app):
    """Step 5: a host with a pasted token, then everything `gh` and `glab` are signed in to. Both are scripts."""
    ctx.script("gh", """case "$1 $2" in
"auth status") printf 'ghe.qa.invalid\\n  - Logged in to ghe.qa.invalid account qa\\n';;
"auth token") echo ghp_qafaketoken0123456789;;
esac
""")
    ctx.script("glab", "printf 'gitlab.qa.invalid\\n  - Logged in to gitlab.qa.invalid as qa\\n"
                       "  - Token: glpat-qafaketoken0123456789\\n'\n")
    app.key("s", "2")
    ctx.screenshot(app, 5, "accounts",
                   [tab("accounts"), lacks(ANSWER_AREA, DANGER, "no token problem", tolerance=40)])
    row, button = HOST_ROW[ctx.forge.name], NEW_HOST_Y[ctx.forge.name]
    app.click(600, row)
    app.type("git.qa.invalid")
    app.click(969, row)  # GitLab
    app.click(1049, row)  # Add
    ctx.screenshot(app, 5, "a host is added",
                   [tab("accounts"), has((405, button - 16, 139, 33), BORDER, "the new host's buttons", least=200),
                    lacks(ANSWER_AREA, DANGER, "not signed in is not a problem", tolerance=40)])
    ctx.check("git.qa.invalid" in {h["host"] for h in ctx.cli_json("host", "list")}, "the host was not saved")
    app.click(474, button)  # Paste a token
    app.type("glpat-qapastedtoken01234567")
    app.key("Return")
    ctx.screenshot(app, 5, "the token is saved",
                   [has(ANSWER_AREA, DANGER, "the made-up host cannot be reached", least=300, tolerance=40)])
    app.click(*IMPORT_ALL)
    app.wait_stable(quiet=4, timeout=90)
    to_end_of_tab(app)
    ctx.screenshot(app, 5, "gh and glab logins imported",
                   [has(ANSWER_AREA, DANGER, "three unreachable hosts", least=1200, tolerance=40),
                    has((390, 720, 720, 60), SUCCESS, "the notice of the import", least=100, tolerance=30)])
    hosts = {h["host"] for h in ctx.cli_json("host", "list")}
    for host in ("git.qa.invalid", "ghe.qa.invalid", "gitlab.qa.invalid"):
        ctx.check(host in hosts, f"{host} is not among the hosts: {sorted(hosts)}")
