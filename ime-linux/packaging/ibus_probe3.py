#!/usr/bin/env python3
import os, sys, re
import dbus

def get_ibus_address():
    home = os.path.expanduser("~")
    busdir = os.path.join(home, ".config", "ibus", "bus")
    wayland = x11 = None
    for f in os.listdir(busdir):
        if f.endswith("-unix-wayland-0"): wayland = f
        elif f.endswith("-unix-0"): x11 = f
    target = wayland or x11
    if not target: return None
    with open(os.path.join(busdir, target)) as fh:
        for line in fh:
            if line.startswith("IBUS_ADDRESS="):
                return line.strip().split("=", 1)[1]
    return None

def main():
    addr = get_ibus_address()
    conn = dbus.connection.Connection(addr)
    obj = conn.get_object("org.freedesktop.IBus", "/org/freedesktop/IBus")
    iface = dbus.Interface(obj, "org.freedesktop.DBus.Introspectable")
    xml = iface.Introspect()
    for name in ("RegisterComponent", "CreateEngine"):
        m = re.search(r'<method name="%s">(.*?)</method>' % re.escape(name), xml, re.S)
        print("==== %s ====" % name)
        print(m.group(1).strip() if m else "NOT FOUND")

if __name__ == "__main__":
    main()
