#!/usr/bin/env python3
import os
import dbus

def get_ibus_address():
    busdir = os.path.expanduser("~/.config/ibus/bus")
    wayland = x11 = None
    for f in os.listdir(busdir):
        if f.endswith("-unix-wayland-0"): wayland = f
        elif f.endswith("-unix-0"): x11 = f
    target = wayland or x11
    with open(os.path.join(busdir, target)) as fh:
        for line in fh:
            if line.startswith("IBUS_ADDRESS="):
                return line.strip().split("=", 1)[1]

addr = get_ibus_address()
conn = dbus.connection.Connection(addr)
bus = dbus.Interface(conn.get_object("org.freedesktop.IBus",
                                     "/org/freedesktop/IBus"),
                      "org.freedesktop.IBus")
try:
    res = bus.GetEnginesByNames(["dada"])
    print("GetEnginesByNames(['dada']) ->", res)
except Exception as ex:
    print("GetEnginesByNames ERROR:", repr(ex))

# also try ListActiveEngines
try:
    act = bus.ListActiveEngines()
    print("ListActiveEngines count:", len(act))
except Exception as ex:
    print("ListActiveEngines ERROR:", repr(ex))

# scan ListEngines for dada (case-insensitive) just in case
engs = bus.ListEngines()
hits = [e[2] for e in engs if isinstance(e, (list, tuple)) and len(e) > 2 and "dada" in str(e[2]).lower()]
print("ListEngines dada-ish:", hits)
print("total:", len(engs))
