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
engs = bus.ListEngines()
print("total engines:", len(engs))
dada = []
for e in engs:
    # e is a struct; e[0]="IBusEngineDesc", e[2]=name
    try:
        if e[2] == "dada":
            dada.append(e)
    except Exception:
        pass
print("dada engines found:", len(dada))
for e in dada:
    print("  name=", e[2], "longname=", e[3], "lang=", e[5], "layout=", e[9], "rank=", e[10])
    print("  full field count:", len(e))
    # print all fields
    for i, fld in enumerate(e):
        print("    [%d] %r" % (i, fld))
