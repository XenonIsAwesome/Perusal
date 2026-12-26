"""What the hybrid workflows share: `perusal-cli gui open` and `gui refresh` driving the desktop app."""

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
