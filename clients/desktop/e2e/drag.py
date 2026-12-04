#!/usr/bin/env python3
# Drags with the pointer of the walk's virtual display, as a hand on a mouse does. The
# WebDriver's pointer starts an HTML drag in WebKitGTK but never drops it (the drag is the
# toolkit's own, and waits for the display's pointer), so a drag is made through the X
# server's test extension instead.
#
#   drag.py DISPLAY X1 Y1 X2 Y2 [X3 Y3 ...]
#
# Screen pixels: the button goes down at the first point and up at the last. The display is
# named on the command line and never taken from the environment, so this cannot move the
# pointer of the person's own screen by accident.
#
# Needs python3, libX11 and libXtst.

import ctypes
import ctypes.util
import sys
import time


def main() -> None:
    if len(sys.argv) < 6 or len(sys.argv) % 2 != 0 or not sys.argv[1].startswith(":"):
        sys.exit("usage: drag.py DISPLAY X1 Y1 X2 Y2 [X3 Y3 ...]")
    numbers = [int(a) for a in sys.argv[2:]]
    points = list(zip(numbers[0::2], numbers[1::2]))

    x11 = ctypes.CDLL(ctypes.util.find_library("X11"))
    xtst = ctypes.CDLL(ctypes.util.find_library("Xtst"))
    x11.XOpenDisplay.restype = ctypes.c_void_p
    x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
    x11.XFlush.argtypes = [ctypes.c_void_p]
    x11.XCloseDisplay.argtypes = [ctypes.c_void_p]
    xtst.XTestFakeMotionEvent.argtypes = [
        ctypes.c_void_p,
        ctypes.c_int,
        ctypes.c_int,
        ctypes.c_int,
        ctypes.c_ulong,
    ]
    xtst.XTestFakeButtonEvent.argtypes = [
        ctypes.c_void_p,
        ctypes.c_uint,
        ctypes.c_int,
        ctypes.c_ulong,
    ]
    display = x11.XOpenDisplay(sys.argv[1].encode())
    if not display:
        sys.exit(f"drag.py: cannot open display {sys.argv[1]}")

    def move(x: int, y: int) -> None:
        xtst.XTestFakeMotionEvent(display, -1, x, y, 0)
        x11.XFlush(display)
        time.sleep(0.03)

    def glide(a: tuple[int, int], b: tuple[int, int]) -> None:
        steps = max(4, int(max(abs(b[0] - a[0]), abs(b[1] - a[1])) / 8))
        for i in range(1, steps + 1):
            move(a[0] + (b[0] - a[0]) * i // steps, a[1] + (b[1] - a[1]) * i // steps)

    def button(down: bool) -> None:
        xtst.XTestFakeButtonEvent(display, 1, 1 if down else 0, 0)
        x11.XFlush(display)
        time.sleep(0.25)

    move(*points[0])
    time.sleep(0.2)
    button(True)
    for a, b in zip(points, points[1:]):
        glide(a, b)
        time.sleep(0.3)
    button(False)
    x11.XCloseDisplay(display)
    print("dragged", flush=True)


main()
