#!/usr/bin/env python3
import os, sys
import dbus

def get_ibus_address():
    home = os.path.expanduser("~")
    busdir = os.path.join(home, ".config", "ibus", "bus")
    wayland = None
    x11 = None
    try:
        for f in os.listdir(busdir):
            if f.endswith("-unix-wayland-0"):
                wayland = f
            elif f.endswith("-unix-0"):
                x11 = f
    except Exception as e:
        print("list bus dir failed:", e); return None
    target = wayland or x11
    if not target:
        return None
    with open(os.path.join(busdir, target)) as fh:
        for line in fh:
            if line.startswith("IBUS_ADDRESS="):
                return line.strip().split("=", 1)[1]
    return None

def main():
    addr = get_ibus_address()
    print("IBUS_ADDRESS =", addr)
    if not addr:
        print("NO ADDRESS"); sys.exit(1)
    conn = dbus.connection.Connection(addr)
    bus = dbus.Interface(conn.get_object("org.freedesktop.IBus",
                                         "/org/freedesktop/IBus"),
                          "org.freedesktop.IBus")
    # --- read-only: ListEngines ---
    try:
        engs = bus.ListEngines()
        print("ListEngines count =", len(engs))
        if engs:
            e = engs[0]
            print("engine type:", type(e))
            # e is a Struct; its first (and usually only) element is the av
            print("engine as list len:", len(e))
            for i, item in enumerate(e):
                print("  [%d] type=%s value=%r" % (i, type(item).__name__, item))
            # deeper: item[0] should be the av array
            inner = e[0]
            print("  inner type:", type(inner).__name__, "len:", len(inner))
            for j, fld in enumerate(inner):
                print("    field[%d] type=%s value=%r" % (j, type(fld).__name__, fld))
    except Exception as ex:
        print("ListEngines ERROR:", repr(ex))

if __name__ == "__main__":
    main()
