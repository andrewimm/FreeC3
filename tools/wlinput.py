#!/usr/bin/env python3
"""Inject keyboard/mouse input into a wlroots compositor (e.g. headless sway).

Speaks the Wayland wire protocol directly (virtual-keyboard-unstable-v1 and
wlr-virtual-pointer-unstable-v1), so it needs nothing beyond the stdlib.

Usage: WAYLAND_DISPLAY=wayland-N wlinput.py ACTION...
  key:NAME            tap a key (w, enter, space, esc, grave, left, ...)
  hold:NAME:MS        hold a key for MS milliseconds
  type:TEXT           tap each character of TEXT (a-z, 0-9, space, - . / , ; ' =)
  move:X,Y            move the pointer (output pixels)
  click:X,Y[:right]   move and click (left by default)
  sleep:MS            wait
"""
import array, os, socket, struct, sys, time

KEYS = {'esc': 1, 'enter': 28, 'space': 57, 'grave': 41, 'tab': 15, 'backspace': 14,
        'up': 103, 'left': 105, 'right': 106, 'down': 108}
KEYS.update({c: 2 + i for i, c in enumerate('1234567890')})
KEYS.update({c: 16 + i for i, c in enumerate('qwertyuiop')})
KEYS.update({c: 30 + i for i, c in enumerate('asdfghjkl')})
KEYS.update({c: 44 + i for i, c in enumerate('zxcvbnm')})
KEYS[' '] = 57
KEYS.update({'-': 12, '=': 13, ';': 39, "'": 40, ',': 51, '.': 52, '/': 53})
BTN = {'left': 0x110, 'right': 0x111}
KEYMAP = b'''xkb_keymap {
  xkb_keycodes { include "evdev+aliases(qwerty)" };
  xkb_types { include "complete" };
  xkb_compat { include "complete" };
  xkb_symbols { include "pc+us+inet(evdev)" };
};\0'''


class Conn:
    def __init__(self):
        path = os.path.join(os.environ['XDG_RUNTIME_DIR'], os.environ['WAYLAND_DISPLAY'])
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(path)
        self.next_id = 2
        self.buf = b''
        self.globals = {}
        self.registry = self.new_id()
        self.send(1, 1, struct.pack('<I', self.registry))  # wl_display.get_registry
        self.roundtrip()

    def new_id(self):
        self.next_id += 1
        return self.next_id - 1

    def send(self, obj, opcode, payload=b'', fds=()):
        msg = struct.pack('<IHH', obj, opcode, 8 + len(payload)) + payload
        anc = [(socket.SOL_SOCKET, socket.SCM_RIGHTS, array.array('i', fds))] if fds else []
        self.sock.sendmsg([msg], anc)

    def roundtrip(self):
        cb = self.new_id()
        self.send(1, 0, struct.pack('<I', cb))  # wl_display.sync
        while True:
            while len(self.buf) < 8:
                self.buf += self.sock.recv(65536)
            obj, opcode, size = struct.unpack_from('<IHH', self.buf)
            while len(self.buf) < size:
                self.buf += self.sock.recv(65536)
            body, self.buf = self.buf[8:size], self.buf[size:]
            if obj == 1 and opcode == 0:  # wl_display.error
                oid, code, slen = struct.unpack_from('<III', body)
                sys.exit('wayland error on object %d code %d: %s' % (oid, code, body[12:12 + slen - 1].decode()))
            if obj == self.registry and opcode == 0:  # wl_registry.global
                name, slen = struct.unpack_from('<II', body)
                iface = body[8:8 + slen - 1].decode()
                version = struct.unpack_from('<I', body, 8 + (slen + 3) // 4 * 4)[0]
                self.globals[iface] = (name, version)
            if obj == cb:
                return

    def bind(self, iface, max_version):
        if iface not in self.globals:
            sys.exit('compositor does not support ' + iface)
        name, version = self.globals[iface]
        oid = self.new_id()
        s = iface.encode() + b'\0'
        s += b'\0' * (-len(s) % 4)
        self.send(self.registry, 0, struct.pack('<II', name, len(iface) + 1) + s
                  + struct.pack('<II', min(version, max_version), oid))
        return oid


def now():
    return int(time.monotonic() * 1000) & 0xffffffff


def main():
    c = Conn()
    seat = c.bind('wl_seat', 5)
    kbd_mgr = c.bind('zwp_virtual_keyboard_manager_v1', 1)
    ptr_mgr = c.bind('zwlr_virtual_pointer_manager_v1', 1)
    kbd = c.new_id()
    c.send(kbd_mgr, 0, struct.pack('<II', seat, kbd))
    fd = os.memfd_create('keymap')
    os.write(fd, KEYMAP)
    c.send(kbd, 0, struct.pack('<II', 1, len(KEYMAP)), fds=[fd])
    ptr = c.new_id()
    c.send(ptr_mgr, 0, struct.pack('<II', seat, ptr))
    c.roundtrip()
    time.sleep(0.4)  # let clients pick up the new seat capabilities

    width, height = (int(v) for v in os.environ.get('WLINPUT_SIZE', '1280x720').split('x'))

    def key(name, hold_ms=40):
        code = KEYS[name]
        c.send(kbd, 1, struct.pack('<III', now(), code, 1))
        c.roundtrip()
        time.sleep(hold_ms / 1000)
        c.send(kbd, 1, struct.pack('<III', now(), code, 0))
        c.roundtrip()
        time.sleep(0.04)

    def move(x, y):
        c.send(ptr, 1, struct.pack('<IIIII', now(), x, y, width, height))
        c.send(ptr, 4)
        c.roundtrip()
        time.sleep(0.1)

    def button(name):
        for state in (1, 0):
            c.send(ptr, 2, struct.pack('<III', now(), BTN[name], state))
            c.send(ptr, 4)
            c.roundtrip()
            time.sleep(0.05)

    for action in sys.argv[1:]:
        kind, _, arg = action.partition(':')
        if kind == 'key':
            key(arg)
        elif kind == 'hold':
            name, ms = arg.split(':')
            key(name, int(ms))
        elif kind == 'type':
            for ch in arg:
                key(ch)
        elif kind == 'move':
            move(*(int(v) for v in arg.split(',')))
        elif kind == 'click':
            pos, _, btn = arg.partition(':')
            move(*(int(v) for v in pos.split(',')))
            button(btn or 'left')
        elif kind == 'sleep':
            time.sleep(int(arg) / 1000)
        else:
            sys.exit('unknown action: ' + action)
    c.roundtrip()
    time.sleep(0.1)


if __name__ == '__main__':
    main()
