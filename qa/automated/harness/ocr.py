"""Reads the text in a part of the app's window (tesseract), for what a pixel cannot say: names and counts."""

import os
import shutil
import subprocess


def read(app, box, directory):
    """The words in `box` `(x, y, width, height)`, without blanks, so that spacing cannot fail a comparison."""
    missing = [name for name in ("tesseract", "convert") if not shutil.which(name)]
    if missing:
        raise RuntimeError(f"not installed: {', '.join(missing)}")
    shot, part = os.path.join(directory, "ocr.png"), os.path.join(directory, "ocr-part.png")
    app.screenshot(shot)
    x, y, width, height = box
    # light text on dark, small: enlarged and inverted is what tesseract reads well
    subprocess.run(["convert", shot, "-crop", f"{width}x{height}+{x}+{y}", "+repage", "-resize", "300%",
                    "-colorspace", "Gray", "-negate", part], check=True, timeout=60)
    done = subprocess.run(["tesseract", part, "stdout", "--psm", "6"], check=True, capture_output=True, text=True,
                          timeout=120)
    return "".join(done.stdout.split())
