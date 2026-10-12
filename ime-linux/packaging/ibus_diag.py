#!/usr/bin/env python3
import os, sys
import gi
gi.require_version("IBus", "1.0")
from gi.repository import IBus, GLib

addr = None
busdir = os.path.expanduser("~/.config/ibus/bus")
for f in os.listdir(busdir):
    if f.endswith("-unix-wayland-0"):
        with open(os.path.join(busdir, f)) as fh:
            for line in fh:
                if line.startswith("IBUS_ADDRESS="):
                    addr = line.strip().split("=",1)[1]
print("ADDR:", addr)

# Does IBus.Bus accept an address kwarg?
import inspect
print("Bus.__init__ sig:", inspect.signature(IBus.Bus.__init__))

# Does new_from_dbus exist?
print("Component.new_from_dbus:", hasattr(IBus.Component, "new_from_dbus"))
print("Component.to_dbus:", hasattr(IBus.Component, "to_dbus"))

# Try constructing Bus with explicit address
try:
    bus = IBus.Bus(address=addr)
    print("Bus(address=...) is_connected:", bus.is_connected())
except Exception as ex:
    print("Bus(address=...) ERROR:", repr(ex))
    bus = IBus.Bus()
    print("fallback Bus is_connected:", bus.is_connected())

# Build a component and validate locally
component = IBus.Component(name="dada-component", description="Dada Input Method",
                           version="1.0", license="BSD-3", author="dada",
                           homepage="https://example.com", command_line="")
desc = IBus.EngineDesc(name="dada", longname="Dada Input Method", description="Dada Input Method",
                       language="zh-CN", license="", author="", icon="", layout="us", rank=99,
                       hotkeys="", symbol="", setup="", version="", textdomain="")
component.add_engine(desc)

if hasattr(IBus.Component, "new_from_dbus"):
    # Try to get canonical variant via C function if reachable
    pass

# Try register on the explicitly-addressed bus
try:
    bus.register_component(component)
    print("register_component: OK")
except Exception as ex:
    print("register_component ERROR:", repr(ex))

# Verify via gi bus list_engines
try:
    all_eng = bus.list_engines()
    print("gi list_engines total:", len(all_eng))
    found = [e for e in all_eng if e.get_name() == "dada"]
    print("gi dada found:", len(found))
except Exception as ex:
    print("list_engines ERROR:", repr(ex))
