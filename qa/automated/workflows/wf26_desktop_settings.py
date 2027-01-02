"""WF-26: settings, keys, hidden buttons, panes, text fields, the window and accounts in the desktop app."""

import time

from harness import cursor
from harness.context import workflow
from harness.layout import *  # noqa: F403
from pixels import at, has, lacks

# Settings, over a 1480x900 window.
TABS = ("appearance", "accounts", "notifications", "review", "presets", "ai", "keyboard")
THEME, THEME_FIRST = (998, 393), (920, 463)  # under the Buttons section
UI_FONT, FONT_FIRST = (998, 540), (920, 611)  # with Appearance scrolled by FONTS_SCROLL wheel steps
FONTS_SCROLL = 4
VIM, CUSTOMIZE, TITLE_BAR = (1071, 261), (1027, 426), (1071, 534)  # with Appearance scrolled to its end
NEXT_KEY = (997, 262)
HIDE_AI, HIDE_SORT, SHOW_ALL, CUSTOMIZE_DONE = (1087, 229), (1137, 294), (1067, 781), (1174, 781)
IMPORT_ALL = (996, 257)
# The add-a-host row, and then the new host's "Paste a token". On GitLab the local host has a card of its own, and on
# GitHub the signed-in github.com card is shorter than one that offers to sign in.
HOST_ROW = {"gitlab": 670, "github": 556}
NEW_HOST_Y = {"gitlab": 690, "github": 576}
FILTER = (700, 155)
# wider than the box, ending in blanks that only show once the field has scrolled to its end
LONG_FILTER = ('additions > 0 && deletions >= 0 && path != "a" && status != "removed" && additions < 1000 && path != "'
               + "b" * 60 + '"' + " " * 60)
TEXT = "#e6edf3"
FILTER_END = (900, 147, 250, 18)
FILTER_START = (60, 147, 400, 18)
DIVIDER, PANE_DIVIDER_LOW = "#262b33", (1295, 630, 30, 40)
CODE_FONT = (998, 598)  # under the UI font, with the default fonts


# The underline of each tab, and what a picture shows where.
UNDERLINE = dict(zip(TABS, (443, 545, 647, 743, 821, 882, 949)))
ADDED_LIGHT = "#dafbe1"  # an added line in the light theme
AI_LABEL = (1270, 45, 110, 34)  # where the header's "AI review" is
SORT_ROOM = (1285, 148, 40, 16)  # the filter box only reaches here without the Sort button
RIGHT_EDGE = (1090, 600, 40, 200)  # the diff's right end, the right panel's once it is wider
TAB_BODY = (391, 200, 700, 590)  # under the settings tabs
# the end of line 19: text with the default code font, bare added fill with a narrower one
LINE_END = (1010, 371, 110, 18)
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
    app = interface(ctx, app)
    window(ctx, app)
    accounts(ctx, app)


def started(ctx, url, ready=(OVERVIEW_TAB, BAR_READY)):
    app = ctx.app(url, window_manager="openbox")
    app.wait_for(list(ready), timeout=180)
    return app


def config(ctx, key):
    return ctx.cli("config", "get", key).strip()


def to_fonts(app):
    """Appearance scrolled so that the font rows and their dropdowns are in view."""
    app.click(740, 600, button=4, repeat=40)
    app.click(740, 600, button=5, repeat=FONTS_SCROLL)


def to_end_of_tab(app):
    app.click(740, 600, button=5, repeat=40)  # the wheel


def appearance(ctx, url):
    """Step 1: every tab, theme, font, zoom, and what is left after a restart."""
    app = started(ctx, url)
    app.key("s")
    for number, name in enumerate(TABS, 1):
        app.key(str(number))
        ctx.screenshot(app, 1, f"tab {name}",
                       [tab(name), lacks(TAB_BODY, SURFACE, "the tab has content", most=700 * 590 - 5000)])
    app.key("1")
    app.click(*THEME)
    app.type("light")
    app.click(*THEME_FIRST)
    ctx.screenshot(app, 1, "the light theme",
                   [at(443, 163, LIGHT["accent"], "the tab, in the light theme"),
                    has((700, 283, 30, 26), "#ffffff", "a light preview box", least=400)])
    to_fonts(app)
    app.click(*UI_FONT)
    app.type("Mono")
    app.click(*FONT_FIRST)
    ctx.screenshot(app, 1, "another font",
                   [has((700, 474, 30, 14), "#ffffff", "the wider font has made the themes box taller", least=300)])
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
    # zoom is for the session only (DECISIONS.md): the rows are their usual height again
    app.key("o")
    ctx.screenshot(app, 1, "zoom is not kept over a restart", green_rows(34000, 37500))
    app.key("o")
    ctx.screenshot(app, 1, "still light after a restart",
                   [has((0, 400, 370, 200), "#f6f8fa", "a light Files panel", least=60000),
                    at(455, 221, LIGHT["accent"], "Overview")])
    ctx.check("Mono" in config(ctx, "ui_font"), "the font was lost with the restart")
    app.key("s")
    app.click(*THEME)
    app.type("dark")
    app.click(*THEME_FIRST)
    to_fonts(app)
    app.click(UI_FONT[0], UI_FONT[1] + 18)  # the wider font has pushed the row down
    app.type("Default")
    app.click(FONT_FIRST[0], FONT_FIRST[1] + 18)  # the later steps click where things are with the default font
    ctx.check(config(ctx, "ui_font") in ("", "\"\""), f"the default font is not back: {config(ctx, 'ui_font')!r}")
    app.click(*CODE_FONT)
    app.type("DejaVu Serif")
    app.click(CODE_FONT[0] - 78, CODE_FONT[1] + 70)
    app.key("Escape", "o")
    ctx.screenshot(app, 1, "another code font",
                   [has(LINE_END, "#12261e", "the narrower font ends the line sooner", least=110 * 18), CODE_TAB])
    ctx.check("Serif" in config(ctx, "code_font"), f"the code font was not saved: {config(ctx, 'code_font')!r}")
    app.key("o", "s")
    to_fonts(app)
    app.click(*CODE_FONT)
    app.type("Default")
    app.click(CODE_FONT[0] - 78, CODE_FONT[1] + 70)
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
    app.key("Escape")
    footer(ctx, app)
    app.key("s", "1")
    to_end_of_tab(app)
    app.click(*VIM)
    ctx.screenshot(app, 2, "the vim preset on",
                   [has((1055, 250, 35, 22), "#3fb950", "the switch is on", least=200, tolerance=10)])
    app.key("Escape", "e", "k")  # forward with the rebound key, back with vim's
    ctx.screenshot(app, 2, "k moves to the file before",
                   [*selected(0), CODE_TAB])
    app.key("s", "1")
    to_end_of_tab(app)
    app.click(*VIM)
    ctx.screenshot(app, 2, "the vim preset off",
                   [lacks((1055, 250, 35, 22), "#3fb950", "the switch is off", tolerance=10)])
    ctx.check(config(ctx, "vim_keys") == "false", f"the vim preset is still on: {config(ctx, 'vim_keys')!r}")
    app.key("Escape")


def footer(ctx, app):
    """The other shortcuts the footer lists (`e`, `p`, `o` and `s` are used above and below)."""
    app.key("p")
    ctx.screenshot(app, 2, "p moves to the file before", [*selected(0), CODE_TAB])
    app.key("v")
    ctx.screenshot(app, 2, "v marks viewed",
                   [has((100, 90, 1300, 40), SUCCESS, "the progress bar moved", least=2000, tolerance=30),
                    has(BAR, SUCCESS, "the eye is on", least=300, tolerance=30)])
    app.key("v")
    app.key("Return")
    ctx.screenshot(app, 2, "enter goes to the next batch", [*selected(1), CODE_TAB])
    app.key("u")
    ctx.screenshot(app, 2, "u splits the diff",
                   [has((386, 270, 370, 300), REMOVED, "the old side is on the left", least=3000),
                    has((762, 270, 368, 300), ADDED, "the new side is on the right", least=3000),
                    lacks((386, 270, 370, 300), ADDED, "nothing added on the left", most=200)])
    app.key("u")
    app.key("BackSpace")
    app.key("t")
    ctx.screenshot(app, 2, "t shows the tree",
                   [has((30, 262, 40, 20), AMBER, "a folder row", least=5, tolerance=30)])
    app.key("t")
    app.key("g")
    ctx.screenshot(app, 2, "g toggles grouping",
                   [has((760, 270, 360, 300), REMOVED, "both files of the group are shown", least=1000)])
    app.key("g")
    app.key("slash")
    ctx.screenshot(app, 2, "slash focuses the filter",
                   [has((16, 137, 1340, 38), ACCENT, "the filter box has the keyboard", least=1500, tolerance=8)])
    app.click(700, 520)
    app.click(560, 340)  # a line of the diff
    app.key("c")
    ctx.screenshot(app, 2, "c comments on the line",
                   [has((390, 800, 740, 70), BUTTON, "the composer", least=1500)])
    app.key("Escape")
    app.click(560, 340)
    app.key("a")
    ctx.screenshot(app, 2, "a asks the AI",
                   [has((1145, 800, 330, 50), BUTTON, "the question box", least=300),
                    has((1145, 800, 330, 50), ACCENT, "has the keyboard", least=150, tolerance=10)])
    app.key("Escape", "Escape")
    app.click(1178, 221)  # the Review tab of the right panel
    app.key("f")
    ctx.screenshot(app, 2, "f finishes the review",
                   [has((461, 276, 558, 384), BUTTON, "Post review", least=2000)])
    app.key("Escape")
    app.key("s")
    ctx.screenshot(app, 2, "s opens settings",
                   [tab("appearance")])
    app.key("Escape")
    app.key("Escape")
    ctx.screenshot(app, 2, "escape goes home",
                   [has((0, 33, 88, 3), ACCENT, "Home is the open tab", least=150)])
    app.click(196, 17)  # back to the review's tab
    ctx.unchecked("WF-26 step 2: the footer's m (Markdown) is pressed in WF-23, this request has no Markdown file")


def cursors(ctx, app):
    """The pointer over each kind of thing, asked of the X server: no picture of the window has it."""
    spots = {"over nothing": (700, 650), "over a text field": (600, 155), "over a button": (862, 827),
             "over a sidebar's edge": (382, 500), "over the pane divider": (1310, 527)}
    shapes = {}
    for name, point in spots.items():
        app.move(*point)
        time.sleep(0.5)
        shapes[name] = cursor.shape(app.env["DISPLAY"])
    ctx.check(len(set(shapes.values())) == len(shapes), f"the pointer does not change as it should: {shapes}")
    app.move(*spots["over nothing"])
    time.sleep(0.5)
    ctx.check(cursor.shape(app.env["DISPLAY"]) == shapes["over nothing"], "the pointer did not change back")


def interface(ctx, app):
    """Step 3: hidden buttons, pane sizes, a text field, the pointer's shape."""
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
                   [lacks(AI_LABEL, "#e6edf3", "no AI review button", most=15),
                    has(SORT_ROOM, SURFACE, "no Sort button: the filter box is longer", least=600), BAR_READY])
    app.key("s")
    to_end_of_tab(app)
    app.click(*CUSTOMIZE)
    app.click(*SHOW_ALL)
    app.click(*CUSTOMIZE_DONE)
    app.key("Escape")
    ctx.screenshot(app, 3, "shown again",
                   [has(AI_LABEL, "#e6edf3", "the AI review button is back", least=28),
                    lacks(SORT_ROOM, SURFACE, "and Sort", most=40), BAR_READY])
    cursors(ctx, app)
    app.key("s")
    to_end_of_tab(app)
    app.click(*CUSTOMIZE)
    app.click(*HIDE_AI)
    app.click(*HIDE_SORT)
    app.click(*CUSTOMIZE_DONE)
    app.key("Escape")
    app.drag((382, 500), (300, 500))
    app.drag((1138, 500), (1080, 500))
    ctx.screenshot(app, 3, "both sidebars resized",
                   [has(FILES_AREA, BG, "the diff reaches further left", least=5000),
                    has(RIGHT_EDGE, SURFACE, "the right panel reaches further left", least=7000)])
    app.drag((1310, 527), (1310, 650))  # the pane divider between Commits and Drafts
    app.move(760, 700)  # a hovered divider is highlighted
    ctx.screenshot(app, 3, "the commits pane made taller",
                   [has(PANE_DIVIDER_LOW, DIVIDER, "the divider moved down", least=90, tolerance=3),
                    lacks((1295, 515, 30, 25), DIVIDER, "and left where it was", most=0, tolerance=3)])
    app.close()
    ctx.check(config(ctx, "left_width") != "380" and config(ctx, "right_width") != "340",
              "the panel widths were not saved")
    app = started(ctx, ctx.url(1), [BAR_READY])  # on the file it was left on
    ctx.screenshot(app, 3, "widths and hidden buttons after a restart",
                   [has(FILES_AREA, BG, "the Files panel is still narrow", least=5000),
                    lacks(AI_LABEL, "#e6edf3", "AI review is still hidden", most=15), has(SORT_ROOM, SURFACE, "Sort is still hidden", least=600), has(RIGHT_EDGE, SURFACE, "the right panel is still wide",
                    least=7000)])
    app.drag((300, 500), (382, 500))
    app.drag((1080, 500), (1138, 500))
    app.key("s")
    to_end_of_tab(app)
    app.click(*CUSTOMIZE)
    app.click(*SHOW_ALL)
    app.click(*CUSTOMIZE_DONE)
    app.key("Escape")
    app.click(*FILTER)
    app.type(LONG_FILTER)
    ctx.screenshot(app, 3, "a long filter scrolls",
                   [has((17, 137, 1350, 38), ACCENT, "the focused filter box", least=1500, tolerance=8),
                    lacks(FILTER_END, TEXT, "scrolled to the blank end of the text", tolerance=40),
                    has(FILTER_START, TEXT, "the field has the text", least=100, tolerance=40)])
    app.key("Home")
    ctx.screenshot(app, 3, "home scrolls back to the start",
                   [has(FILTER_END, TEXT, "the start of the text is shown, which is long enough to fill the box", least=200,
                        tolerance=40)])
    app.drag((60, FILTER[1]), (220, FILTER[1]))
    ctx.screenshot(app, 3, "a selection with the mouse",
                   [has((60, 142, 160, 26), "#1e3f6c", "the selected text", least=1500)])
    app.key("ctrl+a", "BackSpace")
    app.click(700, 520)
    ctx.screenshot(app, 3, "clicking away leaves the field",
                   [lacks((17, 137, 1350, 38), ACCENT, "no focus ring", tolerance=8)])
    return app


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
                   [has(window_buttons(app), "#e6edf3", "drawn again", least=5, tolerance=30), OVERVIEW_TAB])
    left = (app.geometry()[2] - 1480) // 2  # the dialog stays in the middle
    app.key("s", "1")
    to_end_of_tab(app)
    app.click(TITLE_BAR[0] + left, TITLE_BAR[1])
    app.key("Escape")
    ctx.screenshot(app, 4, "without the built-in title bar",
                   [lacks(window_buttons(app), "#e6edf3", "no window buttons of its own", tolerance=30),
                    OVERVIEW_TAB])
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
    hosts = {h["host"]: h for h in ctx.cli_json("auth", "status", "--offline")["hosts"]}
    for host in ("git.qa.invalid", "ghe.qa.invalid", "gitlab.qa.invalid"):
        ctx.check(host in hosts and hosts[host]["signed_in"], f"no token is saved for {host}: {hosts.get(host)}")
