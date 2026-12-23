#!/usr/bin/env python3
"""An SFTP server that attacks its client; the folder asked for picks how.

/names      names that lead out of the folder
/links      links that lead out of the folder
/windows    names and links that lead out of it on Windows, or are something else there
/suid       a program with the set-user-ID bit
/toolong    more data than was asked for
/short      less data than was asked for
/empty      answers without data, for ever
/count      a listing that says it has four thousand million entries
/length     a packet that says it is 4 GiB long
/garbage    random bytes in place of a listing
/cut        half a packet, then the end
/nested     a folder that holds itself
"""
import os
import random
import struct
import sys

i, o = sys.stdin.buffer, sys.stdout.buffer
DATA = b'written by the server\n'
DIR, FILE, LINK = 0o40755, 0o100644, 0o120777
LINKS = {b'inside': b'good.txt', b'absolute': b'/tmp/escaped-link', b'up': b'../../escaped-link', b'round': b'x/../../escaped-link', b'empty': b'', b'zero': b'a\0b'}

W_NAMES = [b'..\\escaped-back', b'x\\..\\..\\escaped-twice', b'\\escaped-root', b'C:\\escaped-drive', b'C:escaped-here', b'good.txt:stream', b'con', b'NUL.txt', b'GOOD.TXT',
           b'good.txt.', b'good.txt ', b'a<b>|c?*"']
W_LINKS = {b'w-up': b'..\\..\\escaped-link', b'w-drive': b'C:\\escaped-link', b'w-root': b'\\escaped-link', b'w-share': b'\\\\127.0.0.1\\c$', b'w-pipe': b'\\\\.\\pipe\\x'}


def text(b):
    return struct.pack('>I', len(b)) + b


def attrs(mode):
    return struct.pack('>IQI', 1 | 4, len(DATA), mode)


def send(kind, body):
    o.write(struct.pack('>IB', len(body) + 1, kind) + body)
    o.flush()


def raw(b):
    o.write(b)
    o.flush()


def status(r, code):
    send(101, r + struct.pack('>I', code) + text(b'') + text(b''))


def names(r, entries, count=None):
    send(104, r + struct.pack('>I', len(entries) if count is None else count)
         + b''.join(text(n) + text(n) + attrs(m) for n, m in entries))


def listing(r, path):
    good = (b'good.txt', FILE)
    if path == b'/names':
        names(r, [good] + [(n, FILE) for n in (b'../escaped-relative', b'/tmp/escaped-absolute', b'..', b'.', b'', b'a/b', b'a\0b')]
              + [(b'../escaped-folder', DIR), (b'/tmp/escaped-folder', DIR)])
    elif path == b'/links':
        names(r, [good] + [(n, LINK) for n in LINKS])
    elif path == b'/windows':
        names(r, [good] + [(n, FILE) for n in W_NAMES] + [(b'..\\escaped-folder', DIR)] + [(n, LINK) for n in W_LINKS])
    elif path == b'/suid':
        names(r, [good, (b'program', 0o106755)])
    elif path == b'/count':
        names(r, [good], 0xffffffff)
    elif path == b'/length':
        raw(struct.pack('>IB', 0xffffffff, 104) + r)
    elif path == b'/garbage':
        raw(random.Random(1).randbytes(4096))
    elif path == b'/cut':
        raw(struct.pack('>IB', 500, 104) + r + b'\0\0')
        sys.exit()
    elif path.startswith(b'/nested'):
        names(r, [(b'x' * 200, DIR)])
    else:
        names(r, [good])


handles, listed = {}, set()
while len(head := i.read(4)) == 4:
    p = i.read(struct.unpack('>I', head)[0])
    kind, r, b = p[0], p[1:5], p[5:]
    if kind == 1:
        send(2, struct.pack('>I', 3))
        continue
    n = struct.unpack('>I', b[:4])[0] if len(b) >= 4 else 0
    s, rest = b[4:4 + n], b[4 + n:]
    if kind == 16:
        names(r, [(s if s.startswith(b'/') else b'/', DIR)])
    elif kind == 19:
        names(r, [((LINKS | W_LINKS).get(os.path.basename(s), b'good.txt'), LINK)])
    elif kind in (7, 17):
        send(105, r + attrs(FILE if os.path.basename(s) in (b'good.txt', b'program', *W_NAMES) else DIR))
    elif kind == 8:
        send(105, r + attrs(FILE))
    elif kind in (3, 11):
        h = b'h%d' % len(handles)
        handles[h] = s
        send(102, r + text(h))
    elif kind == 12:
        if s in listed:
            status(r, 1)
        else:
            listed.add(s)
            # So that the check knows that the attack took place.
            with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'asked'), 'ab') as f:
                f.write(handles[s][:100] + b'\n')
            listing(r, handles[s])
    elif kind == 5:
        at, size = struct.unpack('>QI', rest[:12])
        part = DATA[at:at + size]
        if part and handles[s].startswith(b'/toolong'):
            part = b'z' * (8 << 20)
        if handles[s].startswith(b'/short'):
            part = part[:5]
        if handles[s].startswith(b'/empty'):
            send(103, r + text(b''))
            continue
        send(103, r + text(part)) if part else status(r, 1)
    elif kind == 4:
        status(r, 0)
    else:
        status(r, 8)
