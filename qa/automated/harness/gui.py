"""The virtual desktop (Xvfb) and the desktop app on it: keys, mouse, and screenshots of the app window only."""

import hashlib
import os
import select
import shutil
import signal
import subprocess
import time

import pixels

SCREEN = "1600x1000x24"


class GuiError(Exception):
    pass


def tool(*argv, env=None, check=True):
    done = subprocess.run(argv, capture_output=True, env=env, timeout=60)
    if check and done.returncode:
        raise GuiError(f"{' '.join(argv[:2])}: {done.stderr.decode(errors='replace').strip()}")
    return done.stdout


class Desktop:
    """A private X server. No window manager unless one is asked for: the app is the only window."""

    def __init__(self, screen=SCREEN, window_manager=None):
        self.wm = None
        read, write = os.pipe()
        self.server = subprocess.Popen(
            ["Xvfb", "-displayfd", str(write), "-screen", "0", screen, "-nolisten", "tcp"],
            pass_fds=(write,), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        os.close(write)
        number = b""
        deadline = time.monotonic() + 20
        while not number.endswith(b"\n") and time.monotonic() < deadline:
            if select.select([read], [], [], 0.5)[0]:
                chunk = os.read(read, 16)
                if not chunk:
                    break
                number += chunk
        os.close(read)
        if not number.endswith(b"\n"):
            self.close()
            raise GuiError("Xvfb did not start")
        self.display = f":{int(number)}"
        if window_manager:
            self.wm = subprocess.Popen([window_manager], env=dict(os.environ, DISPLAY=self.display),
                                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            time.sleep(1.5)

    def close(self):
        if self.wm:
            self.wm.terminate()
            try:
                self.wm.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.wm.kill()
        self.server.terminate()
        try:
            self.server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.server.kill()


class _Started:
    """As much of `subprocess.Popen` as `App` needs, for a process that is not a child of this one."""

    def __init__(self, pid):
        self.pid, self.returncode = pid, None

    def poll(self):
        try:
            with open(f"/proc/{self.pid}/stat") as handle:
                gone = handle.read().rsplit(")", 1)[1].split()[0] == "Z"
        except FileNotFoundError:
            gone = True
        self.returncode = 0 if gone else None
        return self.returncode

    def terminate(self):
        if self.poll() is None:
            os.kill(self.pid, signal.SIGTERM)

    def kill(self):
        if self.poll() is None:
            os.kill(self.pid, signal.SIGKILL)

    def wait(self, timeout=None):
        deadline = time.monotonic() + (timeout or 60)
        while self.poll() is None:
            if time.monotonic() >= deadline:
                raise subprocess.TimeoutExpired(str(self.pid), timeout)
            time.sleep(0.2)
        return self.returncode


class App:
    """The running desktop app. Use as a context manager, or call `close`."""

    def __init__(self, argv, env, cwd, log, desktop, settle=60):
        self.env = dict(env, DISPLAY=desktop.display)
        self.env.pop("WAYLAND_DISPLAY", None)
        with open(log, "ab") as handle:
            self.process = subprocess.Popen(argv, env=self.env, cwd=cwd, stdout=handle, stderr=handle,
                                            start_new_session=True)
        self.log = log
        try:
            self.window = self._find_window(settle)
            self.xdotool("windowfocus", "--sync", self.window)
            self.wait_stable()
        except BaseException:
            self.close()
            raise

    @classmethod
    def attach(cls, desktop, env, pid, log="", settle=60):
        """The window of an app another program started (`perusal-cli gui open`); `close` stops it by its pid."""
        app = cls.__new__(cls)
        app.env = dict(env, DISPLAY=desktop.display)
        app.process, app.log = _Started(pid), log
        app.window = app._find_window(settle)
        app.xdotool("windowfocus", "--sync", app.window)
        app.wait_stable()
        return app

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()

    def alive(self):
        if self.process.poll() is not None:
            raise GuiError(f"the app exited with {self.process.returncode}; see {self.log}")

    def xdotool(self, *args):
        return tool("xdotool", *args, env=self.env)

    def _find_window(self, timeout):
        """The app's own window: of the viewable windows of its process, the largest."""
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            self.alive()
            found = tool("xdotool", "search", "--onlyvisible", "--pid", str(self.process.pid),
                         env=self.env, check=False).split()
            sizes = []
            for window in found:
                out = tool("xdotool", "getwindowgeometry", "--shell", window.decode(), env=self.env, check=False)
                geometry = dict(line.split("=", 1) for line in out.decode().split())
                sizes.append((int(geometry.get("WIDTH", 0)) * int(geometry.get("HEIGHT", 0)), window.decode()))
            if sizes and max(sizes)[0] > 10_000:
                return max(sizes)[1]
            time.sleep(0.2)
        raise GuiError(f"no app window after {timeout} s; see {self.log}")

    def pixels(self, region=None):
        """A digest of the window's pixels, or of its `region` `(x, y, width, height)`: to check something changed."""
        crop = ["-crop", "{2}x{3}+{0}+{1}".format(*region), "+repage"] if region else []
        data = tool("import", "-window", self.window, *crop, "-depth", "8", "rgb:-", env=self.env)
        return hashlib.sha256(data).hexdigest()

    def wait_stable(self, quiet=1.0, timeout=20):
        """Waits until the window stops changing for `quiet` seconds. A window that never settles (an animation) is
        given up on after `timeout`."""
        deadline = time.monotonic() + timeout
        last, since = None, time.monotonic()
        while time.monotonic() < deadline:
            self.alive()
            now = self.pixels()
            if now != last:
                last, since = now, time.monotonic()
            elif time.monotonic() - since >= quiet:
                return
            time.sleep(0.2)

    def key(self, *keys, settle=True):
        """xdotool key names: `t`, `slash`, `ctrl+shift+p`, `Return`, `Escape`."""
        for name in keys:
            self.xdotool("key", "--clearmodifiers", name)
        if settle:
            self.wait_stable()

    def type(self, text):
        for number, line in enumerate(text.split("\n")):
            if number:
                self.xdotool("key", "--clearmodifiers", "Return")  # `type` would send Linefeed, which no one presses
            if line:
                self.xdotool("type", "--clearmodifiers", "--delay", "20", "--", line)
        self.wait_stable()

    def paste(self, text):
        """Puts `text` on the clipboard and presses Ctrl+V, as a person pasting a URL would."""
        # xclip stays behind to serve the clipboard, so it must not hold a pipe of ours; it ends with the X server.
        subprocess.run(["xclip", "-selection", "clipboard", "-i"], input=text.encode(), env=self.env, check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=30)
        self.key("ctrl+v")

    def clipboard(self):
        """What the app last put on the clipboard: text the runner can compare, which a picture is not."""
        done = subprocess.run(["xclip", "-selection", "clipboard", "-o"], env=self.env, capture_output=True, timeout=30)
        return done.stdout.decode(errors="replace")

    def move(self, x, y):
        self.xdotool("mousemove", "--window", self.window, str(x), str(y))
        time.sleep(0.2)  # the app has to see the pointer arrive before a button goes down

    def click(self, x, y, button=1, modifier=None, repeat=1, settle=True):
        """Window coordinates. `button` 2 is the middle one; `modifier` is `ctrl` or `shift`; `repeat` 2 double clicks."""
        self.move(x, y)
        if modifier:
            self.xdotool("keydown", modifier)
            time.sleep(0.2)
        self.xdotool("click", "--repeat", str(repeat), "--delay", "80", str(button))
        if modifier:
            time.sleep(0.2)
            self.xdotool("keyup", modifier)
        if settle:
            self.wait_stable()

    def drag(self, start, end):
        self.move(*start)
        self.xdotool("mousedown", "1")
        for step in range(1, 9):
            self.move(start[0] + (end[0] - start[0]) * step // 8, start[1] + (end[1] - start[1]) * step // 8)
        self.xdotool("mouseup", "1")
        self.wait_stable()

    def geometry(self):
        """`(x, y, width, height)` of the window on the desktop."""
        out = self.xdotool("getwindowgeometry", "--shell", self.window)
        found = dict(line.split("=", 1) for line in out.decode().split())
        return tuple(int(found[k]) for k in ("X", "Y", "WIDTH", "HEIGHT"))

    def drag_window(self, start, by):
        """Drags from `start` (window coordinates) by `by`, in screen coordinates: for moving and resizing the window
        itself, where window coordinates would move along with it."""
        x, y, _, _ = self.geometry()
        self.move(*start)
        self.xdotool("mousedown", "1")
        for step in range(1, 9):
            self.xdotool("mousemove", str(x + start[0] + by[0] * step // 8), str(y + start[1] + by[1] * step // 8))
            time.sleep(0.05)
        self.xdotool("mouseup", "1")
        self.wait_stable()

    def mapped(self):
        """Whether the window is on the screen: a minimized one is not."""
        return b"IsViewable" in tool("xwininfo", "-id", self.window, env=self.env)

    def activate(self):
        """Brings the window back and gives it the keyboard, as a click on its taskbar entry would."""
        self.xdotool("windowactivate", "--sync", self.window)
        time.sleep(1)

    def double_click(self, x, y):
        """Two presses held as long as a hand holds them: a window manager that starts moving the window on the first
        one has to take the pointer before the button comes up, or it keeps the second press for itself."""
        self.move(x, y)
        for _ in range(2):
            self.xdotool("mousedown", "1")
            time.sleep(0.12)
            self.xdotool("mouseup", "1")
            time.sleep(0.08)
        self.wait_stable()

    def image(self):
        """The window as it is now."""
        self.alive()
        _, _, width, height = self.geometry()
        data = tool("import", "-window", self.window, "-depth", "8", "rgb:-", env=self.env)
        return pixels.Image(width, height, data)

    def wait_for(self, spots, timeout=90):
        """Waits until every spot holds (the network and the app's background work take their time)."""
        deadline = time.monotonic() + timeout
        while True:
            wrong = pixels.failures(self.image(), spots)
            if not wrong:
                return
            if time.monotonic() >= deadline:
                raise GuiError("; ".join(wrong))
            time.sleep(0.5)

    def find(self, colour, box, timeout=30):
        """The centre of the pixels of `colour` in `box`: where to click a thing whose place depends on the text."""
        deadline = time.monotonic() + timeout
        while True:
            found = self.image().matches(box, colour)
            if found:
                xs, ys = [x for x, _ in found], [y for _, y in found]
                return (min(xs) + max(xs)) // 2, (min(ys) + max(ys)) // 2
            if time.monotonic() >= deadline:
                raise GuiError(f"no {colour} in box {box}")
            time.sleep(0.5)

    def screenshot(self, path):
        """Saves the app window, and nothing else of the desktop, as a PNG."""
        self.alive()
        tool("import", "-window", self.window, "-depth", "8", "-define", "png:color-type=2", path, env=self.env)
        colours = int(tool("identify", "-format", "%k", path))
        if colours < 16:
            raise GuiError(f"{os.path.basename(path)} is blank ({colours} colours); see {self.log}")

    def wait_exit(self, timeout=90):
        """Waits for the app to quit by itself, as after its quit prompt."""
        try:
            self.process.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            raise GuiError(f"the app is still running {timeout} s after it was told to quit; see {self.log}")

    def close(self):
        if self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()


def missing_tools(kind):
    """The programs a test of this type needs and the machine lacks."""
    needed = ["git"]
    if kind in ("terminal", "hybrid"):
        needed.append("asciinema")
    if kind in ("gui", "hybrid"):
        needed += ["Xvfb", "xdotool", "xclip", "xwininfo", "import", "identify"]
    return [name for name in needed if not shutil.which(name)]
