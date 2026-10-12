#!/usr/bin/env python3
import os, sys, glob
import gi
gi.require_version("IBus", "1.0")
from gi.repository import IBus, GLib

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
    return None

def main():
    addr = get_ibus_address()
    print("IBUS_ADDRESS =", addr)
    os.environ["IBUS_ADDRESS"] = addr  # force gi.IBus to use the private daemon

    component = IBus.Component(name="dada-component",
                               description="Dada Input Method",
                               version="1.0",
                               license="BSD-3",
                               author="dada",
                               homepage="https://example.com",
                               command_line="")
    desc = IBus.EngineDesc(name="dada",
                           longname="Dada Input Method",
                           description="Dada Input Method",
                           language="zh-CN",
                           license="", author="", icon="",
                           layout="us", rank=99,
                           hotkeys="", symbol="", setup="", version="", textdomain="")
    component.add_engine(desc)

    bus = IBus.Bus()
    print("is_connected:", bus.is_connected())
    try:
        bus.register_component(component)
        print("register_component: OK")
    except Exception as ex:
        print("register_component ERROR:", repr(ex))
        return

    try:
        engs = bus.get_engines_by_names(["dada"])
        print("get_engines_by_names(['dada']) -> count:", len(engs) if engs else 0)
        for e in (engs or []):
            print("   engine name:", e.get_name(), "| longname:", e.get_longname())
    except Exception as ex:
        print("get_engines_by_names ERROR:", repr(ex))

if __name__ == "__main__":
    main()
