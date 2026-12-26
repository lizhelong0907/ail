#!/usr/bin/env python3
"""Minimal POP3 server for tests: plain / STARTTLS / implicit TLS; 3 fixed messages; user alice / pw."""
import socket, ssl, sys

port = int(sys.argv[1])
mode = sys.argv[2] if len(sys.argv) > 2 else "plain"   # plain | starttls | tls
cert = sys.argv[3] if len(sys.argv) > 3 else None
key = sys.argv[4] if len(sys.argv) > 4 else None

MSGS = [
    b"From: a@x.test\r\nSubject: One\r\n\r\nhello one\r\n.dot line\r\nbye\r\n",
    b"From: b@x.test\r\nSubject: Two\r\n\r\nsecond body\r\n",
    b"From: c@x.test\r\nSubject: Three\r\n\r\nthird\r\n",
]

def mkctx():
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(cert, key)
    return ctx

s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", port)); s.listen(8)
print("ready", flush=True)

while True:
    c, _ = s.accept()
    try:
        tls_on = False
        if mode == "tls":
            c = mkctx().wrap_socket(c, server_side=True); tls_on = True
        f = c.makefile("rb")
        def send(t): c.sendall((t + "\r\n").encode())
        send("+OK fake POP3 ready")
        authed = False
        deleted = set()
        user = None
        while True:
            line = f.readline()
            if not line: break
            t = line.rstrip(b"\r\n").decode("utf-8", "replace")
            parts = t.split()
            cmd = parts[0].upper() if parts else ""
            if cmd == "STLS" and mode == "starttls" and not tls_on:
                send("+OK begin TLS negotiation")
                f.close()
                c = mkctx().wrap_socket(c, server_side=True)
                f = c.makefile("rb"); tls_on = True
            elif cmd == "QUIT":
                send("+OK bye"); break
            elif cmd == "USER":
                user = parts[1] if len(parts) > 1 else ""
                send("+OK")
            elif cmd == "PASS":
                if user == "alice" and len(parts) > 1 and parts[1] == "pw":
                    authed = True; send("+OK logged in")
                else:
                    send("-ERR authentication failed")
            elif not authed:
                send("-ERR not authenticated")
            elif cmd == "STAT":
                live = [m for i, m in enumerate(MSGS, 1) if i not in deleted]
                send("+OK %d %d" % (len(live), sum(len(m) for m in live)))
            elif cmd == "LIST":
                if len(parts) > 1:
                    i = int(parts[1])
                    send("+OK %d %d" % (i, len(MSGS[i - 1])))
                else:
                    live = [(i, len(m)) for i, m in enumerate(MSGS, 1) if i not in deleted]
                    send("+OK %d messages" % len(live))
                    for i, n in live:
                        send("%d %d" % (i, n))
                    send(".")
            elif cmd == "UIDL":
                live = [i for i in range(1, len(MSGS) + 1) if i not in deleted]
                send("+OK")
                for i in live:
                    send("%d uidl-%d" % (i, i))
                send(".")
            elif cmd in ("RETR", "TOP"):
                i = int(parts[1]); msg = MSGS[i - 1]
                if cmd == "TOP":
                    k = int(parts[2]) if len(parts) > 2 else 0
                    head, _, body = msg.partition(b"\r\n\r\n")
                    bodylines = body.split(b"\r\n")[:k]
                    out = head + b"\r\n\r\n" + b"\r\n".join(bodylines) + (b"\r\n" if bodylines else b"")
                    send("+OK top"); 
                    for ln in out.split(b"\r\n")[:-1]:
                        send(("." + ln.decode("utf-8", "replace")) if ln.startswith(b".") else ln.decode("utf-8", "replace"))
                    send(".")
                else:
                    send("+OK %d octets" % len(msg))
                    data = msg if msg.endswith(b"\r\n") else msg + b"\r\n"
                    for ln in data.split(b"\r\n")[:-1]:
                        s2 = ln.decode("utf-8", "replace")
                        send(("." + s2) if s2.startswith(".") else s2)
                    send(".")
            elif cmd == "DELE":
                i = int(parts[1]); deleted.add(i); send("+OK deleted")
            elif cmd == "RSET":
                deleted.clear(); send("+OK reset")
            elif cmd == "NOOP":
                send("+OK")
            else:
                send("-ERR unknown command")
        try: f.close()
        except Exception: pass
        try: c.close()
        except Exception: pass
    except Exception as e:
        print("pop3 fake error:", e, file=sys.stderr)
