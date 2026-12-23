#!/usr/bin/env python3
"""A bad network on this computer: a TCP relay in front of an SSH server.

It needs no root and changes nothing in the system: the client connects to the
relay's port. What goes wrong is written down before, by the bytes that have
passed or by the time, so that a test meets the same network each time.

  bad-network.py --listen 2301 --to 127.0.0.1:2300 --control 2302 \\
      --delay 150 --up 1M --down 1M --events 'stall:5@2M reset@8M'

  --delay   milliseconds, each way
  --up, --down   bytes per second, for all connections together
  --window  bytes that one connection can have on their way, like TCP's window
  --events  what happens, once each: <what>@<bytes, both ways together> or <what>@<seconds>s
              reset       all connections end with an error
              silent      nothing comes through the present connections any more, and nobody is told
              stall:5     nothing moves for 5 seconds, then all goes on
              refuse:5    like reset, and new connections are refused for 5 seconds
            <what>@every:8M happens again and again, each time after between half and one and a half
            times as much; the numbers come from --seed.

The control port takes one command per connection, as a line, and answers with a line:
  stats            up=… down=… connections=… resets=…
  reset | silent | stall 5 | refuse 5
  reset last       only the newest connection ends
  dead             like silent, for new connections too, until `alive`
  alive            the end of `dead`
  link 150 1M 1M   other delay, up and down (0: no limit)
  events <events>  other events, counted from now
  clear            the numbers of `stats` start again
  wait up 5000     answers when that many bytes have gone up (down: down)
"""

import argparse
import asyncio
import random
import signal
import socket
import struct
import sys


def size(text):
    units = {"K": 1 << 10, "M": 1 << 20, "G": 1 << 30}
    return int(float(text[:-1]) * units[text[-1]]) if text[-1:] in units else int(text)


class Event:
    def __init__(self, text, dice):
        what, when = text.split("@")
        self.what, _, seconds = what.partition(":")
        self.seconds = float(seconds or 0)
        self.dice = dice
        self.every = None
        if self.what not in ("reset", "silent", "stall", "refuse"):
            raise ValueError(f"unknown event: {text}")
        if when.startswith("every:"):
            self.every = size(when[6:])
            self.at = self.next()
        elif when.endswith("s"):
            self.at, self.time = None, float(when[:-1])
        else:
            self.at = size(when)

    def next(self):
        return self.dice.randrange(self.every // 2, self.every * 3 // 2)


class Connection:
    def __init__(self, number, near, far):
        self.number = number
        self.sockets = (near, far)
        self.tasks = []
        self.silent = False


class Network:
    def __init__(self, args):
        self.to = args.to.rsplit(":", 1)
        self.dice = random.Random(args.seed)
        self.window = args.window
        self.connections = set()
        self.open = asyncio.Event()  # not during a stall
        self.open.set()
        self.dead = False
        self.refused_until = 0.0
        self.timers = []
        self.waiting = []
        self.link(args.delay, args.up, args.down)
        self.clear()
        self.plan(args.events)

    def link(self, delay, up, down):
        self.delay = delay / 1000
        self.rate = {"up": up, "down": down}
        self.free_at = {"up": 0.0, "down": 0.0}

    def clear(self):
        self.passed = {"up": 0, "down": 0}
        self.count = self.resets = 0

    def plan(self, text):
        for t in self.timers:
            t.cancel()
        self.timers = []
        self.total = 0
        self.events = []
        for e in (Event(t, self.dice) for t in text.split()):
            if e.at is None:
                self.timers.append(asyncio.get_running_loop().call_later(e.time, self.do, e.what, e.seconds))
            else:
                self.events.append(e)

    def left(self):
        """Bytes until the next event."""
        return min((e.at - self.total for e in self.events), default=1 << 30)

    def passes(self, way, n):
        self.passed[way] += n
        self.total += n
        for w in [w for w in self.waiting if self.passed[w[0]] >= w[1]]:
            self.waiting.remove(w)
            w[2].set_result(None)
        for e in [e for e in self.events if e.at <= self.total]:
            if e.every:
                e.at = self.total + e.next()
            else:
                self.events.remove(e)
            self.do(e.what, e.seconds)

    def do(self, what, seconds=0.0):
        loop = asyncio.get_running_loop()
        if what in ("reset", "refuse"):
            self.resets += 1
            for c in list(self.connections):
                self.end(c, True)
            if what == "refuse":
                self.refused_until = loop.time() + seconds
        elif what == "silent":
            self.resets += 1
            for c in self.connections:
                c.silent = True
        elif what == "stall":
            self.open.clear()
            self.timers.append(loop.call_later(seconds, self.open.set))

    def end(self, c, hard=False):
        if c not in self.connections:
            return
        self.connections.remove(c)
        me = asyncio.current_task()
        for t in c.tasks:
            if t is not me:
                t.cancel()
        # The sockets close after the tasks have let go of them.
        asyncio.get_running_loop().call_soon(self.close, c, hard)

    @staticmethod
    def close(c, hard):
        for s in c.sockets:
            if hard:
                s.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
            s.close()

    async def accept(self, server):
        loop = asyncio.get_running_loop()
        while True:
            near, _ = await loop.sock_accept(server)
            if loop.time() < self.refused_until:
                near.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack("ii", 1, 0))
                near.close()
                continue
            loop.create_task(self.serve(near))

    async def serve(self, near):
        loop = asyncio.get_running_loop()
        near.setblocking(False)
        far = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        far.setblocking(False)
        try:
            await loop.sock_connect(far, (self.to[0], int(self.to[1])))
        except OSError:
            near.close()
            far.close()
            return
        for s in (near, far):
            s.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        self.count += 1
        c = Connection(self.count, near, far)
        self.connections.add(c)
        c.tasks = [loop.create_task(self.one_way(c, near, far, "up")), loop.create_task(self.one_way(c, far, near, "down"))]

    async def one_way(self, c, source, sink, way):
        """The reader decides when a block arrives, a second task brings it."""
        loop = asyncio.get_running_loop()
        queue = asyncio.Queue()
        room = asyncio.Condition()
        flying = 0

        async def deliver():
            nonlocal flying
            while True:
                at, data = await queue.get()
                if at > loop.time():
                    await asyncio.sleep(at - loop.time())
                await self.passage(c)
                if data is None:
                    sink.shutdown(socket.SHUT_WR)
                    return
                await loop.sock_sendall(sink, data)
                async with room:
                    flying -= len(data)
                    room.notify()

        sender = loop.create_task(deliver())
        c.tasks.append(sender)
        try:
            while True:
                rate = self.rate[way]
                most = min(65536, max(1024, rate // 50)) if rate else 65536
                data = await loop.sock_recv(source, max(1, min(most, self.left())))
                await self.passage(c)
                if not data:
                    queue.put_nowait((loop.time() + self.delay, None))
                    await sender
                    return
                self.passes(way, len(data))
                if c not in self.connections:
                    return
                now = loop.time()
                if rate:
                    # The link is one for all connections: they wait for their turn.
                    self.free_at[way] = max(now, self.free_at[way]) + len(data) / rate
                    now = self.free_at[way]
                flying += len(data)
                queue.put_nowait((now + self.delay, data))
                if now > loop.time():
                    await asyncio.sleep(now - loop.time())
                async with room:
                    await room.wait_for(lambda: flying < self.window)
        except (OSError, asyncio.CancelledError):
            sender.cancel()
            self.end(c)
        finally:
            # Both ways have ended.
            if all(t.done() or t is asyncio.current_task() or t is sender for t in c.tasks):
                self.end(c)

    async def passage(self, c):
        if c.silent or self.dead:
            c.silent = True
            await asyncio.Event().wait()
        await self.open.wait()

    async def command(self, reader, writer):
        word, *rest = (await reader.readline()).decode().split() or [""]
        answer = "ok"
        try:
            if word == "stats":
                answer = f"up={self.passed['up']} down={self.passed['down']} connections={self.count} resets={self.resets}"
            elif word == "reset" and rest == ["last"]:
                self.resets += 1
                self.end(max(self.connections, key=lambda c: c.number), True)
            elif word in ("reset", "silent"):
                self.do(word)
            elif word in ("stall", "refuse"):
                self.do(word, float(rest[0]))
            elif word == "dead":
                self.dead = True
                self.do("silent")
            elif word == "alive":
                self.dead = False
            elif word == "link":
                self.link(float(rest[0]), size(rest[1]), size(rest[2]))
            elif word == "events":
                self.plan(" ".join(rest))
            elif word == "clear":
                self.clear()
            elif word == "wait":
                w = (rest[0], size(rest[1]), asyncio.get_running_loop().create_future())
                if self.passed[w[0]] < w[1]:
                    self.waiting.append(w)
                    await w[2]
            else:
                answer = f"unknown command: {word}"
        except (IndexError, KeyError, ValueError) as e:
            answer = f"wrong command: {e!r}"
        writer.write((answer + "\n").encode())
        writer.close()


async def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--listen", type=int, required=True)
    p.add_argument("--to", required=True, metavar="ADDRESS:PORT")
    p.add_argument("--control", type=int)
    p.add_argument("--delay", type=float, default=0)
    p.add_argument("--up", type=size, default=0)
    p.add_argument("--down", type=size, default=0)
    p.add_argument("--window", type=size, default=4 << 20)
    p.add_argument("--events", default="")
    p.add_argument("--seed", type=int, default=1)
    args = p.parse_args()
    network = Network(args)
    server = socket.create_server(("127.0.0.1", args.listen), backlog=128)
    server.setblocking(False)
    # Small, so that the blocks wait at the relay where they are counted.
    server.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 256 << 10)
    accepting = asyncio.create_task(network.accept(server))
    if args.control:
        await asyncio.start_server(network.command, "127.0.0.1", args.control)
    over = asyncio.Event()
    for s in (signal.SIGTERM, signal.SIGINT):
        asyncio.get_running_loop().add_signal_handler(s, over.set)
    print("ready", flush=True)
    await asyncio.wait([accepting, asyncio.create_task(over.wait())], return_when=asyncio.FIRST_COMPLETED)
    up, down = network.passed["up"], network.passed["down"]
    print(f"{network.count} connections, {up} bytes up, {down} bytes down, {network.resets} cuts", file=sys.stderr)


asyncio.run(main())
