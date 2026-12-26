"""WF-23: the files panel, the diff, batches and Markdown, on requests of the corpus."""

from harness.context import workflow
from harness.corpus import git
from harness.layout import *  # noqa: F403
from pixels import at, has, lacks

SORT_INPUT = (945, 462, 465, 50)  # the expression box of the sort menu
FILTER_BOX = (16, 137, 1247, 38)
COLOURS_OF_THE_LOGO = ("#b4283c", "#102030", "#fdfcf8")  # fixtures of the corpus


@workflow("WF-23", forge=True)
def files_diff_batches_and_markdown(ctx):
    """Every step of the workflow, each on the corpus request it names."""
    grouping(ctx)
    other_project(ctx)
    markdown(ctx)
    binaries_and_renames(ctx)
    noisy(ctx)
    languages(ctx)
    marks_and_groups(ctx)


# the progress bar's green with one of #24's sixteen files viewed: stepping around must not move it
ONE_VIEWED = [has(PROGRESS, SUCCESS, "one file is viewed", least=300, tolerance=12),
              lacks(PROGRESS, SUCCESS, "still only one", most=700, tolerance=12)]


def open_request(ctx, number):
    app = ctx.app(ctx.url(number))
    app.wait_for([OVERVIEW_TAB, BAR_READY], timeout=180)
    app.key("o")
    return app


def go_to(app, name):
    app.key("ctrl+shift+p")
    app.type(name)
    app.key("Return")


def grouping(ctx):
    """Steps 1 and 2 on #24."""
    with open_request(ctx, 24) as app:
        ctx.screenshot(app, 1, "files list", [CODE_TAB, *selected(0), *rows(16), BAR_READY])
        app.key("t")
        folder = (10, row(0) - 10, 45, 20)
        ctx.screenshot(app, 1, "files tree", [has(folder, AMBER, "the first row is a folder", least=20),
                                              has((10, row(3) - 10, 45, 20), AMBER, "the next folder", least=20)])
        app.click(30, row(0))
        ctx.screenshot(app, 1, "folder collapsed", [has((10, row(1) - 10, 45, 20), AMBER,
                                                        "its two files are hidden: a folder follows", least=20)])
        app.click(30, row(0))
        app.key("t")
        app.key("slash")
        app.type("chan")
        ctx.screenshot(app, 1, "autocomplete", [has(FILTER_BOX, ACCENT, "the filter box has the keyboard", least=500),
                                                has((735, 190, 8, 50), BORDER, "the suggestion list", least=30)])
        app.key("ctrl+a")
        app.type("changed >")
        app.key("Return")
        ctx.screenshot(app, 1, "bad expression", [has((16, 180, 300, 22), "#ed4943", "the error is named in red",
                                                      least=10, tolerance=40),
                                                  at(1, row(0) + 34, ACCENT, "the list is still there, pushed down"),
                                                  at(370, row(0) + 24, SELECTED, "row 1 stays highlighted")])
        app.key("ctrl+a")
        app.type("changed > 100")
        app.key("Return")
        ctx.screenshot(app, 1, "changed over 100", [has((0, 240, 379, 600), SURFACE, "no file is left",
                                                        least=379 * 600)])
        app.key("ctrl+a")
        app.type("additions > 2")
        app.key("Return")
        app.click(760, 700)  # click away: the filter box keeps the keyboard after Enter
        ctx.screenshot(app, 1, "narrowed to five files", [*rows(5), *selected(0), CODE_TAB])
        app.key("n", "n")
        ctx.screenshot(app, 1, "next follows the filter", [*rows(5), *selected(2)])
        app.key("p")
        ctx.screenshot(app, 1, "previous follows the filter", [*rows(5), *selected(1)])
        app.click(700, 155)  # the filter box again
        app.key("ctrl+a", "BackSpace", "Return")
        app.click(760, 700)
        app.click(1394, 155)
        app.click(1175, 443)
        app.type("additions desc, path asc")
        app.key("Return")
        by_additions = [badge(1, AMBER, "codec.cpp, not depot_test.rs, is second"),
                        badge(2, SUCCESS, "codec_test.cpp is third")]
        ctx.screenshot(app, 1, "sorted on two keys",
                       [has(SORT_INPUT, ACCENT, "the sort expression is being edited", least=300), *by_additions])
        app.click(760, 700)
        app.key("n")
        ctx.screenshot(app, 1, "next file", selected(2))
        app.key("p")
        ctx.screenshot(app, 1, "previous file", selected(1))

        app.click(1449, 155)
        app.click(1150, 298)
        app.type("big")
        app.click(1320, 339)  # Save globally
        app.click(760, 700)
        app.click(1449, 155)
        ctx.screenshot(app, 2, "global preset saved",
                       [has((1057, 332, 185, 28), BUTTON, "one preset above the save buttons", least=1500)])
        app.click(760, 700)
        app.click(1394, 155)
        app.click(1175, 488)  # the expression box sits lower once the sort has tiers
        app.key("ctrl+a")
        app.type("path desc")  # the project's preset says something else
        app.key("Return")
        app.click(760, 700)
        app.click(1449, 155)
        app.click(1150, 305)
        app.type("mine")
        app.click(1148, 346)  # Save for this project
        app.click(760, 700)
        app.click(1449, 155)
        ctx.screenshot(app, 2, "project preset saved",
                       [has((1057, 390, 185, 28), BUTTON, "two presets above the save buttons", least=1500)])

    with open_request(ctx, 24) as app:  # reopen: both presets are still there
        app.click(1449, 155)
        ctx.screenshot(app, 2, "presets after reload",
                       [has((1057, 390, 185, 28), BUTTON, "both presets are listed", least=1500)])
        app.click(760, 700)
        app.click(1394, 155)
        app.click(1371, 202)  # Clear the sort
        app.click(760, 700)
        ctx.screenshot(app, 2, "sort cleared", [badge(1, SUCCESS, "depot_test.rs is second again")])
        app.click(1449, 155)
        app.click(1180, 298)  # the global preset, listed under the project's
        app.click(760, 700)
        ctx.screenshot(app, 2, "preset applied", by_additions)
        app.click(1449, 155)
        app.click(1180, 248)  # the project's preset
        app.click(760, 700)
        ctx.screenshot(app, 2, "second preset applied", [badge(0, AMBER, "by path, last first: web/src/api.ts leads"),
                                                         badge(1, AMBER, "then its test")])
        app.click(1449, 155)
        app.click(1180, 298)  # and the first again
        app.click(760, 700)
        ctx.screenshot(app, 2, "first preset again", by_additions)
        app.key("ctrl+shift+p")
        app.type("ring")
        ctx.screenshot(app, 2, "go to file", [has((431, 130, 618, 36), "#1a2c45", "the best match is picked", least=15000)])
        app.key("Return")
        ctx.screenshot(app, 2, "went to the file", selected(4))
        go_to(app, "test_tracker")
        unified_gutter = has((386, 270, 60, 500), "#194e33", "unified: the added line number gutter is at the left", least=500,
                             tolerance=12)
        ctx.screenshot(app, 3, "unified diff", [has(DIFF, REMOVED, "a removed line", least=3000), CODE_TAB,
                                                has(DIFF, WORD_REMOVED, "the changed word is marked", least=30),
                                                has(DIFF, WORD_ADDED, "and its replacement", least=30)])
        app.key("u")
        split = [has((386, 270, 370, 500), REMOVED, "the old side is on the left", least=3000),
                 has((762, 270, 368, 500), ADDED, "the new side is on the right", least=3000),
                 lacks((386, 270, 370, 500), ADDED, "nothing added on the left", most=200)]
        ctx.screenshot(app, 3, "split diff", split)
        app.key("u")
        ctx.screenshot(app, 3, "unified again", [unified_gutter, has(DIFF, REMOVED, "the removed line", least=3000)])


def other_project(ctx):
    """Step 2: a preset saved for one project is not offered in another."""
    clone = ctx.corpus_clone()
    git(clone, "remote", "set-head", "origin", "corpus/trunk")  # as a clone of a host whose default branch it is
    with ctx.app(clone, "corpus/pr/multi-commit") as app:
        app.wait_for([BAR_READY], timeout=180)
        app.click(1449, 155)
        ctx.screenshot(app, 2, "another project has only the global preset",
                       [has((1057, 332, 185, 28), BUTTON, "one preset above the save buttons", least=1500),
                        lacks((1057, 390, 185, 28), BUTTON, "the other project's preset is not listed", most=100)])


def markdown(ctx):
    """Step 3 on #23."""
    with open_request(ctx, 23) as app:
        app.key("n", "n")
        ctx.screenshot(app, 3, "markdown source", [*selected(2),
                                                   has(DIFF, REMOVED, "the removed source line", least=3000)])
        app.key("m")
        ctx.screenshot(app, 3, "markdown rendered", [has(DIFF, WORD_REMOVED, "a removed word", least=100),
                                                     has(DIFF, WORD_ADDED, "an added word", least=1000),
                                                     lacks(DIFF, REMOVED, "no removed source lines", most=500)])
        app.click(560, 340)
        app.key("c")
        app.type("Comment on a rendered block.")
        ctx.screenshot(app, 3, "comment on a block", [has((940, 810, 190, 50), BUTTON, "Add draft", least=1500),
                                                      has((390, 690, 740, 130), ACCENT, "the editor has the keyboard",
                                                          least=600)])
        app.key("ctrl+Return")
        ctx.screenshot(app, 3, "block draft saved",
                       [has((394, 240, 730, 620), AMBER, "the draft card's edge", least=200),
                        ONE_DRAFT])
        ctx.check(len(ctx.cli_json("comment", "list", "-r", ctx.url(23))) == 1, "the block comment was not saved")


def binaries_and_renames(ctx):
    """Step 4 on #5 and #4."""
    with open_request(ctx, 5) as app:
        ctx.screenshot(app, 4, "added picture", [has((690, 290, 140, 100), "#288c5a", "the picture is drawn", least=1000)])
        go_to(app, "logo.png")
        ctx.screenshot(app, 4, "changed picture before and after", [
            has((386, 270, 370, 260), "#102030", "the old logo on the left", least=1000),
            has((760, 270, 370, 260), "#b4283c", "the new logo on the right", least=3000)])
        go_to(app, "firmware")
        ctx.screenshot(app, 4, "binary file", [has((386, 270, 744, 22), HUNK, "a note instead of lines", least=9000),
                                               lacks(DIFF, "#288c5a", "no picture")])
    with open_request(ctx, 4) as app:
        ctx.screenshot(app, 4, "renamed picture", [
            has((386, 270, 370, 300), "#f4b942", "the old side, read under the old name", least=5000),
            has((760, 270, 370, 300), "#f4b942", "the new side", least=5000)])


def noisy(ctx):
    """Step 5 on #21."""
    with open_request(ctx, 21) as app:
        ctx.screenshot(app, 5, "lockfile starts collapsed", [has((386, 270, 744, 20), HUNK, "the collapsed note", least=9000),
                                                             lacks((386, 295, 744, 450), ADDED, "no lines yet")])
        app.click(1066, 280)  # Show anyway
        ctx.screenshot(app, 5, "expanded with one click", [has(DIFF, ADDED, "the lockfile's lines", least=100000)])
        go_to(app, "app.min")
        ctx.screenshot(app, 5, "minified file starts collapsed",
                       [has((386, 270, 744, 20), HUNK, "the collapsed note", least=9000),
                        lacks((386, 295, 744, 450), ADDED, "no lines yet")])
        app.click(1066, 280)
        ctx.screenshot(app, 5, "minified file expanded", [has(DIFF, ADDED, "its one long line", least=3000)])


def languages(ctx):
    """Step 6 on #25, then whitespace ignore on #21, whose rates.py and tracker.py are only reformatted."""
    with open_request(ctx, 25) as app:
        keyword = "#ff7b72"
        ctx.screenshot(app, 6, "highlighting", [has((440, 270, 600, 60), keyword, "keywords are coloured", least=10),
                                                *rows(20)])
    with open_request(ctx, 21) as app:
        ctx.screenshot(app, 6, "whitespace shown", rows(13))
        app.click(1323, 155)  # hide whitespace-only changes
        app.click(760, 700)
        ctx.screenshot(app, 6, "whitespace ignored", rows(11))


def marks_and_groups(ctx):
    """Step 7 on #24."""
    with open_request(ctx, 24) as app:
        app.click(200, row(0))  # start from the top of the list
        app.key("n")
        ctx.screenshot(app, 7, "next leaves the progress alone",
                       [*selected(1), lacks(PROGRESS, SUCCESS, "nothing is viewed", tolerance=12)])
        app.key("p")
        app.key("v")
        eye = has(BAR, SUCCESS, "the eye is on", least=300)
        ctx.screenshot(app, 7, "marked viewed", [has((148, 104, 60, 10), SUCCESS, "the progress bar moved", least=300),
                                                 eye])
        app.click(200, row(2), modifier="ctrl")
        below = 15  # the selection banner pushes the rows down
        app.click(200, row(4) + below, modifier="ctrl")
        app.move(760, 700)  # the hover colour would hide the picked one
        ctx.screenshot(app, 7, "ctrl click selection", [at(370, row(2) + below - 10, PICKED, "row 3 is picked"),
                                                        at(370, row(4) + below - 10, PICKED, "row 5 is picked"),
                                                        has((170, 236, 160, 30), BUTTON, "Review together", least=1500)])
        app.click(200, row(6) + below, modifier="shift")
        app.move(760, 700)
        ctx.screenshot(app, 7, "shift click selection", [at(370, row(5) + below - 10, PICKED, "row 6 is in the range"),
                                                         at(370, row(6) + below - 10, PICKED, "row 7 ends it")])
        app.click(250, 250)  # Review together
        ctx.screenshot(app, 7, "reviewed together", [lacks((170, 236, 160, 30), BUTTON, "the selection banner is gone", most=0),
                                                     has((400, 290, 120, 70), ADDED, "the first file of the batch", least=1000),
                                                     has((600, 290, 120, 40), ADDED, "a second file beside it", least=500), CODE_TAB])
        app.click(200, row(0))
        app.key("Return")
        ctx.screenshot(app, 7, "enter goes to the next batch", [*selected(1), *ONE_VIEWED])
        app.key("BackSpace")
        ctx.screenshot(app, 7, "backspace goes back", [*selected(0), *ONE_VIEWED])
