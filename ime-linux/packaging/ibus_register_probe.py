#!/usr/bin/env python3
import os, sys, time
import dbus

ED_SIG = "sa{sv}ssssssssussssssss"
COMP_SIG = "sa{sv}sssssssav"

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

def daemon_alive(conn):
    try:
        conn.call_blocking("org.freedesktop.IBus", "/org/freedesktop/IBus",
                           "org.freedesktop.IBus", "Ping", "", (), timeout=2)
        return True
    except Exception:
        return False

def main():
    addr = get_ibus_address()
    print("IBUS_ADDRESS =", addr)
    conn = dbus.connection.Connection(addr)

    engine_desc = dbus.Struct((
        "IBusEngineDesc",
        dbus.Dictionary({}, signature="sv"),
        "dada",                       # name
        "Dada Input Method",          # longname
        "Dada Input Method",          # description
        "zh-CN",                      # language
        "",                           # license
        "",                           # author
        "",                           # icon
        "us",                         # layout
        dbus.UInt32(99),              # rank
        "", "", "", "", "", "", "", "",  # 8 trailing strings
    ), signature=ED_SIG)

    engines = dbus.Array([engine_desc], signature="v")

    component = dbus.Struct((
        "IBusComponent",
        dbus.Dictionary({}, signature="sv"),
        "dada-component",
        "Dada Input Method",
        "1.0",
        "BSD-3",
        "dada",
        "https://example.com",
        "",
        engines,
    ), signature=COMP_SIG)

    bus = dbus.Interface(conn.get_object("org.freedesktop.IBus",
                                         "/org/freedesktop/IBus"),
                         "org.freedesktop.IBus")
    print("daemon alive pre:", daemon_alive(conn))
    try:
        bus.RegisterComponent(component)
        print("RegisterComponent: OK (no exception)")
    except Exception as ex:
        print("RegisterComponent ERROR:", repr(ex))
        print("daemon alive post:", daemon_alive(conn))
        sys.exit(1)

    print("daemon alive post:", daemon_alive(conn))
    try:
        res = bus.GetEnginesByNames(["dada"])
        print("GetEnginesByNames(['dada']):", res)
    except Exception as ex:
        print("GetEnginesByNames ERROR:", repr(ex))

if __name__ == "__main__":
    main()
