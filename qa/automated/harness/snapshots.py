"""The text snapshots kept in the repository: what each command of a terminal workflow printed. Unlike `results/`,
they are meant to be read in a diff, so sandbox paths are replaced by names and very long outputs are cut."""

import os
import shutil

from .terminal import redact

HEAD, TAIL = 120, 40


def shorten(text):
    lines = text.splitlines()
    if len(lines) <= HEAD + TAIL:
        return text
    cut = len(lines) - HEAD - TAIL
    return "\n".join([*lines[:HEAD], f"... [{cut} lines left out of the snapshot] ...", *lines[-TAIL:]]) + "\n"


def save(results, destination, names, secrets=()):
    """Replaces `destination` with the `.txt` files (and `failure.txt`) of `results`."""
    shutil.rmtree(destination, ignore_errors=True)
    if not os.path.isdir(results):
        return
    os.makedirs(destination)
    for name in sorted(os.listdir(results)):
        if not name.endswith(".txt"):
            continue
        with open(os.path.join(results, name), errors="replace") as handle:
            text = handle.read()
        for path, label in sorted(names.items(), key=lambda item: -len(item[0])):
            text = text.replace(os.path.realpath(path), label).replace(path, label)
        with open(os.path.join(destination, name), "w") as handle:
            handle.write(shorten(redact(text, secrets)))
