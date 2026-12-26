#!/usr/bin/env python3
"""Minimal SMTP server for tests: plain / STARTTLS / implicit TLS; AUTH PLAIN; writes DATA payloads."""
import socket, ssl, sys, base64

port = int(sys.argv[1]); outfile = sys.argv[2]
mode = sys.argv[3] if len(sys.argv) > 3 else "plain"   # plain | starttls | tls
cert = sys.argv[4] if len(sys.argv) > 4 else None
key = sys.argv[5] if len(sys.argv) > 5 else None

s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", port)); s.listen(8)
print("ready", flush=True)

def mkctx():
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(cert, key)
    return ctx

while True:
    c, _ = s.accept()
    try:
        tls_on = False
        if mode == "tls":
            c = mkctx().wrap_socket(c, server_side=True)
            tls_on = True
        f = c.makefile("rb")
        def send(text):
            c.sendall((text + "\r\n").encode())
        send("220 fake ESMTP AIL")
        while True:
            line = f.readline()
            if not line: break
            t = line.rstrip(b"\r\n").decode("utf-8", "replace")
            u = t.upper()
            if u.startswith("EHLO") or u.startswith("HELO"):
                send("250-fake.test greets you")
                send("250-SIZE 1000000")
                if mode == "starttls" and not tls_on:
                    send("250-STARTTLS")
                send("250 AUTH PLAIN")
            elif u == "STARTTLS":
                send("220 go ahead")
                f.close()
                c = mkctx().wrap_socket(c, server_side=True)
                f = c.makefile("rb")
                tls_on = True
            elif u.startswith("AUTH PLAIN"):
                parts = t.split()
                ok = False
                if len(parts) >= 3:
                    try:
                        dec = base64.b64decode(parts[2])
                        ok = dec.startswith(b"\x00") and dec.count(b"\x00") >= 2
                    except Exception:
                        ok = False
                send("235 2.7.0 authentication successful" if ok else "535 5.7.8 authentication failed")
            elif u.startswith("MAIL FROM:"):
                send("250 2.1.0 ok")
            elif u.startswith("RCPT TO:"):
                send("250 2.1.5 ok")
            elif u == "DATA":
                send("354 end with <CRLF>.<CRLF>")
                data = b""
                while True:
                    dl = f.readline()
                    if not dl: break
                    if dl in (b".\r\n", b".\n"): break
                    data += dl
                with open(outfile, "ab") as out:
                    out.write(b"=== tls=%d ===\n" % (1 if tls_on else 0))
                    out.write(data)
                send("250 2.0.0 queued")
            elif u == "QUIT":
                send("221 bye")
                break
            else:
                send("500 unknown")
        try: f.close()
        except Exception: pass
        try: c.close()
        except Exception: pass
    except Exception as e:
        print("smtp fake error:", e, file=sys.stderr)
