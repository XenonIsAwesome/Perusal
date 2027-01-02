"""WF-28: names on the icon buttons: on from the start, switched off and back, and giving way in a narrow window."""

from harness.context import workflow
from harness.layout import *  # noqa: F403
from pixels import has, lacks

EDGE = "#30363d"  # a button's border
SWITCH = (1071, 234)  # Button labels, at the top of Appearance
CUSTOMIZE, CUSTOMIZE_DONE = (1027, 426), (1400, 781)  # with Appearance scrolled to its end, then in the wide dialog
CUSTOM_BAR = (300, 600, 1150, 160)
# The top border where the header's Settings button is when it has its name; with icons this is a gap between two buttons.
SETTINGS_NAME = (1423, 47, 8, 1)
PREVIOUS_NAME = (465, 813, 50, 1)  # the top border of the floating bar's Previous button
FILES_ROW = (12, 232, 1, 24)  # List and Tree, named, on a row of their own under Files
PREVIEW_NEXT = (700, 285, 50, 20)  # the preview's green Next, where its name puts it
GAP = (968, 47, 8, 1)  # in a 1024 wide window, between the Request and Settings icons: a named Settings would cover it


def named():
    return [has(SETTINGS_NAME, EDGE, "Settings has its name", least=8),
            has(PREVIOUS_NAME, EDGE, "Previous has its name", least=40),
            has(FILES_ROW, EDGE, "List and Tree are on their own row", least=20)]


def icons():
    return [lacks(SETTINGS_NAME, EDGE, "Settings is an icon"),
            lacks(PREVIOUS_NAME, EDGE, "the floating bar has icons only"),
            lacks(FILES_ROW, EDGE, "no second row in the Files panel")]


def started(ctx):
    app = ctx.app(ctx.url(1), window_manager="openbox")
    app.wait_for([OVERVIEW_TAB], timeout=180)
    app.key("o")  # the Changes tab, with the floating bar
    app.wait_for([CODE_TAB, BAR_READY])
    return app


@workflow("WF-28", forge=True)
def button_labels(ctx):
    """Steps 1-4 on #1."""
    ctx.keep_button_labels()
    ctx.sign_in()
    app = started(ctx)
    ctx.screenshot(app, 1, "names from the start", [*named(), CODE_TAB, BAR_READY])
    app.key("s")
    ctx.screenshot(app, 1, "the preview has names", [has(PREVIEW_NEXT, BUTTON, "Next and its name", least=600)])
    app.click(740, 600, button=5, repeat=40)  # the end of Appearance, where Interface is
    app.click(*CUSTOMIZE)
    ctx.screenshot(app, 1, "the customizer has the names", [has(CUSTOM_BAR, BUTTON, "its floating bar", least=500)])
    app.click(*CUSTOMIZE_DONE)
    app.click(740, 600, button=4, repeat=40)
    app.click(*SWITCH)
    ctx.screenshot(app, 2, "switched off in Settings",
                   [lacks(PREVIEW_NEXT, BUTTON, "the preview is icons only", most=0)])
    app.key("Escape")
    ctx.screenshot(app, 2, "the review with icons", [*icons(), BAR_READY])
    app.close()
    ctx.check(ctx.cli("config", "get", "button_labels").strip() == "false", "the switch was not saved")
    app = started(ctx)
    ctx.screenshot(app, 2, "still icons after a restart", icons())
    app.close()
    ctx.cli("config", "set", "button_labels", "true")
    app = started(ctx)
    ctx.screenshot(app, 3, "names again from the command line", named())
    width = app.geometry()[2]
    for _ in range(3):  # the window manager can stop short of the pointer
        if app.geometry()[2] > 1024:
            app.drag_window((app.geometry()[2] - 2, 450), (1024 - app.geometry()[2], 0))
    ctx.check(app.geometry()[2] < 1060, f"the window did not narrow: {app.geometry()}")
    ctx.screenshot(app, 4, "icons where a narrow window has no room",
                   [lacks(GAP, EDGE, "the header went back to icons"),
                    has(FILES_ROW, EDGE, "the Files panel still names its buttons", least=20)])
    app.drag_window((app.geometry()[2] - 2, 450), (width - app.geometry()[2], 0))
    ctx.screenshot(app, 4, "names back when there is room", named())
