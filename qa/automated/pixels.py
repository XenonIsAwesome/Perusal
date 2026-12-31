#!/usr/bin/env python3
"""Checks the colour of pixels at set spots of a screenshot.

    pixels.py check DIR...     check every screenshot listed in a `pixels.json` under DIR
    pixels.py at PNG X,Y...    print the colour at each spot (for writing new checks)

A `pixels.json` lists, per screenshot, the spots that show the result is right:

    {"step01-01-x.png": [
        {"at": [10, 20], "colour": "#2f81f7", "why": "the tab is underlined"},
        {"box": [0, 0, 100, 40], "colour": "#3fb950", "min": 20, "why": "a green icon"},
        {"box": [0, 0, 100, 40], "colour": "#f85149", "max": 0, "why": "no error"}
    ]}

`at` is one pixel; `box` (x, y, width, height) counts the pixels of the colour in it: at least `min` (default 1), or at most
`max`. A colour matches when each channel is within `tolerance` (default 6). Exit: 0 all spots pass, 1 one does not, 2 usage.
Standard library only.
"""

import json
import os
import re
import struct
import sys
import zlib

TOLERANCE = 6
MANIFEST = "pixels.json"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))


def theme(name="dark"):
    """The colours of a built-in theme by key (`accent`, `added`, `ci_passed`, ...)."""
    with open(os.path.join(ROOT, "crates", "app", "themes", f"{name}.toml"), encoding="utf-8") as handle:
        return dict(re.findall(r'^(\w+) = "(#[0-9a-fA-F]{6})"', handle.read(), flags=re.M))


def rgb(colour):
    if not re.fullmatch(r"#[0-9a-fA-F]{6}", colour):
        raise ValueError(f"'{colour}' is not a #rrggbb colour")
    return tuple(bytes.fromhex(colour[1:]))


def at(x, y, colour, why="", tolerance=TOLERANCE):
    return {"at": [x, y], "colour": colour, "why": why, "tolerance": tolerance}


def has(box, colour, why="", least=1, tolerance=TOLERANCE):
    return {"box": list(box), "colour": colour, "min": least, "why": why, "tolerance": tolerance}


def lacks(box, colour, why="", most=0, tolerance=TOLERANCE):
    return {"box": list(box), "colour": colour, "max": most, "why": why, "tolerance": tolerance}


class Image:
    """8-bit RGB pixels, row by row."""

    def __init__(self, width, height, data):
        if len(data) != width * height * 3:
            raise ValueError(f"{len(data)} bytes are not {width}x{height} RGB")
        self.width, self.height, self.data = width, height, data

    def at(self, x, y):
        if not (0 <= x < self.width and 0 <= y < self.height):
            raise ValueError(f"({x}, {y}) is outside the {self.width}x{self.height} picture")
        start = (y * self.width + x) * 3
        return tuple(self.data[start:start + 3])

    def matches(self, box, colour, tolerance=TOLERANCE):
        """The `(x, y)` of every pixel of the box that has the colour."""
        x, y, w, h = box
        if x < 0 or y < 0 or x + w > self.width or y + h > self.height:
            raise ValueError(f"box {box} is outside the {self.width}x{self.height} picture")
        low = [max(0, c - tolerance) for c in rgb(colour)]
        high = [min(255, c + tolerance) for c in rgb(colour)]
        data, found = self.data, []
        for row in range(y, y + h):
            start = (row * self.width + x) * 3
            line = data[start:start + w * 3]
            for column, (r, g, b) in enumerate(zip(line[0::3], line[1::3], line[2::3])):
                if low[0] <= r <= high[0] and low[1] <= g <= high[1] and low[2] <= b <= high[2]:
                    found.append((x + column, row))
        return found


def read_png(path):
    """Decodes an 8-bit, non-interlaced PNG (grey, RGB, palette or RGBA)."""
    with open(path, "rb") as handle:
        blob = handle.read()
    if blob[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError(f"{path} is not a PNG")
    offset, idat, palette, header = 8, [], b"", None
    while offset < len(blob):
        length, kind = struct.unpack(">I4s", blob[offset:offset + 8])
        body = blob[offset + 8:offset + 8 + length]
        offset += 12 + length
        if kind == b"IHDR":
            header = struct.unpack(">IIBBBBB", body)
        elif kind == b"PLTE":
            palette = body
        elif kind == b"IDAT":
            idat.append(body)
        elif kind == b"IEND":
            break
    width, height, depth, colour_type, _, _, interlace = header
    channels = {0: 1, 2: 3, 3: 1, 6: 4}.get(colour_type)
    if depth != 8 or interlace or channels is None:
        raise ValueError(f"{path}: only 8-bit non-interlaced PNGs are read (depth {depth}, type {colour_type})")
    raw = zlib.decompress(b"".join(idat))
    stride = width * channels
    previous, rows = bytearray(stride), []
    for y in range(height):
        start = y * (stride + 1)
        kind, line = raw[start], bytearray(raw[start + 1:start + 1 + stride])
        if kind == 1:  # left
            for i in range(channels, stride):
                line[i] = (line[i] + line[i - channels]) & 255
        elif kind == 2:  # up
            line = bytearray((a + b) & 255 for a, b in zip(line, previous))
        elif kind == 3:  # average
            for i in range(stride):
                left = line[i - channels] if i >= channels else 0
                line[i] = (line[i] + (left + previous[i]) // 2) & 255
        elif kind == 4:  # Paeth
            for i in range(stride):
                a = line[i - channels] if i >= channels else 0
                b = previous[i]
                c = previous[i - channels] if i >= channels else 0
                pa, pb, pc = abs(b - c), abs(a - c), abs(a + b - 2 * c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(line)
        previous = line
    data = b"".join(rows)
    if colour_type == 0:
        data = bytes(v for v in data for _ in range(3))
    elif colour_type == 3:
        data = b"".join(palette[v * 3:v * 3 + 3] for v in data)
    elif colour_type == 6:
        out = bytearray(width * height * 3)
        for c in range(3):
            out[c::3] = data[c::4]
        data = bytes(out)
    return Image(width, height, data)


def failures(image, spots):
    """One line per spot that does not hold."""
    wrong = []
    for spot in spots:
        colour, tolerance = spot["colour"], spot.get("tolerance", TOLERANCE)
        why = f" ({spot['why']})" if spot.get("why") else ""
        if "at" in spot:
            x, y = spot["at"]
            found = image.at(x, y)
            if any(abs(a - b) > tolerance for a, b in zip(found, rgb(colour))):
                wrong.append(f"({x}, {y}) is #{bytes(found).hex()}, expected {colour}{why}")
            continue
        count = len(image.matches(spot["box"], colour, tolerance))
        if "max" in spot:
            if count > spot["max"]:
                wrong.append(f"box {spot['box']} has {count} pixels of {colour}, at most {spot['max']} expected{why}")
        elif count < spot.get("min", 1):
            wrong.append(f"box {spot['box']} has {count} pixels of {colour}, at least {spot.get('min', 1)} expected{why}")
    return wrong


def check_folder(folder):
    """`(screenshots checked, failure lines)` for every `pixels.json` under `folder`."""
    checked, wrong = 0, []
    for root, _, names in sorted(os.walk(folder)):
        if MANIFEST not in names:
            continue
        with open(os.path.join(root, MANIFEST), encoding="utf-8") as handle:
            shots = json.load(handle)
        for name, spots in sorted(shots.items()):
            path = os.path.join(root, name)
            checked += 1
            if not spots:
                wrong.append(f"{path}: no spots to check")
                continue
            try:
                wrong += [f"{path}: {line}" for line in failures(read_png(path), spots)]
            except (OSError, ValueError) as error:
                wrong.append(f"{path}: {error}")
    return checked, wrong


def main(argv):
    if len(argv) >= 2 and argv[0] == "check":
        total, wrong = 0, []
        for folder in argv[1:]:
            checked, lines = check_folder(folder)
            if not checked:
                lines = [f"{folder}: no {MANIFEST} found"]
            total, wrong = total + checked, wrong + lines
        print("\n".join(wrong + [f"{total} screenshots checked, {len(wrong)} failures"]))
        return 1 if wrong else 0
    if len(argv) >= 3 and argv[0] == "at":
        image = read_png(argv[1])
        for spot in argv[2:]:
            x, y = (int(v) for v in spot.split(","))
            print(f"({x}, {y}) #{bytes(image.at(x, y)).hex()}")
        return 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
