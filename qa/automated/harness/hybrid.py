"""What the hybrid workflows share: `perusal-cli gui open` and `gui refresh` driving the desktop app."""

import os

from pixels import read_png

from .layout import BAR_READY


def gui_open(ctx, step, label, target=None, app=None, cwd=None, window_manager=None, timeout=240, ready=(BAR_READY,)):
    """Records `perusal-cli gui open TARGET` and returns the app showing it: a running `app` is told over its socket,
    otherwise the command starts one."""
    argv = ["gui", "open", *([target] if target else [])]
    if app is None:
        env = ctx.gui_env(window_manager=window_manager)
        ctx.record(step, label, *argv, cwd=cwd, env=env, expect=[r"started the app on"])
        app = ctx.started_app()
    else:
        ctx.record(step, label, *argv, cwd=cwd, expect=[r"the running app is opening"])
    settled(app, timeout, ready)
    return app


def gui_refresh(ctx, step, label, app):
    """Records `perusal-cli gui refresh` and waits for the app to take the database's content."""
    ctx.record(step, label, "gui", "refresh", expect=[r"told the running app to re-read the database"])
    app.wait_stable(quiet=3, timeout=60)


def settled(app, timeout=240, ready=(BAR_READY,)):
    """Waits until `ready` holds (by default: a review is on screen, dark theme) and the window has stopped changing."""
    app.wait_for(list(ready), timeout=timeout)
    app.wait_stable(quiet=4, timeout=60)


# the diff's file header: the path, then its copy button; the line counts are further right
PATH_ROW = (400, 238, 550, 16)


def current_path(ctx, app):
    """The path of the file on screen, taken with the copy button after it in the diff's header."""
    path = os.path.join(ctx.sandbox, "header.png")
    app.screenshot(path)
    image = read_png(path)
    x, y, width, height = PATH_ROW
    fill = image.at(x + width - 1, y)
    drawn = [column for column in range(x, x + width)
             if any(image.at(column, row) != fill for row in range(y, y + height))]
    ctx.check(drawn, "no file header on screen")
    app.click(drawn[-1] - 5, y + height // 2)
    app.move(760, 700)
    return app.clipboard()
