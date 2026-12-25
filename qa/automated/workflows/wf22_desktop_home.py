"""WF-22: the Home screen, opening reviews and tabs."""

from harness.context import workflow
from harness.corpus import git
from harness.layout import *  # noqa: F403
from pixels import at, has, lacks

URL_FIELD = (1119, 265)
URL_TAB, LOCAL_TAB, BROWSE_TAB = (980, 181), (1140, 181), (1297, 181)
LOCAL_FIELDS = {"repo": (1119, 265), "branch": (1119, 341), "base": (1119, 417)}


@workflow("WF-22", forge=True)
def home_opening_reviews_and_tabs(ctx):
    """Steps 1-5: first run, local and pasted opens, browse and My reviews, tabs, and the Recent list."""
    starting(ctx)
    with ctx.app() as app:
        pasting(ctx, app)
        browsing(ctx, app)
        tabs(ctx, app)
        recent(ctx, app)


OPEN, MERGED, CLOSED = "#3fb950", "#a371f7", "#f85149"  # state dots and badges
PINNED = "#373327"
TEXT = "#e6edf3"
ONBOARDING_BUTTON = (953, 747, 126, 30)  # "Get started"
OPEN_BUTTON = (897, 346, 446, 30)  # "Open review"
RECENT_ROWS = (285, 354, 422, 490, 559)


TAB_FOUR = (740, 6, 240, 22)  # where the fourth tab is


def ci_dot(tab):
    """Where the CI dot of the `tab`th review tab is (from 1); every tab of these titles is 240 wide."""
    return (90 + 240 * (tab - 1), 8, 30, 18)


def field(name):
    x, y = LOCAL_FIELDS[name]
    return (x - 224, y - 19, 448, 39)


def focused(name):
    """Only the local field `name` has the accent border."""
    return [has(field(name), ACCENT, f"the {name} field has the keyboard", least=500),
            *[lacks(field(other), ACCENT, f"the {other} field has not") for other in LOCAL_FIELDS if other != name]]


def dot(index, colour, why):
    """The state dot of the `index`th row of Recent."""
    return has((140, RECENT_ROWS[index] - 8, 22, 16), colour, why, least=20)


def no_row(index):
    return [lacks((140, RECENT_ROWS[index] - 8, 22, 16), colour, f"there is no row {index + 1}")
            for colour in (ACCENT, OPEN, MERGED)]


LOCAL_FILES = [*rows(2), badge(0, SUCCESS, "notify.py is new on the branch"), badge(1, SUCCESS, "so is its test"),
               BAR_READY]
BASE_FILES = [*rows(2), badge(0, AMBER, "since the chosen base notify.py only changed"),
              badge(1, SUCCESS, "the test is still new"), BAR_READY]


def starting(ctx):
    """Step 1: no arguments on a fresh home, then a local branch with the default and with a chosen base."""
    clone = ctx.corpus_clone()
    git(clone, "remote", "set-head", "origin", "corpus/trunk")  # as a clone of a host whose default branch it is
    with ctx.app(onboarded=False) as app:
        ctx.screenshot(app, 1, "first run onboarding",
                       [has(ONBOARDING_BUTTON, BUTTON, "Get started", least=2000)])
        app.click(897, 761)  # Skip setup
        ctx.screenshot(app, 1, "empty home",
                       [has(OPEN_BUTTON, BUTTON, "Home offers to open a review", least=8000),
                        lacks(ONBOARDING_BUTTON, BUTTON, "onboarding is gone")])
    with ctx.app(clone, "corpus/pr/multi-commit") as app:
        ctx.screenshot(app, 1, "local branch review", LOCAL_FILES)
    with ctx.app(clone, "corpus/pr/multi-commit", "--base", "corpus/pr/multi-commit~1") as app:
        ctx.screenshot(app, 1, "local review with base", BASE_FILES)


def open_url(app, url):
    app.click(*URL_TAB)
    app.click(*URL_FIELD)
    app.key("ctrl+a")
    app.paste(url)
    app.key("Return")
    app.wait_stable(quiet=5, timeout=90)


def pasting(ctx, app):
    """Step 2: Tab and Shift+Tab move between the fields of a local open, Enter opens; then a pasted URL."""
    clone = ctx.corpus_clone("second")
    app.click(*LOCAL_TAB)
    app.click(*LOCAL_FIELDS["repo"])
    app.paste(clone)
    app.key("Tab")
    app.type("corpus/pr/multi-commit")
    ctx.screenshot(app, 2, "tab to the branch", focused("branch"))
    app.key("Tab")
    app.type("corpus/trunk")
    app.key("shift+Tab")
    ctx.screenshot(app, 2, "shift tab back to the branch",
                   [*focused("branch"), has((918, 408, 90, 18), TEXT, "the base was typed", least=20, tolerance=60)])
    app.key("Return")
    app.wait_stable(quiet=4, timeout=60)
    ctx.screenshot(app, 2, "enter opens the local review", LOCAL_FILES)
    app.key("Escape")
    app.click(*URL_TAB)
    app.click(*URL_FIELD)
    app.paste(ctx.url(1))
    ctx.screenshot(app, 2, "url pasted",
                   [has((895, 246, 448, 39), ACCENT, "the URL field has the keyboard", least=500),
                    has((1150, 255, 140, 20), TEXT, "the URL is in it", least=20, tolerance=60)])
    app.key("Return")
    app.wait_stable(quiet=5, timeout=90)
    ctx.screenshot(app, 2, "enter opens the request",
                   [OVERVIEW_TAB, *rows(2), badge(0, AMBER, "a changed file"), badge(1, AMBER, "another"), BAR_READY])
    app.key("Escape")


def browsing(ctx, app):
    """Step 3: browse the repository, My reviews and the search on Home."""
    app.click(*BROWSE_TAB)
    app.click(*URL_FIELD)
    app.paste(ctx.forge.repo_url.removeprefix("https://"))
    app.key("Return")
    app.wait_stable(quiet=5, timeout=90)
    ctx.screenshot(app, 3, "browse lists open requests",
                   [has((905, 345, 25, 200), OPEN, "open requests are listed, each with its dot", least=100),
                    has((897, 590, 446, 60), OPEN, "the count of open requests", least=200)])
    app.key("Escape")
    app.click(376, 137)  # My reviews
    app.wait_stable(quiet=5, timeout=90)
    if ctx.forge.repo_listing_refused():
        ctx.unchecked("WF-22 My reviews listing: the host refuses /user/repos to this token (403), so only the error "
                 "is shown and the My reviews search is not tried")
        listed = [has((130, 310, 600, 60), "#ed4943", "the refusal is shown", least=200, tolerance=40)]
    else:
        listed = [has((130, 300, 600, 560), OPEN, "my open requests are listed, each marked Open", least=100,
                      tolerance=30)]
    ctx.screenshot(app, 3, "my reviews", listed)
    if not ctx.forge.repo_listing_refused():
        app.click(488, 189)
        app.type("no such thing")
        ctx.screenshot(app, 3, "search my reviews", [lacks((130, 300, 600, 560), OPEN, "nothing matches")])
        app.key("ctrl+a", "BackSpace")
    app.click(216, 137)  # Recent reviews
    app.click(488, 189)
    app.type("parcel")
    ctx.screenshot(app, 3, "search recent",
                   [has((140, 277, 22, 16), OPEN, "the open request with that title", least=20),
                    lacks((140, 325, 22, 500), ACCENT, "the local reviews are filtered out")])
    app.key("ctrl+a")
    app.type("no such thing")
    ctx.screenshot(app, 3, "search matches nothing",
                   [lacks((140, 240, 22, 600), OPEN, "no open request left"),
                    lacks((140, 240, 22, 600), ACCENT, "no local review left"),
                    has((130, 420, 600, 420), BG, "an empty list", least=240000)])
    app.key("ctrl+a", "BackSpace", "Escape")


def tabs(ctx, app):
    """Step 4: several tabs, dragged to another order, closed with the middle button; Esc goes Home."""
    for number in (17, 20):
        open_url(app, ctx.url(number))
        app.key("Escape")
    ctx.screenshot(app, 4, "several tabs on home",
                   [lacks(ci_dot(1), OPEN, "the first tab is the local review, which has no pipeline"),
                    has(ci_dot(2), OPEN, "request #1 is the second tab", least=20),
                    lacks(TAB_FOUR, SURFACE, "there is a fourth tab", most=240 * 22 - 100)])
    app.drag((190, 16), (640, 16))
    ctx.screenshot(app, 4, "tabs reordered",
                   [has(ci_dot(1), OPEN, "request #1 is the first tab now", least=20),
                    lacks(ci_dot(3), OPEN, "the local review moved from first to third")])
    app.click(190, 16, button=2)
    app.move(700, 600)
    ctx.screenshot(app, 4, "middle click closed a tab",
                   [has(TAB_FOUR, SURFACE, "three tabs are left", least=240 * 22)])
    app.click(320, 16)
    ctx.screenshot(app, 4, "a tab is open",
                   [has((258, 33, 246, 3), ACCENT, "the second tab is the open one", least=400),
                    *LOCAL_FILES])
    app.key("Escape")
    ctx.screenshot(app, 4, "escape goes home",
                   [has((0, 33, 88, 3), ACCENT, "Home is the open tab", least=150),
                    lacks((258, 33, 246, 3), ACCENT, "the review is not"),
                    has(OPEN_BUTTON, BUTTON, "Home", least=8000)])


def recent(ctx, app):
    """Step 5: rename, pin and discard in Recent, then reopen the merged request."""
    app.click(756, RECENT_ROWS[0])  # the pencil
    app.type(" renamed")
    app.key("Return")
    app.move(700, 700)
    ctx.screenshot(app, 5, "renamed",
                   [has((368, 275, 60, 18), TEXT, "the title is longer", least=20, tolerance=60), dot(0, ACCENT, "local"),
                    dot(1, OPEN, "#20 is open"), dot(2, MERGED, "#17 is merged")])
    app.click(790, RECENT_ROWS[1])  # pin
    app.move(700, 700)
    ctx.screenshot(app, 5, "second pinned",
                   [has((150, 265, 500, 40), PINNED, "the first row is marked pinned", least=300),
                    dot(0, OPEN, "#20 moved to the top"), dot(1, ACCENT, "the local review moved down")])
    app.click(824, RECENT_ROWS[4])  # the bin, on the last row
    app.move(700, 700)
    ctx.screenshot(app, 5, "last discarded", [*no_row(4), dot(2, MERGED, "#17 stays"), dot(3, OPEN, "so does #1")])
    app.click(400, RECENT_ROWS[2])
    app.wait_stable(quiet=5, timeout=90)
    ctx.screenshot(app, 5, "reopened from recent",
                   [at(455, 263, ACCENT, "the overview of the reopened request, under its banner"),
                    has((600, 50, 500, 26), MERGED, "#17 is shown as merged", least=10, tolerance=40),
                    has((14, 308, 16, 16), AMBER, "its first merged change", least=3, tolerance=30),
                    has((14, 338, 16, 16), AMBER, "and its second", least=3, tolerance=30), BAR_READY])
    app.key("Escape")
    open_url(app, ctx.url(19))
    ctx.screenshot(app, 5, "a closed request",
                   [has((600, 50, 500, 26), "#382328", "#19 is badged Closed", least=400), BAR_READY])
    app.key("Escape")
    app.move(700, 700)
    ctx.screenshot(app, 5, "closed in recent",
                   [dot(0, OPEN, "the pinned #20"), dot(2, CLOSED, "#19 is closed"), dot(3, MERGED, "#17 is merged")])
