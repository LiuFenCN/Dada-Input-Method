#!/usr/bin/env python3
import os, sys
import gi
gi.require_version("IBus", "1.0")
from gi.repository import IBus, GLib

def main():
    # 1) Build component + engine desc the official way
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
                           license="",
                           author="",
                           icon="",
                           layout="us",
                           rank=99,
                           hotkeys="", symbol="", setup="", version="", textdomain="")
    component.add_engine(desc)

    # 2) Dump canonical GVariant for Rust mirroring
    try:
        v = component.to_dbus()
        print("CANONICAL VARIANT TYPE:", v.get_type_string())
        print("CANONICAL VARIANT:\n", v.print_(True))
    except Exception as ex:
        print("to_dbus failed:", repr(ex))

    # 3) Register via official IBus client (connects to private daemon)
    bus = IBus.Bus()
    try:
        addr = bus.get_address()
        print("BUS ADDRESS:", addr)
    except Exception as ex:
        print("get_address:", repr(ex))
    try:
        bus.register_component(component)
        print("register_component: OK")
    except Exception as ex:
        print("register_component ERROR:", repr(ex))
        return

    # 4) Verify our engine is registered
    try:
        engs = bus.get_engines_by_names(["dada"])
        print("get_engines_by_names(['dada']) -> count:", len(engs) if engs else 0)
        if engs:
            for e in engs:
                print("   registered engine name:", e.get_name())
    except Exception as ex:
        print("get_engines_by_names ERROR:", repr(ex))

if __name__ == "__main__":
    main()
