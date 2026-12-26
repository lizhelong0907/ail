#!/usr/bin/env python3
"""Minimal RESP2 (Redis) server for tests: PING, ECHO, SET, GET, INCR, LPUSH/LRANGE, ERR, QUIT."""
import socket, sys

port = int(sys.argv[1])
cert = sys.argv[2] if len(sys.argv) > 2 else None
key = sys.argv[3] if len(sys.argv) > 3 else None
store = {}
counters = {}
lists = {}

def read_line(f):
    line = b""
    while not line.endswith(b"\r\n"):
        ch = f.read(1)
        if not ch: return None
        line += ch
    return line[:-2]

def read_reply(f):
    line = read_line(f)
    if line is None: return None
    t, rest = chr(line[0]), line[1:]
    if t == "*":
        return [read_reply(f) for _ in range(int(rest))]
    if t == "$":
        n = int(rest)
        if n < 0: return None
        data = f.read(n)
        f.read(2)
        return data
    return rest

s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", port)); s.listen(8)
print("ready", flush=True)
while True:
    c, _ = s.accept()
    if cert:
        import ssl
        try:
            ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            ctx.load_cert_chain(cert, key)
            c = ctx.wrap_socket(c, server_side=True)
        except Exception:
            try: c.close()
            except Exception: pass
            continue
    f = c.makefile("rb")
    while True:
        msg = read_reply(f)
        if msg is None: break
        cmd = msg[0].decode().upper()
        out = b""
        if cmd == "PING":
            out = b"+PONG\r\n"
        elif cmd == "ECHO":
            a = msg[1]
            out = b"$%d\r\n%s\r\n" % (len(a), a)
        elif cmd == "SET":
            store[msg[1]] = msg[2]
            out = b"+OK\r\n"
        elif cmd == "GET":
            v = store.get(msg[1])
            out = b"$-1\r\n" if v is None else (b"$%d\r\n%s\r\n" % (len(v), v))
        elif cmd == "INCR":
            n = counters.get(msg[1], 0) + 1
            counters[msg[1]] = n
            out = b":%d\r\n" % n
        elif cmd == "LPUSH":
            lists.setdefault(msg[1], []).insert(0, msg[2])
            out = b":%d\r\n" % len(lists[msg[1]])
        elif cmd == "LRANGE":
            k, a, b = msg[1], int(msg[2]), int(msg[3])
            xs = lists.get(k, [])
            if b < 0: b = len(xs) - 1
            xs = xs[a:b+1]
            out = b"*%d\r\n" % len(xs) + b"".join(b"$%d\r\n%s\r\n" % (len(x), x) for x in xs)
        elif cmd == "BIN":
            # server pushes a bulk value with embedded CRLF bytes
            out = b"$4\r\na\r\nb\r\n"
        elif cmd == "FAIL":
            out = b"-ERR custom failure\r\n"
        elif cmd == "QUIT":
            out = b"+OK\r\n"
            c.sendall(out); break
        else:
            out = b"-ERR unknown command\r\n"
        c.sendall(out)
    f.close(); c.close()
