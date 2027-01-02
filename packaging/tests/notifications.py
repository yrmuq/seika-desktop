"""Receive a pair of notifications from the packaged client on a private session bus."""

import subprocess
import sys
import time

import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib


NATIVE = "org.freedesktop.Notifications"
PORTAL = "org.freedesktop.portal.Notification"


class Receiver(dbus.service.Object):
    def __init__(self, bus, name, path):
        super().__init__(dbus.service.BusName(name, bus=bus, do_not_queue=True), path)
        self.received = []

    @dbus.service.method(NATIVE, in_signature="susssasa{sv}i", out_signature="u")
    def Notify(self, app, replaces, icon, title, body, actions, hints, timeout):
        self.received.append((app, title, body, hints["desktop-entry"], replaces, hints["urgency"]))
        return 42

    @dbus.service.method(PORTAL, in_signature="sa{sv}", out_signature="")
    def AddNotification(self, key, fields):
        self.received.append((key, fields["title"], fields["body"], fields["priority"]))


def check():
    mode, name, *command = sys.argv[1:]
    DBusGMainLoop(set_as_default=True)
    bus = dbus.SessionBus(private=True)
    native = Receiver(bus, NATIVE, "/org/freedesktop/Notifications")
    portal = Receiver(bus, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop")
    context = GLib.MainContext.default()
    with subprocess.Popen([*command, "--check-notifications"]) as process:
        deadline = time.monotonic() + 30
        try:
            while process.poll() is None and time.monotonic() < deadline:
                while context.pending():
                    context.iteration(False)
                time.sleep(0.005)
        finally:
            if process.poll() is None:
                process.kill()
        if process.wait() != 0:
            sys.exit("Notification check failed or timed out")
    if mode == "flatpak":
        if native.received or not portal.received:
            sys.exit("Expected notifications via the desktop portal")
        key = portal.received[0][0]
        if not key or key == "delivery-check" or portal.received != [
            (key, name, "Test <1> & 2", priority) for priority in ("normal", "urgent")
        ]:
            sys.exit("Invalid portal content, priority or replacement ID")
    else:
        app_id = "io.github.yrmuq.Seika" + (".Dev" if name.endswith(" dev") else "")
        if portal.received or native.received != [
            (name, name, "Test &lt;1&gt; &amp; 2", app_id, 0, 1),
            (name, name, "Test &lt;1&gt; &amp; 2", app_id, 42, 2),
        ]:
            sys.exit("Invalid native content, app identity, priority or replacement ID")
    print(f"{mode} notification delivery and replacement passed")


if __name__ == "__main__":
    check()
