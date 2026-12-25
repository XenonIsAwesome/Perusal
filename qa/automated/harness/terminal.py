"""Terminal recorder: runs one command in a pseudo terminal under asciinema, giving a replayable `.cast` and a plain
`.txt` snapshot of what it printed. asciinema (not vhs) because it is one small distro package, needs no browser or
ffmpeg, and its recordings are text that can be compared and searched."""

import json
import os
import re
import shlex
import signal
import subprocess
import tempfile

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


def redact(text, secrets):
    for secret in secrets:
        text = text.replace(secret, "[redacted]")
    return text


def record(argv, stem, env, cwd, secrets=(), timeout=120):
    """Runs `argv`, writes `<stem>.cast` and `<stem>.txt`, returns `(exit code, plain output)`."""
    with tempfile.TemporaryDirectory() as scratch:
        status = os.path.join(scratch, "status")
        raw = os.path.join(scratch, "cast")
        command = f"{shlex.join(argv)}; echo $? > {shlex.quote(status)}"
        rec = subprocess.Popen(
            ["asciinema", "rec", "--quiet", "--overwrite", "--cols", str(COLUMNS), "--rows", str(ROWS),
             "--command", command, raw],
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE, cwd=cwd,
            env=dict(env, SHELL="/bin/sh"), start_new_session=True,
        )
        try:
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
            cast = redact(handle.read(), secrets)
    text = redact(plain(cast_output(cast)), secrets)
    with open(f"{stem}.cast", "w") as handle:
        handle.write(cast)
    with open(f"{stem}.txt", "w") as handle:
        handle.write(f"$ {redact(shlex.join(argv), secrets)}\n{text}[exit {code}]\n")
    return code, text
