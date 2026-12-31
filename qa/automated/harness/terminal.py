"""Terminal recorder: runs one command in a pseudo terminal under asciinema, giving a replayable `.cast` and a plain
`.txt` snapshot of what it printed. asciinema (not vhs) because it is one small distro package, needs no browser or
ffmpeg, and its recordings are text that can be compared and searched."""

import fcntl
import json
import os
import re
import select
import shlex
import signal
import struct
import subprocess
import tempfile
import termios
import time

COLUMNS, ROWS = 120, 40
ANSI = re.compile(r"\x1b(\[[0-9;:?<>=]*[ -/]*[@-~]|\][^\x07\x1b]*(\x07|\x1b\\)|[PX^_][^\x1b]*\x1b\\|[()][A-Z0-9]|.)")


class CommandTimeout(Exception):
    pass


def plain(text):
    """Terminal output as a person reads it: no escape codes, and a carriage return restarts the line."""
    text = ANSI.sub("", text).replace("\r\n", "\n")
    lines = [line.rstrip("\r").rsplit("\r", 1)[-1] for line in text.split("\n")]
    return "\n".join(line.rstrip() for line in lines).rstrip("\n") + "\n"


def cast_output(cast):
    """Everything a `.cast` (asciicast v2) wrote to the screen."""
    lines = cast.splitlines()[1:]  # the first line is the header
    return "".join(data for _, kind, data in map(json.loads, lines) if kind == "o")


class SecretLeaked(Exception):
    """A command printed a token. The saved files are redacted, so this is the only trace."""


def redact(text, secrets):
    for secret in secrets:
        text = text.replace(secret, "[redacted]")
    return text


def _own_terminal():
    """Makes standard input the controlling terminal: the recorder reads what is typed from `/dev/tty`, not from stdin."""
    fcntl.ioctl(0, termios.TIOCSCTTY, 0)


def _drive(rec, master, inputs, deadline):
    """Plays the person: for each `(pattern, keys)`, waits until the screen shows `pattern` and types `keys`."""
    seen, waiting = "", list(inputs)
    while rec.poll() is None and time.monotonic() < deadline:
        if select.select([master], [], [], 0.05)[0]:
            try:
                seen += os.read(master, 65536).decode(errors="replace")
            except OSError:  # the recorder closed its side
                break
        if waiting and re.search(waiting[0][0], plain(seen)):
            time.sleep(0.2)  # a prompt is printed before it is read
            os.write(master, waiting.pop(0)[1].encode())
            seen = ""


def record(argv, stem, env, cwd, secrets=(), timeout=120, inputs=(), display=None):
    """Runs `argv`, writes `<stem>.cast` and `<stem>.txt`, returns `(exit code, plain output)`. `inputs` are
    `(pattern, keys)` pairs typed at the terminal the command sees."""
    with tempfile.TemporaryDirectory() as scratch:
        status = os.path.join(scratch, "status")
        raw = os.path.join(scratch, "cast")
        command = f"{shlex.join(argv)}; echo $? > {shlex.quote(status)}"
        master, slave = os.openpty() if inputs else (None, None)
        if inputs:
            fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", ROWS, COLUMNS, 0, 0))
        rec = subprocess.Popen(
            ["asciinema", "rec", "--quiet", "--overwrite", "--cols", str(COLUMNS), "--rows", str(ROWS),
             "--command", command, raw],
            stdin=slave if inputs else subprocess.DEVNULL, stdout=slave if inputs else subprocess.PIPE,
            stderr=subprocess.PIPE, cwd=cwd, env=dict(env, SHELL="/bin/sh"), start_new_session=True,
            preexec_fn=_own_terminal if inputs else None,
        )
        try:
            if inputs:
                os.close(slave)
                try:
                    _drive(rec, master, inputs, time.monotonic() + timeout)
                finally:
                    os.close(master)
            _, errors = rec.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            os.killpg(rec.pid, signal.SIGKILL)  # our own session: the recorder and the command under it
            rec.communicate()
            raise CommandTimeout(f"`{shlex.join(argv)}` took longer than {timeout} s") from None
        if rec.returncode or not os.path.exists(status):
            raise RuntimeError(f"asciinema failed: {errors.decode(errors='replace').strip()}")
        with open(status) as handle:
            code = int(handle.read())
        with open(raw) as handle:
            raw_cast = handle.read()
        leaked = any(secret in raw_cast or secret in plain(cast_output(raw_cast)) for secret in secrets)
        cast = redact(raw_cast, secrets)
    text = redact(plain(cast_output(cast)), secrets)
    with open(f"{stem}.cast", "w") as handle:
        handle.write(cast)
    with open(f"{stem}.txt", "w") as handle:
        handle.write(f"$ {redact(display or shlex.join(argv), secrets)}\n{text}[exit {code}]\n")
    if leaked:
        raise SecretLeaked(f"a token is in the output, see {stem}.txt (redacted there)")
    return code, text
