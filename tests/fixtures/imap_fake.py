#!/usr/bin/env python3
"""Minimal IMAP4rev1 server for tests: LOGIN, LIST, SELECT, FETCH (literal), SEARCH, STORE, APPEND, LOGOUT."""
import socket, ssl, sys, re

port = int(sys.argv[1])
mode = sys.argv[2] if len(sys.argv) > 2 else "plain"   # plain | starttls | tls
cert = sys.argv[3] if len(sys.argv) > 3 else None
key = sys.argv[4] if len(sys.argv) > 4 else None

MSGS = {
    101: [[b"\\Seen"], b"From: a@x.test\r\nSubject: One\r\n\r\nhello one\r\n"],
    102: [[], b"From: b@x.test\r\nSubject: Two\r\n\r\nsecond body\r\n"],
    103: [[b"\\Seen", b"\\Flagged"], b"From: c@x.test\r\nSubject: Three\r\n\r\nthird\r\n"],
}
MAILBOXES = ["INBOX", "Sent"]
SELECTED = None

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
        def send_raw(b): c.sendall(b)
        def send(t): send_raw((t + "\r\n").encode())
        def send_literal(prefix, data):
            send_raw((prefix + "{%d}\r\n" % len(data)).encode())
            send_raw(data)
            send_raw(b")\r\n")
        send("* OK [CAPABILITY IMAP4rev1] fake IMAP ready")
        authed = False
        uidvalidity = 42
        while True:
            line = f.readline()
            if not line: break
            t = line.rstrip(b"\r\n").decode("utf-8", "replace")
            parts = t.split(" ", 2)
            if len(parts) < 2:
                continue
            tag, cmd = parts[0], parts[1].upper()
            rest = parts[2] if len(parts) > 2 else ""
            if cmd == "CAPABILITY":
                send("* CAPABILITY IMAP4rev1 LOGIN")
                if not tls_on and mode == "starttls": send("* CAPABILITY IMAP4rev1 STARTTLS LOGIN")
                send(tag + " OK CAPABILITY completed")
            elif cmd == "STARTTLS" and mode == "starttls" and not tls_on:
                send(tag + " OK begin TLS")
                f.close()
                c = mkctx().wrap_socket(c, server_side=True)
                f = c.makefile("rb"); tls_on = True
            elif cmd == "LOGIN":
                m = re.match(r'"?([^" ]+)"?\s+"?([^"]+)"?$', rest)
                if m and m.group(1) == "alice" and m.group(2) == "pw":
                    authed = True; send(tag + " OK LOGIN completed")
                else:
                    send(tag + " NO LOGIN failed")
            elif cmd == "NOOP":
                send(tag + " OK NOOP completed")
            elif cmd == "LOGOUT":
                send("* BYE logging out")
                send(tag + " OK LOGOUT completed")
                break
            elif not authed:
                send(tag + " NO not authenticated")
            elif cmd == "LIST":
                for mb in MAILBOXES:
                    send('* LIST (\\HasNoChildren) "/" "%s"' % mb)
                send(tag + " OK LIST completed")
            elif cmd == "SELECT":
                m = re.match(r'"?([^" ]+)"?', rest)
                mb = m.group(1) if m else ""
                if mb in MAILBOXES:
                    SELECTED = mb
                    uids = sorted(MSGS.keys()) if mb == "INBOX" else []
                    send("* %d EXISTS" % len(uids))
                    send("* 0 RECENT")
                    send("* FLAGS (\\Seen \\Answered \\Flagged \\Deleted \\Draft)")
                    send("* OK [UIDVALIDITY %d] ok" % uidvalidity)
                    send("* OK [UIDNEXT %d] ok" % ((max(uids) + 1) if uids else 1))
                    send(tag + " OK [READ-WRITE] SELECT completed")
                else:
                    send(tag + " NO no such mailbox")
            elif cmd == "SEARCH":
                crit = rest.upper()
                uids = sorted(MSGS.keys()) if SELECTED == "INBOX" else []
                if "UNSEEN" in crit: uids = [u for u in uids if b"\\Seen" not in MSGS[u][0]]
                elif "SEEN" in crit: uids = [u for u in uids if b"\\Seen" in MSGS[u][0]]
                send("* SEARCH " + " ".join(str(u) for u in uids))
                send(tag + " OK SEARCH completed")
            elif cmd == "FETCH":
                m = re.match(r'(\S+)\s+\(?([^)]*)\)?', rest)
                rng, items = m.group(1), m.group(2).upper()
                uids = sorted(MSGS.keys()) if SELECTED == "INBOX" else []
                if ":" in rng:
                    a, b = rng.split(":", 1)
                    seqs = list(range(len(uids) + 1))
                    lo = 1 if a == "*" else int(a)
                    hi = len(uids) if b == "*" else int(b)
                    picked = [(i, uids[i - 1]) for i in range(lo, hi + 1) if 1 <= i <= len(uids)]
                elif rng == "*":
                    picked = [(len(uids), uids[-1])] if uids else []
                else:
                    i = int(rng); picked = [(i, uids[i - 1])] if 1 <= i <= len(uids) else []
                for seq, uid in picked:
                    flags, body = MSGS[uid]
                    fl = " ".join(x.decode() for x in flags)
                    if "BODY[]" in items or "RFC822" in items:
                        send_literal("* %d FETCH (UID %d FLAGS (%s) BODY[] " % (seq, uid, fl), body)
                    elif "BODY[HEADER" in items or "RFC822.HEADER" in items:
                        head = body.split(b"\r\n\r\n", 1)[0] + b"\r\n\r\n"
                        send_literal("* %d FETCH (UID %d BODY[HEADER] " % (seq, uid), head)
                    else:
                        send("* %d FETCH (UID %d FLAGS (%s))" % (seq, uid, fl))
                send(tag + " OK FETCH completed")
            elif cmd == "STORE":
                m = re.match(r'(\S+)\s+([+-]?FLAGS(?:\.SILENT)?)\s+\(([^)]*)\)', rest)
                if m:
                    rng, op, flags = m.group(1), m.group(2).upper(), m.group(3)
                    uids = sorted(MSGS.keys()) if SELECTED == "INBOX" else []
                    seq = int(rng) if rng != "*" else len(uids)
                    if 1 <= seq <= len(uids):
                        uid = uids[seq - 1]
                        newflags = [x.strip() for x in flags.split() if x.strip()]
                        if op.startswith("+FLAGS"):
                            for fl in newflags:
                                if fl.encode() not in MSGS[uid][0]: MSGS[uid][0].append(fl.encode())
                        elif op.startswith("-FLAGS"):
                            MSGS[uid][0] = [x for x in MSGS[uid][0] if x.decode().upper() != newflags[0].upper()] if newflags else MSGS[uid][0]
                        else:
                            MSGS[uid][0] = [x.encode() for x in newflags]
                        if ".SILENT" not in op:
                            send("* %d FETCH (FLAGS (%s))" % (seq, " ".join(x.decode() for x in MSGS[uid][0])))
                send(tag + " OK STORE completed")
            elif cmd == "APPEND":
                m = re.match(r'"?([^" ]+)"?\s*(?:\(([^)]*)\))?\s*(?:"[^"]*")?\s*\{(\d+)\}$', rest)
                if not m:
                    send(tag + " BAD APPEND syntax")
                else:
                    n = int(m.group(3))
                    send("+ Ready for literal data")
                    data = f.read(n)
                    # read trailing CRLF after literal
                    f.readline()
                    uid = max(MSGS.keys()) + 1
                    fl = [x.encode() for x in (m.group(2) or "").split() if x.strip()]
                    MSGS[uid] = [fl, data]
                    send(tag + " OK [APPENDUID %d %d] APPEND completed" % (uidvalidity, uid))
            else:
                send(tag + " BAD unknown command")
        try: f.close()
        except Exception: pass
        try: c.close()
        except Exception: pass
    except Exception as e:
        print("imap fake error:", e, file=sys.stderr)
