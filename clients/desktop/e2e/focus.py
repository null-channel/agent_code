#!/usr/bin/env python3
# Takes the keyboard focus away from the app's window on the walk's virtual display (there
# is no window manager there to do it), so the app sees itself in the background and shows
# notifications. Opens a small window, focuses it, prints "focused" and stays until killed.
#
# Needs python3 with PyGObject and GTK 3.

import gi

gi.require_version("Gtk", "3.0")
from gi.repository import GLib, Gtk  # noqa: E402

window = Gtk.Window(title="walk: focus elsewhere")
window.set_default_size(200, 80)
window.move(1000, 700)
window.show_all()


def grab():
    window.present()
    gdk = window.get_window()
    if gdk is not None:
        gdk.focus(Gtk.get_current_event_time())
    print("focused", flush=True)
    return False


GLib.timeout_add(300, grab)
window.connect("destroy", Gtk.main_quit)
Gtk.main()
