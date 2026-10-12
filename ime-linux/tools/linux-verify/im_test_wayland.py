#!/usr/bin/env python3
import os
import gi
gi.require_version('Gtk', '3.0')
from gi.repository import Gtk, GLib, Gdk

LOG = open('/tmp/im_out.txt', 'a', buffering=1)


def log(*a):
    LOG.write(' '.join(str(x) for x in a) + '\n')
    LOG.flush()


class Win(Gtk.Window):
    def __init__(self):
        super().__init__(title='IMTEST-WIN')
        self.set_default_size(420, 80)
        self.entry = Gtk.Entry()
        self.entry.set_placeholder_text('focus here')
        self.add(self.entry)
        self.entry.connect('changed', self.on_changed)
        self.entry.connect('preedit-changed', self.on_preedit)
        self.connect('key-press-event', self.on_key)
        self.connect('destroy', Gtk.main_quit)
        self.show_all()
        self.entry.grab_focus()
        GLib.timeout_add(2000, self.tick)

    def tick(self):
        d = Gdk.Display.get_default()
        log('STATE active=%s toplevel=%s display=%s im=%s'
            % (self.is_active(), self.has_toplevel_focus(), type(d).__name__,
               self.entry.get_property('im-module')))
        return True

    def on_key(self, w, ev):
        log('KEY:', ev.type, Gdk.keyval_name(ev.keyval),
            'hw=%s' % ev.hardware_keycode, 'mask=%s' % ev.state)
        return False

    def on_changed(self, e, *_a):
        log('CHANGED:', repr(e.get_text()))

    def on_preedit(self, e, pre, *_a):
        log('PREEDIT:', repr(pre))


log('=== START pid=%d ===' % os.getpid())
Win()
GLib.timeout_add_seconds(45, Gtk.main_quit)
Gtk.main()
log('=== EXIT ===')
