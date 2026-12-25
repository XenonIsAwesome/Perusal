"""The virtual desktop (Xvfb) and the desktop app on it: keys, mouse, and screenshots of the app window only."""

import hashlib
import os
import select
import shutil
import subprocess
import time

SCREEN = "1600x1000x24"


class GuiError(Exception):
    pass


def tool(*argv, env=None, check=True):
    done = subprocess.run(argv, capture_output=True, env=env, timeout=60)
    if check and done.returncode:
        raise GuiError(f"{' '.join(argv[:2])}: {done.stderr.decode(errors='replace').strip()}")
    return done.stdout


class Desktop:
    """A private X server. No window manager: the app is the only window, so nothing else can be in a picture."""

    def __init__(self, screen=SCREEN):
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

    def close(self):
        self.server.terminate()
        try:
            self.server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.server.kill()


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

    def key(self, *keys):
        """xdotool key names: `t`, `slash`, `ctrl+shift+p`, `Return`, `Escape`."""
        for name in keys:
            self.xdotool("key", "--clearmodifiers", name)
        self.wait_stable()

    def type(self, text):
        self.xdotool("type", "--clearmodifiers", "--delay", "20", text)
        self.wait_stable()

    def click(self, x, y):
        """Window coordinates."""
        self.xdotool("mousemove", "--window", self.window, str(x), str(y))
        self.xdotool("click", "1")
        self.wait_stable()

    def screenshot(self, path):
        """Saves the app window, and nothing else of the desktop, as a PNG."""
        self.alive()
        tool("import", "-window", self.window, path, env=self.env)
        colours = int(tool("identify", "-format", "%k", path))
        if colours < 16:
            raise GuiError(f"{os.path.basename(path)} is blank ({colours} colours); see {self.log}")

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
        needed += ["Xvfb", "xdotool", "import", "identify"]
    return [name for name in needed if not shutil.which(name)]
