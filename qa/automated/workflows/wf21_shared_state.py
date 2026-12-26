"""WF-21: the command line and the desktop app share one database, one set of presets and one Recent list: what one makes
the other shows, however the project was opened."""

import os

from harness.context import workflow
from harness.hybrid import gui_open, gui_refresh, settled
from harness.layout import *  # noqa: F403
from pixels import at, has, lacks

BRANCH = "corpus/pr/grouping"
LOCAL_DRAFT = has((390, 330, 740, 90), AMBER, "the draft's card in the local diff", least=100, tolerance=20)
# the presets menu with two presets saved
NAME_FIELD, SAVE_GLOBALLY = (1220, 354), (1322, 396)
SAVE_FOR_PROJECT, PRESET_ROW = (1158, 396), 58
THIRD_STAR, FIFTH_STAR = (1022, 488), (1398, 463)
AGENT = 'echo "QA fake answer: the limit is inclusive."\n'


def menu_lists(count):
    """The presets menu lists `count` presets: its save buttons sit a preset's height lower for each."""
    return has((1057, 332 + 58 * (count - 1), 185, 28), BUTTON, f"{count} presets above the save buttons", least=1500)


# the chat panel's blue bubble with the question, and the viewed mark at the end of the second file row
QUESTION = has((1200, 290, 270, 60), ACCENT, "the question asked on the command line", least=2000)
SECOND_VIEWED = has((350, row(1) - 9, 20, 18), SUCCESS, "test_tracker, second by `path desc`, is viewed", least=60,
                    tolerance=30)


# the copy buttons of the two error messages in the app
PRESETS_COPY = (1078, 283)
REFUSAL_COPY = (1314, 416)


def same_words(ctx, app, printed):
    """What the app says, copied from it, is in what the command line printed; line breaks aside."""
    app.move(760, 700)
    copied = app.clipboard()
    ctx.check(len(copied) > 20 and "".join(copied.split()) in "".join(printed.split()),
              f"the app says {copied!r}, the command line {printed!r}")


@workflow("WF-21", forge=True)
def cli_and_app_share_state(ctx):
    """Steps 1 to 5 on #1, #24 and a local branch."""
    ctx.env["PERUSAL_DB"] = os.path.join(ctx.sandbox, "shared", "perusal.sqlite")
    ctx.set_agent(AGENT)
    repo = ctx.corpus_clone()
    git(repo, "remote", "set-head", "origin", "corpus/trunk")
    link = os.path.join(ctx.sandbox, "link-to-repo")
    os.symlink(repo, link)
    url = ctx.url(1)
    made_in_cli(ctx, repo, url)
    app = shown_in_app(ctx, repo, link, url)
    made_in_app(ctx, app, url)
    saved_while_open(ctx, app, url)
    submitted(ctx, app, url, repo)
    same_errors(ctx, app, url)
    app.close()


def git(repo, *args):
    import subprocess
    subprocess.run(["git", "-C", repo, *args], check=True, capture_output=True)


def made_in_cli(ctx, repo, url):
    """Step 1."""
    ctx.record(1, "open the request", "review", "open", url, expect=[r"opened review"], timeout=300)
    ctx.record(1, "a draft on it", "comment", "add", "-r", url, "--path", "services/ingest/test_tracker.py", "--line",
               "18", "Draft written on the command line.", expect=[r"draft"])
    ctx.record(1, "a viewed mark", "viewed", "mark", "services/ingest/test_tracker.py", "-r", url)
    ctx.record(1, "a saved view", "review", "view", "--sort", "path desc", "-r", url, expect=[r"path desc"])
    ctx.record(1, "a global preset", "preset", "save", "cli-global", "--filter", "additions > 0", "--global")
    ctx.record(1, "a project preset", "preset", "save", "cli-project", "--filter", "path != \"x\"", "--project", "-r",
               url)
    ctx.record(1, "a chat", "ai", "ask", "Is the limit inclusive?", "-r", url, expect=[r"QA fake answer"],
               timeout=300)
    ctx.record(1, "open a local branch", "review", "open", f".:{BRANCH}", cwd=repo, expect=[r"opened review"])
    ctx.record(1, "its draft", "comment", "add", "--path", "engine/filter/src/depot.rs", "--line", "2",
               "Draft on the local branch.", cwd=repo, expect=[r"draft"])
    ctx.record(1, "its project preset", "preset", "save", "local-project", "--filter", "additions > 0", "--project",
               cwd=repo)


def project_presets(ctx, label, target, cwd):
    """The local branch opened as `target`: one project key, so the same project presets."""
    listed = ctx.cli_json("preset", "list", "-C", os.path.join(cwd, target) if target else cwd)
    ctx.record(2, label, "preset", "list", "-C", os.path.join(cwd, target) if target else cwd,
               expect=[r"local-project"])
    return listed


def shown_in_app(ctx, repo, link, url):
    """Step 2: #1 by URL, then the local branch by relative path and by symlink."""
    app = gui_open(ctx, 2, "open 1 by URL", url)
    app.key("o")
    ctx.screenshot(app, 2, "the CLI's draft, viewed mark, sort and chat on 1",
                   [ONE_DRAFT, CODE_TAB, SECOND_VIEWED,
                    has((100, 90, 1300, 40), SUCCESS, "the progress bar shows the viewed file", least=2000,
                        tolerance=30)])
    app.click(1262, 202)  # Ask AI
    ctx.screenshot(app, 2, "the chat", [QUESTION])
    app.click(1178, 202)  # Review
    app.click(1449, 155)  # presets
    ctx.screenshot(app, 2, "presets on 1", [menu_lists(2)])
    app.click(760, 700)
    name = os.path.basename(repo)
    gui_open(ctx, 2, "the local branch by relative path", f"{name}:{BRANCH}", app=app, cwd=os.path.dirname(repo))
    ctx.screenshot(app, 2, "the local draft by relative path", [ONE_DRAFT, LOCAL_DRAFT])
    app.click(1449, 155)
    ctx.screenshot(app, 2, "its presets", [menu_lists(2)])
    app.click(760, 700)
    gui_open(ctx, 2, "the same branch by symlink", f"{link}:{BRANCH}", app=app)
    ctx.screenshot(app, 2, "the symlink is the same review", [ONE_DRAFT, LOCAL_DRAFT])
    keys = [project_presets(ctx, f"project presets by {label}", "", where)
            for label, where in (("path", repo), ("symlink", link))]
    ctx.check(keys[0] == keys[1], f"the project preset depends on how the repository was opened: {keys}")
    return app


def made_in_app(ctx, app, url):
    """Step 3: a viewed mark, a draft, a filter, a preset and a question made in the app, read by the CLI."""
    ctx.record(3, "forget what the CLI made", "comment", "delete", "--all", "--yes", "-r", url)
    ctx.cli("viewed", "unmark", "services/ingest/test_tracker.py", "-r", url)
    gui_open(ctx, 3, "back to 1", url, app=app)
    gui_refresh(ctx, 3, "read what was removed", app)
    ctx.screenshot(app, 3, "1 before the app's changes", [CODE_TAB, lacks((1140, 50, 90, 26), ACCENT, "no draft",
                                                                         most=4, tolerance=40)])
    app.click(560, 386)  # the added line 37
    app.key("c")
    app.type("Draft written in the app.")
    app.key("ctrl+Return")
    app.key("v")
    app.click(700, 155)
    app.type("additions > 0")
    app.key("Return")
    app.click(760, 700)
    app.click(1449, 155)
    app.click(*NAME_FIELD)
    app.type("app-global")
    app.click(*SAVE_GLOBALLY)
    app.click(760, 700)
    app.click(1449, 155)  # a preset of the project too; one more is listed above the field now
    app.click(NAME_FIELD[0], NAME_FIELD[1] + PRESET_ROW)
    app.type("app-project")
    app.click(SAVE_FOR_PROJECT[0], SAVE_FOR_PROJECT[1] + PRESET_ROW)
    app.click(760, 700)
    app.click(560, 340)  # a line of the diff
    app.key("a")
    app.type("Asked in the app?")
    app.key("Return")
    app.wait_stable(quiet=4, timeout=60)
    ctx.screenshot(app, 3, "made in the app", [ONE_DRAFT, CODE_TAB,
                   has((100, 90, 1300, 40), SUCCESS, "a file is viewed", least=2000, tolerance=30)])
    app.click(1178, 202)
    ctx.record(3, "the app's draft", "comment", "list", "-r", url, expect=[r"Draft written in the app"])
    ctx.record(3, "the app's viewed mark", "viewed", "list", "-r", url, expect=[r"tracker\.py"])
    ctx.record(3, "the app's filter", "review", "view", "-r", url, expect=[r"additions > 0"])
    ctx.record(3, "the app's presets", "preset", "list", "-r", url, expect=[r"app-global", r"app-project"])
    saved = {p["name"]: p["scope"] for p in ctx.cli_json("preset", "list", "-r", url)}
    ctx.check(saved.get("app-global") == "global" and saved.get("app-project") == "project",
              f"the app's presets are not where it saved them: {saved}")
    ctx.record(3, "the app's question", "ai", "chat", "show", "-r", url, expect=[r"Asked in the app\?"])


def saved_while_open(ctx, app, url):
    """Step 4: the command line saves presets while Settings, then the presets menu, is open."""
    app.click(700, 700)
    app.key("s", "5")
    ctx.screenshot(app, 4, "Settings on its presets tab", [at(821, 163, ACCENT, "the presets tab")])
    ctx.record(4, "save while Settings is open", "preset", "save", "while-settings", "--filter", "deletions > 0")
    app.key("Escape")
    app.key("s", "5")
    ctx.screenshot(app, 4, "Settings lists it when opened again", [at(821, 163, ACCENT, "the presets tab")])
    # the star of the third global preset: that it is `while-settings` there is read back from the command line
    for wanted in (True, False):
        app.click(*THIRD_STAR)
        default = [p["name"] for p in ctx.cli_json("preset", "list") if p["default"]]
        ctx.check(default == (["while-settings"] if wanted else []),
                  f"the third preset in Settings is not the one saved while it was open: default {default}")
    app.key("Escape")
    ctx.record(4, "still there after Settings closed", "preset", "list",
               expect=[r"while-settings", r"app-global", r"cli-global"])
    app.click(1449, 155)
    ctx.record(4, "save while the menu is open", "preset", "save", "while-menu", "--filter", "deletions > 0")
    app.click(760, 700)
    app.click(1449, 155)
    ctx.screenshot(app, 4, "the menu lists it when opened again", [menu_lists(5)])
    # the menu shows five and scrolls: the fifth is the one saved while it was open, which its star proves
    for wanted in (True, False):
        app.click(*FIFTH_STAR)
        default = [p["name"] for p in ctx.cli_json("preset", "list") if p["default"]]
        ctx.check(default == (["while-menu"] if wanted else []),
                  f"the menu does not list the preset saved while it was open fifth: default {default}")
    app.click(760, 700)
    ctx.record(4, "nothing was lost", "preset", "list",
               expect=[r"while-menu", r"while-settings", r"app-global", r"cli-project|cli-global"])


def submitted(ctx, app, url, repo):
    """Step 5: a submit from the command line, then the app's Recent list."""
    export = os.path.join(ctx.sandbox, "review.md")
    ctx.record(5, "submit the local review", "submit", "-r", f".:{BRANCH}", "--verdict", "comment", "--summary",
               "Submitted from the command line.", "--out", export, cwd=repo, expect=[r"review\.md"])
    gui_refresh(ctx, 5, "tell the app", app)
    app.click(56, 17)
    ctx.screenshot(app, 5, "Recent after a local submit", [at(3, 34, ACCENT, "Home is the open tab"),
                   has((140, 275, 560, 90), "#15294a", "the local review is marked Submitted", least=300,
                       tolerance=12)])
    if not ctx.may_write():
        ctx.unchecked("WF-21 step 5 on a request posts a review; set PERUSAL_QA_GITHUB_WRITES=1")
        return
    made = ctx.disposable(fresh=True)
    ctx.record(5, "open a request of the test's own", "review", "open", made.url, timeout=300)
    path = ctx.cli_json("files", "-r", made.url)[0]["path"]
    ctx.record(5, "a draft to post", "comment", "add", "-r", made.url, "--path", path, "--line", "1",
               ctx.posted("QA: posted from the command line."))
    ctx.record(5, "submit it", "submit", "-r", made.url, "--verdict", "comment", "--yes", expect=[r"submitted|posted"],
               timeout=300)
    ctx.record(5, "the command line lists it as submitted", "review", "list", "--status", "submitted",
               expect=[r"submitted"])
    gui_refresh(ctx, 5, "tell the app again", app)
    ctx.screenshot(app, 5, "Recent after a submitted request", [at(3, 34, ACCENT, "Home is the open tab"),
                   has((140, 275, 700, 90), "#15294a", "the request is marked Submitted", least=300, tolerance=12)])


def same_errors(ctx, app, url):
    """The last point of Expected: what `perusal-session` refuses reads the same in both."""
    presets = os.path.join(ctx.env["XDG_CONFIG_HOME"], "perusal", "presets.toml")
    with open(presets) as handle:
        good = handle.read()
    with open(presets, "w") as handle:
        handle.write(good + "broken = = \n")
    ctx.record(5, "a presets file that does not parse", "preset", "list", expect_exit=(0, 2),
               expect=[r"presets\.toml"])
    app.key("s", "5")
    ctx.screenshot(app, 5, "the same reason in Settings", [has((372, 105, 736, 700), DANGER, "why they are not shown",
                                                              least=100, tolerance=40)])
    app.click(*PRESETS_COPY)
    same_words(ctx, app, ctx.cli_any("preset", "list"))
    app.key("Escape")
    with open(presets, "w") as handle:
        handle.write(good)
    missing = url.rsplit("/", 1)[0] + "/999999"
    ctx.record(5, "a request that is not there", "review", "open", missing, expect_exit=(3, 4, 5, 6, 8, 10, 2),
               expect=[r"error\["], timeout=300)
    ctx.record(5, "the same from the app", "gui", "open", missing, expect=[r"the running app is opening"])
    ctx.screenshot(app, 5, "the app's message", [has((890, 380, 470, 130), DANGER, "the refusal", least=100,
                                                   tolerance=40)])
    app.click(*REFUSAL_COPY)
    same_words(ctx, app, ctx.cli_any("review", "open", missing))
