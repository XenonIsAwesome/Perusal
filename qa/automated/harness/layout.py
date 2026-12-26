"""Where things are in the app's 1480x900 window and what colour they have, for the gui workflows.

Colours are those of the built-in dark theme (`crates/app/themes/dark.toml`), plus the few the app mixes from them. Text is
drawn with coloured subpixels, so spots are flat fills, icons, borders and bars."""

from pixels import at, has, lacks, theme

DARK = theme("dark")
LIGHT = theme("light")
BG, SURFACE, BORDER, HOVER, ACCENT = (DARK[k] for k in ("background", "surface", "border", "hover", "accent"))
ADDED, REMOVED, WORD_ADDED, WORD_REMOVED = (DARK[k] for k in ("added", "removed", "added_word", "removed_word"))
SUCCESS, DANGER, AI = DARK["ci_passed"], DARK["ci_failed"], DARK["ai"]
SELECTED = "#19283c"  # the current file's row
BUTTON = "#277332"  # the green of Finish review, Post review, Add draft
HUNK = "#111c2e"  # hunk headers and placeholder rows
PICKED = "#312d22"  # a file picked with Ctrl or Shift
AMBER = "#d29922"  # tree folders, modified files, drafts

# Boxes (x, y, width, height).
FILES = (0, 232, 380, 634)  # the Files panel under its header
CENTER = (386, 183, 748, 684)
DIFF = (386, 270, 744, 520)  # without the scrollbar and the floating bar
BAR = (386, 795, 748, 70)  # the floating bar at the bottom of the diff
RIGHT = (1141, 183, 339, 684)
HEADER = (0, 37, 1480, 50)
PROGRESS = (140, 103, 1200, 12)


def row(index):
    """The y of the middle of the `index`th file row (from 0)."""
    return 272 + 30 * index


def selected(index):
    """The `index`th file row is the current one: its accent edge and its fill."""
    return [at(1, row(index), ACCENT, f"row {index + 1} has the accent edge"),
            at(370, row(index) - 10, SELECTED, f"row {index + 1} is highlighted")]


def badge(index, colour, why):
    """The status letter of the `index`th row: green added, amber modified."""
    return has((14, row(index) - 8, 16, 16), colour, why, least=3, tolerance=30)


def rows(count, shift=0):
    """Exactly `count` files are listed: a status badge in the last row and the bare panel below it. A banner above
    the panels moves the rows down by `shift`."""
    badge = (14, row(count - 1) + shift - 8, 16, 16)
    top = row(count) + shift - 12
    below = (0, top, 379, 866 - top)
    return [lacks(badge, SURFACE, f"a status badge in row {count}", most=100),
            has(below, SURFACE, f"no file after row {count}", least=below[2] * below[3])]


ONE_DRAFT = has((1140, 50, 90, 26), ACCENT, "one draft is counted", least=5, tolerance=40)  # on a remote request
BAR_READY = has(BAR, BUTTON, "the floating bar with Finish review", least=500)
CODE_TAB = at(578, 221, ACCENT, "Changes is the open tab")
OVERVIEW_TAB = at(455, 221, ACCENT, "Overview is the open tab")

