"""A real desktop notification daemon (dunst) on a private session bus: what `notify-send` sends is what it received."""

import json
import os
import shutil
import subprocess
import time


class Daemon:
    def __init__(self, display, directory):
        missing = [name for name in ("dbus-daemon", "dunst", "dunstctl", "notify-send") if not shutil.which(name)]
        if missing:
            raise RuntimeError(f"not installed: {', '.join(missing)}")
        self.bus = subprocess.Popen(["dbus-daemon", "--session", "--nofork", "--print-address=1"],
                                    stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        self.address = self.bus.stdout.readline().strip()
        config = os.path.join(directory, "dunstrc")
        with open(config, "w") as handle:
            handle.write("[global]\nhistory_length = 100\nmarkup = no\n")
        self.env = dict(os.environ, DISPLAY=display, DBUS_SESSION_BUS_ADDRESS=self.address)
        self.env.pop("WAYLAND_DISPLAY", None)
        self.server = subprocess.Popen(["dunst", "-config", config], env=self.env, stdout=subprocess.DEVNULL,
                                       stderr=subprocess.DEVNULL)
        deadline = time.monotonic() + 20
        while self._ctl("is-paused").returncode:
            if time.monotonic() > deadline:
                self.close()
                raise RuntimeError("dunst did not start")
            time.sleep(0.2)

    def _ctl(self, *args):
        return subprocess.run(["dunstctl", *args], env=self.env, capture_output=True, text=True, timeout=30)

    def shown(self):
        """Every notification received so far, oldest first, as `title: body`."""
        time.sleep(1)  # the app sends from a thread of its own
        self._ctl("close-all")  # only a closed notification is in the history
        entries = json.loads(self._ctl("history").stdout)["data"][0]
        return [f"{e['summary']['data']}: {e['body']['data']}" for e in sorted(entries, key=lambda e: e["id"]["data"])]

    def close(self):
        for process in (self.server, self.bus):
            process.terminate()
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
