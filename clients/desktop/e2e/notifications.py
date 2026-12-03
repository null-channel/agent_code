#!/usr/bin/env python3
# A stand-in notification server for the end-to-end walk, on the walk's private session bus
# (never the person's own). It implements org.freedesktop.Notifications, writes each Notify
# call as a JSON line to the file given as the first argument, and has one extra method,
# dev.agentcode.Test.Click(id), which "clicks" a notification: it emits ActionInvoked(id,
# "default") and then NotificationClosed(id, 2), as a real server does.
#
# Needs python3 with PyGObject (gi). Run: notifications.py <log file>

import json
import sys

from gi.repository import Gio, GLib

XML = """
<node>
  <interface name="org.freedesktop.Notifications">
    <method name="Notify">
      <arg type="s" direction="in"/><arg type="u" direction="in"/><arg type="s" direction="in"/>
      <arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="as" direction="in"/>
      <arg type="a{sv}" direction="in"/><arg type="i" direction="in"/>
      <arg type="u" direction="out"/>
    </method>
    <method name="CloseNotification"><arg type="u" direction="in"/></method>
    <method name="GetCapabilities"><arg type="as" direction="out"/></method>
    <method name="GetServerInformation">
      <arg type="s" direction="out"/><arg type="s" direction="out"/>
      <arg type="s" direction="out"/><arg type="s" direction="out"/>
    </method>
    <signal name="ActionInvoked"><arg type="u"/><arg type="s"/></signal>
    <signal name="NotificationClosed"><arg type="u"/><arg type="u"/></signal>
  </interface>
  <interface name="dev.agentcode.Test">
    <method name="Click"><arg type="u" direction="in"/></method>
  </interface>
</node>
"""

PATH = "/org/freedesktop/Notifications"
IFACE = "org.freedesktop.Notifications"
log_path = sys.argv[1]
next_id = [0]
connection = [None]


def emit(name, params):
    connection[0].emit_signal(None, PATH, IFACE, name, params)


def on_call(conn, sender, path, iface, method, params, invocation):
    if method == "Notify":
        app, _replaces, _icon, summary, body, actions, _hints, timeout = params.unpack()
        next_id[0] += 1
        nid = next_id[0]
        with open(log_path, "a", encoding="utf-8") as f:
            f.write(
                json.dumps(
                    {
                        "id": nid,
                        "app": app,
                        "summary": summary,
                        "body": body,
                        "actions": actions,
                        "timeout": timeout,
                    }
                )
                + "\n"
            )
        invocation.return_value(GLib.Variant("(u)", (nid,)))
    elif method == "CloseNotification":
        (nid,) = params.unpack()
        emit("NotificationClosed", GLib.Variant("(uu)", (nid, 3)))
        invocation.return_value(None)
    elif method == "GetCapabilities":
        invocation.return_value(GLib.Variant("(as)", (["actions", "body"],)))
    elif method == "GetServerInformation":
        invocation.return_value(GLib.Variant("(ssss)", ("e2e", "agentcode", "1", "1.2")))
    elif method == "Click":
        (nid,) = params.unpack()
        emit("ActionInvoked", GLib.Variant("(us)", (nid, "default")))
        emit("NotificationClosed", GLib.Variant("(uu)", (nid, 2)))
        invocation.return_value(None)


def on_bus(conn, _name):
    connection[0] = conn
    info = Gio.DBusNodeInfo.new_for_xml(XML)
    for iface in info.interfaces:
        conn.register_object(PATH, iface, on_call, None, None)


def on_name(_conn, _name):
    print("ready", flush=True)


Gio.bus_own_name(
    Gio.BusType.SESSION,
    IFACE,
    Gio.BusNameOwnerFlags.NONE,
    on_bus,
    on_name,
    lambda *_: sys.exit(1),
)
GLib.MainLoop().run()
