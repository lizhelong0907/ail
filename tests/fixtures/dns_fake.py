#!/usr/bin/env python3
"""Minimal DNS fake server (UDP + TCP on the same port) for tests.
argv: port
Records:
  example.test        A 203.0.113.7, AAAA 2001:db8::7, MX 20 mail2 / 10 mail1, TXT "v=spf1 -all"
  _sip._tcp.example.test SRV (5,10,5060,sip.example.test) (10,0,5061,sip2.example.test)
  long.example.test   TXT split in two character-strings "part1" "part2"
  alias.test          CNAME example.test + A + MX (same packet)
  alias2.test / alias2mx.test CNAME example.test only (client must follow)
  big.test            UDP answers TC (truncated) -> TCP answer 198.51.100.9
  missing.test        NXDOMAIN
"""
import socket, struct, sys, threading

port = int(sys.argv[1])

def enc(name):
    out = b""
    for lab in name.strip(".").split("."):
        out += bytes([len(lab)]) + lab.encode()
    return out + b"\0"

def parse_q(data):
    qid = data[:2]
    off = 12
    labels = []
    while True:
        l = data[off]
        if l == 0:
            off += 1
            break
        labels.append(data[off + 1:off + 1 + l].decode())
        off += 1 + l
    qtype, _qclass = struct.unpack(">HH", data[off:off + 4])
    return qid, ".".join(labels).lower(), qtype, data[12:off + 4]

def rr(rtype, rdata):
    return b"\xc0\x0c" + struct.pack(">HHIH", rtype, 1, 60, len(rdata)) + rdata

def answer(name, qtype, tcp):
    rrs = []
    if name == "missing.test":
        return 3, False, []
    if name == "big.test" and qtype == 1:
        if not tcp:
            return 0, True, []
        return 0, False, [rr(1, socket.inet_aton("198.51.100.9"))]
    if name in ("alias2.test", "alias2mx.test"):
        rrs.append(rr(5, enc("example.test")))
        return 0, False, rrs
    if name == "alias.test":
        rrs.append(rr(5, enc("example.test")))
        if qtype == 1:
            rrs.append(rr(1, socket.inet_aton("203.0.113.7")))
        elif qtype == 15:
            rrs.append(rr(15, struct.pack(">H", 10) + enc("mail1.example.test")))
        return 0, False, rrs
    if name == "example.test":
        if qtype == 1:
            rrs.append(rr(1, socket.inet_aton("203.0.113.7")))
        elif qtype == 28:
            rrs.append(rr(28, socket.inet_pton(socket.AF_INET6, "2001:db8::7")))
        elif qtype == 15:
            rrs.append(rr(15, struct.pack(">H", 20) + enc("mail2.example.test")))
            rrs.append(rr(15, struct.pack(">H", 10) + enc("mail1.example.test")))
        elif qtype == 16:
            t = b"v=spf1 -all"
            rrs.append(rr(16, bytes([len(t)]) + t))
    elif name == "_sip._tcp.example.test" and qtype == 33:
        rrs.append(rr(33, struct.pack(">HHH", 5, 10, 5060) + enc("sip.example.test")))
        rrs.append(rr(33, struct.pack(">HHH", 10, 0, 5061) + enc("sip2.example.test")))
    elif name == "long.example.test" and qtype == 16:
        rrs.append(rr(16, bytes([5]) + b"part1" + bytes([5]) + b"part2"))
    return 0, False, rrs

def build(data, tcp):
    qid, name, qtype, q = parse_q(data)
    rcode, tc, rrs = answer(name, qtype, tcp)
    flags = 0x8180 | rcode | (0x0200 if tc else 0)
    hdr = qid + struct.pack(">HHHHH", flags, 1, len(rrs), 0, 0)
    return hdr + q + b"".join(rrs)

udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
udp.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
udp.bind(("127.0.0.1", port))
tcp = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
tcp.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
tcp.bind(("127.0.0.1", port))
tcp.listen(8)

def udp_loop():
    while True:
        data, addr = udp.recvfrom(4096)
        try:
            udp.sendto(build(data, False), addr)
        except Exception:
            pass

def tcp_conn(c):
    try:
        while True:
            hdr = c.recv(2)
            if len(hdr) < 2:
                return
            n = struct.unpack(">H", hdr)[0]
            msg = b""
            while len(msg) < n:
                chunk = c.recv(n - len(msg))
                if not chunk:
                    return
                msg += chunk
            resp = build(msg, True)
            c.sendall(struct.pack(">H", len(resp)) + resp)
    finally:
        try:
            c.close()
        except Exception:
            pass

def tcp_loop():
    while True:
        c, _ = tcp.accept()
        threading.Thread(target=tcp_conn, args=(c,), daemon=True).start()

threading.Thread(target=udp_loop, daemon=True).start()
threading.Thread(target=tcp_loop, daemon=True).start()
print("ready", flush=True)
threading.Event().wait()
