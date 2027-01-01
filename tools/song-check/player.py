"""A music player on the session bus that follows a plan and takes pictures of the screen."""
import json
import os
import subprocess
import sys
import time

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from gi.repository import GLib

OUT, PLAN = sys.argv[1:3]
NAME = "org.mpris.MediaPlayer2.check"
PLAYER = "org.mpris.MediaPlayer2.Player"


def say(*parts):
    print(f"{time.monotonic() - START:8.2f}", *parts, flush=True)


class Player(dbus.service.Object):
    def __init__(self, bus, plan, loop):
        self.plan, self.loop = plan, loop
        self.status = "Playing"
        self.looks = []
        self.change(plan["songs"][plan["first"]])
        super().__init__(bus, "/org/mpris/MediaPlayer2")

    def change(self, song):
        self.song = song
        self.position = float(song["from"])
        self.since = time.monotonic()

    def place(self):
        passed = time.monotonic() - self.since if self.status == "Playing" else 0.0
        return self.position + passed

    def properties(self):
        song = self.song
        details = {
            "mpris:trackid": dbus.ObjectPath("/check/song"),
            "mpris:length": dbus.Int64(int(song["length"] * 1_000_000)),
            "xesam:title": song["title"],
            "xesam:artist": dbus.Array(song["artists"], signature="s"),
        }
        if song.get("art"):
            details["mpris:artUrl"] = song["art"]
        return {
            "PlaybackStatus": self.status,
            "Rate": dbus.Double(1.0),
            "Metadata": dbus.Dictionary(details, signature="sv"),
            "Position": dbus.Int64(int(self.place() * 1_000_000)),
        }

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature="s", out_signature="a{sv}")
    def GetAll(self, interface):
        if interface != PLAYER:
            return {"Identity": "Check"}
        if not self.looks:
            say("the game asked for the first time")
            self.change(self.song)
            for when, action, value in self.plan["steps"]:
                GLib.timeout_add(int(when * 1000), self.step, action, value)
        self.looks.append(time.monotonic())
        return self.properties()

    def step(self, action, value):
        say(action, value, f"(song at {self.place():.1f} s)")
        if action == "shot":
            path = os.path.join(OUT, value + ".png")
            subprocess.Popen(["import", "-window", "root", path])
        elif action == "status":
            place = self.place()
            self.status = value
            self.position, self.since = place, time.monotonic()
        elif action == "song":
            self.change(self.plan["songs"][value])
        elif action == "run":
            subprocess.Popen(value, shell=True)
        elif action == "leave":
            self.connection.release_name(NAME)
        elif action == "end":
            gaps = [b - a for a, b in zip(self.looks, self.looks[1:])]
            if gaps:
                say(f"asked {len(self.looks)} times, every {sum(gaps) / len(gaps):.2f} s, longest wait {max(gaps):.2f} s")
            self.loop.quit()
        return False


START = time.monotonic()
DBusGMainLoop(set_as_default=True)
bus = dbus.SessionBus()
loop = GLib.MainLoop()
name = dbus.service.BusName(NAME, bus)
player = Player(bus, json.load(open(PLAN, encoding="utf-8")), loop)
say("ready")
GLib.timeout_add_seconds(600, loop.quit)
loop.run()
