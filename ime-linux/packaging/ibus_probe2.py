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
    print("IBUS_ADDRESS =", addr)
    conn = dbus.connection.Connection(addr)
    obj = conn.get_object("org.freedesktop.IBus", "/org/freedesktop/IBus")
    # Introspect to find RegisterComponent / CreateEngine arg signatures
    iface = dbus.Interface(obj, "org.freedesktop.DBus.Introspectable")
    xml = iface.Introspect()
    for m in re.findall(r'<method name="([^"]+)">(.*?)</method>', xml, re.S):
        name, body = m
        if name in ("RegisterComponent", "CreateEngine", "ListEngines", "GetEnginesByNames"):
            sigs = re.findall(r'<arg[^>]*direction="in"[^>]*type="([^"]+)"', body)
            print("METHOD %s  in-sigs=%s" % (name, sigs))
    # print full method list (short)
    methods = re.findall(r'<method name="([^"]+)"', xml)
    print("ALL METHODS:", methods)

if __name__ == "__main__":
    main()
