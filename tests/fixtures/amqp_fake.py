#!/usr/bin/env python3
"""Minimal AMQP 0-9-1 broker for tests: user/pass auth, exchanges (direct/fanout/topic),
queues, publish/get/consume/ack/nack/qos/purge/delete, in memory."""
import socket, struct, sys, threading

PORT = int(sys.argv[1])
EXPECT_USER = sys.argv[2] if len(sys.argv) > 2 else "guest"
EXPECT_PASS = sys.argv[3] if len(sys.argv) > 3 else "guest"

def enc_shortstr(s):
    b = s.encode() if isinstance(s, str) else s
    return bytes([len(b)]) + b

def enc_longstr(b):
    if isinstance(b, str): b = b.encode()
    return struct.pack(">I", len(b)) + b

def dec_shortstr(b, o):
    n = b[o]; return b[o+1:o+1+n].decode(), o+1+n

def dec_longstr(b, o):
    n = struct.unpack(">I", b[o:o+4])[0]; return b[o+4:o+4+n], o+4+n

def dec_table(b, o):
    n = struct.unpack(">I", b[o:o+4])[0]; end = o + 4 + n; o += 4
    out = {}
    while o < end:
        k, o = dec_shortstr(b, o)
        t = chr(b[o]); o += 1
        if t == 't': out[k] = b[o] != 0; o += 1
        elif t == 'b': out[k] = struct.unpack(">b", b[o:o+1])[0]; o += 1
        elif t == 'B': out[k] = b[o]; o += 1
        elif t == 's': out[k] = struct.unpack(">h", b[o:o+2])[0]; o += 2
        elif t == 'u': out[k] = struct.unpack(">H", b[o:o+2])[0]; o += 2
        elif t == 'I': out[k] = struct.unpack(">i", b[o:o+4])[0]; o += 4
        elif t == 'i': out[k] = struct.unpack(">I", b[o:o+4])[0]; o += 4
        elif t == 'l': out[k] = struct.unpack(">q", b[o:o+8])[0]; o += 8
        elif t == 'L': out[k] = struct.unpack(">Q", b[o:o+8])[0]; o += 8
        elif t == 'f': out[k] = struct.unpack(">f", b[o:o+4])[0]; o += 4
        elif t == 'd': out[k] = struct.unpack(">d", b[o:o+8])[0]; o += 8
        elif t == 'S': out[k], o = dec_longstr(b, o); out[k] = out[k].decode()
        elif t == 'x': out[k], o = dec_longstr(b, o)
        elif t == 'T': out[k] = struct.unpack(">Q", b[o:o+8])[0]; o += 8
        elif t == 'F':
            out[k], o = dec_table(b, o)
        elif t == 'A':
            n2 = struct.unpack(">I", b[o:o+4])[0]; o2 = o + 4; e2 = o2 + n2; arr = []
            while o2 < e2:
                t2 = chr(b[o2]); o2 += 1
                if t2 == 'S': v, o2 = dec_longstr(b, o2); arr.append(v.decode())
                elif t2 == 'I': arr.append(struct.unpack(">i", b[o2:o2+4])[0]); o2 += 4
                elif t2 == 'l': arr.append(struct.unpack(">q", b[o2:o2+8])[0]); o2 += 8
                elif t2 == 't': arr.append(b[o2] != 0); o2 += 1
                else: raise ValueError("array tag " + t2)
            out[k] = arr; o = e2
        elif t == 'V': out[k] = None
        else: raise ValueError("table tag " + t)
    return out, end

def frame(ft, ch, body):
    return struct.pack(">BHI", ft, ch, len(body)) + body + b"\xce"

def method(ch, cls, mth, args=b""):
    return frame(1, ch, struct.pack(">HH", cls, mth) + args)

class Broker:
    def __init__(self):
        self.queues = {}      # name -> list of (exchange, rk, hdr_payload, body)
        self.unacked = {}     # dtag -> (queue, msg)
        self.exchanges = {"": "direct", "amq.direct": "direct", "amq.fanout": "fanout", "amq.topic": "topic", "amq.headers": "headers"}
        self.bindings = []    # (queue, exchange, rk)
        self.consumers = []   # (ctag, queue, ch, no_ack)
        self.dtag = 0
        self.gen = 0

    def route(self, exchange, rk, hdr, body):
        targets = []
        if exchange == "":
            if rk in self.queues: targets.append(rk)
        else:
            et = self.exchanges.get(exchange)
            for q, ex, key in self.bindings:
                if ex != exchange or q not in self.queues: continue
                if et == "fanout": targets.append(q)
                elif et == "topic":
                    if topic_match(key, rk): targets.append(q)
                elif et == "direct":
                    if key == rk: targets.append(q)
        for q in targets:
            self.queues[q].append((exchange, rk, hdr, body))

def topic_match(pattern, key):
    def split(s): return s.split(".") if s else []
    pp, kk = split(pattern), split(key)
    from functools import lru_cache
    @lru_cache(None)
    def m(i, j):
        if i == len(pp): return j == len(kk)
        if pp[i] == "#": return m(i+1, j) or (j < len(kk) and m(i, j+1))
        if j == len(kk): return False
        if pp[i] == "*" or pp[i] == kk[j]: return m(i+1, j+1)
        return False
    return m(0, 0)

def send_delivery(conn, ch, ctag, dtag, msg, redel=False):
    ex, rk, hdr, body = msg
    args = enc_shortstr(ctag) + struct.pack(">Q", dtag) + bytes([1 if redel else 0]) + enc_shortstr(ex) + enc_shortstr(rk)
    conn.sendall(method(ch, 60, 60, args))
    conn.sendall(frame(2, ch, hdr))
    for i in range(0, len(body), 4096):
        conn.sendall(frame(3, ch, body[i:i+4096]))

def serve(conn):
    br = Broker()
    f = conn.makefile("rb")
    hdr8 = f.read(8)
    if hdr8 != b"AMQP\x00\x00\x09\x01":
        conn.close(); return
    # Connection.Start
    props = b"\x00\x00\x00\x00"
    conn.sendall(method(0, 10, 10, b"\x00\x09" + props + enc_longstr("PLAIN") + enc_longstr("en_US")))
    # Start-Ok
    ft, ch, body = read_frame(f)
    if not (ft == 1 and struct.unpack(">HH", body[:4]) == (10, 11)):
        conn.close(); return
    o = 4
    _, o = dec_table(body, o)
    mech, o = dec_shortstr(body, o)
    resp, o = dec_longstr(body, o)
    locale, o = dec_shortstr(body, o)
    parts = resp.split(b"\x00")
    user = parts[1].decode() if len(parts) > 2 else ""
    pw = parts[2].decode() if len(parts) > 2 else ""
    if mech != "PLAIN" or user != EXPECT_USER or pw != EXPECT_PASS:
        args = struct.pack(">H", 403) + enc_shortstr("ACCESS_REFUSED - Login was refused") + struct.pack(">HH", 10, 11)
        conn.sendall(method(0, 10, 50, args))
        try:
            read_frame(f)
        except Exception:
            pass
        conn.close(); return
    # Tune
    conn.sendall(method(0, 10, 30, struct.pack(">HIH", 2047, 131072, 60)))
    ft, ch, body = read_frame(f)  # Tune-Ok
    ft, ch, body = read_frame(f)  # Connection.Open
    conn.sendall(method(0, 10, 41, enc_shortstr("")))
    ft, ch, body = read_frame(f)  # Channel.Open
    conn.sendall(method(1, 20, 11, enc_longstr("")))
    while True:
        r = read_frame(f)
        if r is None: break
        ft, ch, body = r
        if ft == 8:
            conn.sendall(frame(8, 0, b"")); continue
        if ft != 1: continue
        cls, mth = struct.unpack(">HH", body[:4])
        a = body[4:]
        if (cls, mth) == (10, 50):
            conn.sendall(method(0, 10, 51, b"")); break
        elif (cls, mth) == (20, 10):
            conn.sendall(method(ch, 20, 11, enc_longstr("")))
        elif (cls, mth) == (20, 41):
            pass  # Channel.Close-Ok from client
        elif (cls, mth) == (40, 10):
            o = 2
            name, o = dec_shortstr(a, o)
            etype, o = dec_shortstr(a, o)
            o += 1
            _, o = dec_table(a, o)
            br.exchanges[name] = etype
            conn.sendall(method(ch, 40, 11, b""))
        elif (cls, mth) == (50, 10):
            o = 2
            q, o = dec_shortstr(a, o)
            bits = a[o]; o += 1
            _, o = dec_table(a, o)
            passive = bits & 1
            if not q:
                br.gen += 1; q = "amq.gen-%d" % br.gen
            if passive and q not in br.queues:
                conn.sendall(method(ch, 20, 40, struct.pack(">H", 404) + enc_shortstr("NOT_FOUND - no queue '" + q + "'") + struct.pack(">HH", 50, 10)))
                continue
            if q not in br.queues: br.queues[q] = []
            conn.sendall(method(ch, 50, 11, enc_shortstr(q) + struct.pack(">II", len(br.queues[q]), len([c for c in br.consumers if c[1] == q]))))
        elif (cls, mth) == (50, 20):
            o = 2
            q, o = dec_shortstr(a, o)
            ex, o = dec_shortstr(a, o)
            rk, o = dec_shortstr(a, o)
            br.bindings.append((q, ex, rk))
            if q not in br.queues: br.queues[q] = []
            conn.sendall(method(ch, 50, 21, b""))
        elif (cls, mth) == (50, 30):
            o = 2
            q, o = dec_shortstr(a, o)
            n = len(br.queues.get(q, []))
            br.queues[q] = []
            conn.sendall(method(ch, 50, 31, struct.pack(">I", n)))
        elif (cls, mth) == (50, 40):
            o = 2
            q, o = dec_shortstr(a, o)
            n = len(br.queues.pop(q, []))
            conn.sendall(method(ch, 50, 41, struct.pack(">I", n)))
        elif (cls, mth) == (60, 10):
            conn.sendall(method(ch, 60, 11, b""))
        elif (cls, mth) == (60, 20):
            o = 2
            q, o = dec_shortstr(a, o)
            ctag, o = dec_shortstr(a, o)
            bits = a[o]; o += 1
            if not ctag:
                br.gen += 1; ctag = "amq.ctag-%d" % br.gen
            no_ack = (bits & 2) != 0
            br.consumers.append((ctag, q, ch, no_ack))
            if q not in br.queues: br.queues[q] = []
            conn.sendall(method(ch, 60, 21, enc_shortstr(ctag)))
        elif (cls, mth) == (60, 40):
            o = 2
            ex, o = dec_shortstr(a, o)
            rk, o = dec_shortstr(a, o)
            # content header
            hft, hch, hbody = read_frame(f)
            body_size = struct.unpack(">Q", hbody[4:12])[0]
            got = b""
            while len(got) < body_size:
                bft, bch, bbody = read_frame(f)
                got += bbody
            br.route(ex, rk, hbody, got)
            # deliver to consumers where queues got messages
            for ctag, q, cch, no_ack in list(br.consumers):
                while br.queues.get(q):
                    msg = br.queues[q].pop(0)
                    br.dtag += 1
                    if no_ack:
                        send_delivery(conn, cch, ctag, br.dtag, msg)
                    else:
                        br.unacked[br.dtag] = (q, msg)
                        send_delivery(conn, cch, ctag, br.dtag, msg)
        elif (cls, mth) == (60, 70):
            o = 2
            q, o = dec_shortstr(a, o)
            no_ack = a[o] != 0
            if not br.queues.get(q):
                conn.sendall(method(ch, 60, 72, enc_shortstr("")))
            else:
                msg = br.queues[q].pop(0)
                br.dtag += 1
                dtag = br.dtag
                if not no_ack:
                    br.unacked[dtag] = (q, msg)
                ex, rk, hdr, mbody = msg
                args = struct.pack(">Q", dtag) + bytes([0]) + enc_shortstr(ex) + enc_shortstr(rk) + struct.pack(">I", len(br.queues[q]))
                conn.sendall(method(ch, 60, 71, args))
                conn.sendall(frame(2, ch, hdr))
                for i in range(0, len(mbody), 4096):
                    conn.sendall(frame(3, ch, mbody[i:i+4096]))
        elif (cls, mth) == (60, 80):
            dtag = struct.unpack(">Q", a[0:8])[0]
            multiple = a[8] & 1
            if multiple:
                for k in [k for k in br.unacked if k <= dtag]: br.unacked.pop(k)
            else:
                br.unacked.pop(dtag, None)
        elif (cls, mth) == (60, 120):
            dtag = struct.unpack(">Q", a[0:8])[0]
            bits = a[8]
            multiple = bits & 1
            requeue = (bits & 2) != 0
            keys = [k for k in br.unacked if (k <= dtag if multiple else k == dtag)]
            for k in sorted(keys):
                q, msg = br.unacked.pop(k)
                if requeue: br.queues[q].insert(0, msg)
        else:
            conn.sendall(method(ch, 20, 40, struct.pack(">H", 540) + enc_shortstr("NOT_IMPLEMENTED") + struct.pack(">HH", cls, mth)))
    conn.close()

def read_frame(f):
    hdr = f.read(7)
    if len(hdr) < 7: return None
    ft, ch, sz = struct.unpack(">BHI", hdr)
    body = f.read(sz)
    fin = f.read(1)
    if len(body) < sz or len(fin) < 1: return None
    return ft, ch, body

s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", PORT)); s.listen(8)
print("ready", flush=True)
while True:
    c, _ = s.accept()
    threading.Thread(target=serve, args=(c,), daemon=True).start()
