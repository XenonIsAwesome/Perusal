"""WF-18: configuration, keys, themes and hidden buttons from the command line, and what the desktop app makes of them.
Both front ends save the same three files without losing comments or unknown keys, and refuse a file that does not parse."""

import os
import shutil

from harness.context import workflow
from harness.hybrid import gui_open
from harness.layout import *  # noqa: F403
from pixels import at, has, lacks

# as in WF-26: Settings over a 1480x900 window
NEXT_KEY, VIM = (997, 262), (1071, 261)
RESET_ALL = (1034, 762)  # at the end of the keyboard tab
MINE_TAB, MERGED, CLOSED = (376, 137), (540, 268), (616, 268)
KEYBOARD_TAB = at(949, 163, ACCENT, "the keyboard tab is open")
BANNER = 87  # "Changes made here are not saved" above the tabs
KEYBOARD_TAB_BELOW = at(949, 163 + BANNER, ACCENT, "the keyboard tab is open")
MARK = "# QA: a comment to keep\nqa_unknown_key = 1\n"
LIGHT_REVIEW = at(455, 221, LIGHT["accent"], "Overview, in the light theme")


@workflow("WF-18", forge=True)
def configuration_keys_themes_and_controls(ctx):
    """Steps 1 to 5 on #1."""
    url = ctx.url(1)
    settings(ctx)
    light(ctx, url)
    theme_file(ctx)
    comments_and_broken_files(ctx)
    two_cases(ctx, url)


def config_file(ctx, name):
    return os.path.join(ctx.env["XDG_CONFIG_HOME"], "perusal", name)


def read(path):
    with open(path) as handle:
        return handle.read()


def write(path, text):
    with open(path, "w") as handle:
        handle.write(text)


def settings(ctx):
    """Step 1: every command of the step."""
    ctx.record(1, "settings", "config", "list", expect=[r"theme", r"onboarded"])
    ctx.record(1, "set the theme", "config", "set", "theme", "light", expect=[r"theme = light"])
    ctx.record(1, "get the theme", "config", "get", "theme", expect=[r"^light$"])
    ctx.record(1, "unset the theme", "config", "unset", "theme", expect=[r"theme = dark"])
    ctx.record(1, "keys", "keys", "list", expect=[r"next_file\s+n"])
    ctx.record(1, "rebind", "keys", "set", "next_file", "j", expect=[r"next_file = j"])
    ctx.record(1, "keys reset", "keys", "reset")
    ctx.record(1, "the key is back", "keys", "list", expect=[r"next_file\s+n\s+n\s"])
    ctx.record(1, "themes", "theme", "list", expect=[r"github-light"])
    ctx.record(1, "buttons", "controls", "list", expect=[r"ai_review"])
    ctx.record(1, "hide a button", "controls", "hide", "ai_review", expect=[r"hidden: ai_review"])
    ctx.record(1, "show them all", "controls", "reset")
    ctx.record(1, "nothing hidden", "controls", "list", expect=[r"ai_review\s+TopBar\s+no\s"])
    ctx.record(1, "where the files are", "config", "path", expect=[r"settings\.toml", r"keymap\.toml"])
    ctx.record(1, "something to reset", "config", "set", "files_tree", "true")
    ctx.record(1, "reset everything", "config", "reset", "--yes")
    ctx.check(ctx.cli("config", "get", "files_tree").strip() == "false", "`config reset` kept files_tree")
    ctx.record(1, "use the light theme", "theme", "use", "light", expect=[r"theme = light"])


def light(ctx, url):
    """Step 2: the app starts with what the command line set."""
    ctx.record(2, "set the theme for the app", "config", "set", "theme", "light")
    ctx.record(2, "no first-run setup", "config", "set", "onboarded", "true")
    app = gui_open(ctx, 2, "open in the app", url, ready=[LIGHT_REVIEW])
    ctx.screenshot(app, 2, "the app is light", [LIGHT_REVIEW,
                   has((0, 400, 370, 200), "#f6f8fa", "a light Files panel", least=60000)])
    app.close()
    ctx.record(2, "back to dark", "config", "set", "theme", "dark")


def theme_file(ctx):
    """Step 3."""
    source = os.path.join(os.path.dirname(__file__), "..", "..", "..", "crates", "app", "themes", "dark.toml")
    copy = os.path.join(ctx.sandbox, "cwd", "my-theme.toml")
    shutil.copy(source, copy)
    ctx.record(3, "the themes folder", "theme", "path", expect=[r"themes"])
    ctx.record(3, "check a copied theme", "theme", "check", "my-theme.toml", expect=[r"my-theme\.toml: ok"])
    write(copy, read(copy).replace('background = "#', 'background = "no#', 1))
    ctx.record(3, "check a broken theme", "theme", "check", "my-theme.toml", expect_exit=2, expect=[r"background"])


def change_in_app(ctx, app):
    """One save of each file from the desktop app: the vim switch, the next-file key and a My reviews filter."""
    app.click(56, 17)  # Home
    app.key("s", "1")
    app.click(740, 600, button=5, repeat=40)
    app.click(*VIM)
    app.key("7")
    app.click(*NEXT_KEY)
    app.key("e")
    app.key("Escape")
    app.click(*MINE_TAB)
    app.wait_stable(quiet=4, timeout=90)


def comments_and_broken_files(ctx):
    """Step 4."""
    names = ("settings.toml", "keymap.toml", "ui_state.toml")
    files = {name: config_file(ctx, name) for name in names}
    ctx.cli("config", "set", "files_tree", "true")
    ctx.cli("keys", "set", "toggle_viewed", "y")
    write(files["ui_state.toml"], 'state = "open"\n')
    for path in files.values():
        write(path, MARK + read(path))
    ctx.record(4, "save settings in the CLI", "config", "set", "hide_whitespace", "true")
    ctx.record(4, "save a key in the CLI", "keys", "set", "comment", "i")
    app = gui_open(ctx, 4, "the app running", ctx.url(1))
    change_in_app(ctx, app)
    app.click(*MERGED)
    app.wait_stable(quiet=4, timeout=90)
    ctx.screenshot(app, 4, "the app saved a filter", [has((510, 255, 60, 26), ACCENT, "Merged is picked", least=20,
                                                          tolerance=40)])
    saved = {name: read(path) for name, path in files.items()}
    for name, text in saved.items():
        ctx.check("# QA: a comment to keep" in text and "qa_unknown_key = 1" in text,
                  f"{name} lost the comment or the unknown key:\n{text}")
    ctx.check("vim_keys = true" in saved["settings.toml"] and "hide_whitespace = true" in saved["settings.toml"],
              f"settings.toml:\n{saved['settings.toml']}")
    ctx.check('next_file = "e"' in saved["keymap.toml"] and 'comment = "i"' in saved["keymap.toml"],
              f"keymap.toml:\n{saved['keymap.toml']}")
    ctx.check('state = "merged"' in saved["ui_state.toml"], f"ui_state.toml:\n{saved['ui_state.toml']}")
    ctx.shell(4, "the three files after both saved", "cd \"$XDG_CONFIG_HOME/perusal\" && head -n 12 settings.toml "
              "keymap.toml ui_state.toml", expect=[r"a comment to keep"])

    broken = {name: saved[name] + "broken = = \n" for name in names}
    for name, path in files.items():
        write(path, broken[name])
    ctx.record(4, "settings refused", "config", "set", "files_tree", "false", expect_exit=2,
               expect=[r"does not load", r"not changed"])
    ctx.record(4, "settings reset refused", "config", "reset", "--yes", expect_exit=2, expect=[r"not changed"])
    ctx.record(4, "keys refused", "keys", "set", "next_file", "j", expect_exit=2, expect=[r"keymap\.toml"])
    app.key("s", "1")
    app.click(740, 600, button=5, repeat=40)
    app.click(*VIM)
    refusal = has((372, 105, 736, 85), DANGER, "why nothing is saved", least=200, tolerance=40)
    ctx.screenshot(app, 4, "settings are not saved", [refusal])
    app.key("7")
    app.click(NEXT_KEY[0], NEXT_KEY[1] + BANNER)
    app.key("j")
    reason = has((385, 265, 700, 525), DANGER, "why the key is not saved", least=50, tolerance=40)
    ctx.screenshot(app, 4, "a key is not saved", [refusal, KEYBOARD_TAB_BELOW, reason])
    app.click(740, 600, button=5, repeat=40)
    app.click(*RESET_ALL)
    app.click(740, 600, button=4, repeat=40)
    ctx.screenshot(app, 4, "Reset all refuses too", [refusal, KEYBOARD_TAB_BELOW, reason])
    app.key("Escape")
    app.click(*CLOSED)
    ctx.screenshot(app, 4, "a filter is not saved", [has((0, 0, 1480, 900), DANGER, "the notice", least=100,
                                                         tolerance=40)])
    app.close()
    for name, path in files.items():
        ctx.check(read(path) == broken[name], f"the broken {name} was changed:\n{read(path)}")
    for path, name in zip(files.values(), names):
        write(path, saved[name])


def two_cases(ctx, url):
    """Step 5: `n` and `N` are two keys, in both front ends."""
    for name in ("settings.toml", "keymap.toml", "ui_state.toml"):
        os.remove(config_file(ctx, name))
    ctx.record(5, "no first-run setup", "config", "set", "onboarded", "true")
    ctx.cli("config", "set", "button_labels", "false")  # the settings went: the rows are where the icons leave them
    app = gui_open(ctx, 5, "open in the app", url)
    app.key("s", "7")
    app.click(*NEXT_KEY)
    app.key("shift+n")
    ctx.screenshot(app, 5, "next file is N in the app", [KEYBOARD_TAB])
    app.key("Escape", "o")
    ctx.record(5, "the CLI reads N", "keys", "list", expect=[r"next_file\s+N\b"])
    app.close()
    ctx.record(5, "bind n in the CLI", "keys", "set", "prev_file", "n", expect=[r"prev_file = n"])
    ctx.record(5, "both cases", "keys", "list", expect=[r"next_file\s+N\b", r"prev_file\s+n\b"])
    app = gui_open(ctx, 5, "start the app again", url)
    app.key("o")
    app.key("shift+n")
    ctx.screenshot(app, 5, "N moves to the next file", [*selected(1), CODE_TAB])
    app.key("n")
    ctx.screenshot(app, 5, "n moves back", [*selected(0), CODE_TAB])
    app.close()
