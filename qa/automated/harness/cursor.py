"""The mouse pointer's picture on an X display (XFixes): a screenshot of a window has no pointer in it."""

import ctypes
import hashlib


class _Image(ctypes.Structure):
    _fields_ = [("x", ctypes.c_short), ("y", ctypes.c_short), ("width", ctypes.c_ushort),
                ("height", ctypes.c_ushort), ("xhot", ctypes.c_ushort), ("yhot", ctypes.c_ushort),
                ("serial", ctypes.c_ulong), ("pixels", ctypes.POINTER(ctypes.c_ulong))]


def shape(display):
    """A short name for the picture the pointer has now; equal pictures have equal names."""
    x11, xfixes = ctypes.CDLL("libX11.so.6"), ctypes.CDLL("libXfixes.so.3")
    x11.XOpenDisplay.restype = ctypes.c_void_p
    x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
    x11.XCloseDisplay.argtypes = [ctypes.c_void_p]
    x11.XFree.argtypes = [ctypes.c_void_p]
    xfixes.XFixesGetCursorImage.restype = ctypes.POINTER(_Image)
    xfixes.XFixesGetCursorImage.argtypes = [ctypes.c_void_p]
    connection = x11.XOpenDisplay(display.encode())
    if not connection:
        raise RuntimeError(f"cannot open the display {display}")
    try:
        found = xfixes.XFixesGetCursorImage(connection)
        image = found.contents
        picture = bytes(f"{image.width} {image.height} {image.xhot} {image.yhot} ", "ascii") + b"".join(
            (image.pixels[i] & 0xffffffff).to_bytes(4, "little") for i in range(image.width * image.height))
        x11.XFree(found)
    finally:
        x11.XCloseDisplay(connection)
    return hashlib.sha256(picture).hexdigest()[:12]
