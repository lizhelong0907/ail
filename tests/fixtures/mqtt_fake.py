#!/usr/bin/env python3
"""Minimal MQTT 3.1.1 broker for tests: CONNECT, PUBLISH (echoes to "echo/<topic>"),
SUBSCRIBE (SUBACK 0x00), PINGREQ, DISCONNECT. Optional TLS via cert/key args."""
import socket, ssl, sys

port = int(sys.argv[1])
mode = sys.argv[2] if len(sys.argv) > 2 else "plain"   # plain | tls
cert = sys.argv[3] if len(sys.argv) > 3 else None
key = sys.argv[4] if len(sys.argv) > 4 else None

def read_vint(f):
    mult = 1; val = 0
    while True:
        b = f.read(1)
        if not b: return None
        b = b[0]
        val += (b & 127) * mult
        if (b & 128) == 0: return val
        mult *= 128

def u16(b): return (b[0] << 8) | b[1]

def enc_vint(n):
    out = b""
    while True:
        d = n % 128; n //= 128
        if n > 0: d |= 128
        out += bytes([d])
        if n == 0: return out

def publish_pkt(topic, payload):
    body = bytes([len(topic) >> 8, len(topic) & 255]) + topic + payload
    return bytes([0x30]) + enc_vint(len(body)) + body

s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", port)); s.listen(8)
print("ready", flush=True)
while True:
    c, _ = s.accept()
    if mode == "tls":
        try:
            ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            ctx.load_cert_chain(cert, key)
            c = ctx.wrap_socket(c, server_side=True)
        except Exception:
            try: c.close()
            except Exception: pass
            continue
    f = c.makefile("rb")
    try:
        while True:
            hb = f.read(1)
            if not hb: break
            hb = hb[0]
            ln = read_vint(f)
            if ln is None: break
            body = f.read(ln) if ln else b""
            t = hb >> 4
            if t == 1:  # CONNECT
                ok = b"MQTT" in body[:12]
                c.sendall(b"\x20\x02\x00\x00" if ok else b"\x20\x02\x00\x01")
            elif t == 3:  # PUBLISH
                tl = u16(body[0:2]); topic = body[2:2+tl]; payload = body[2+tl:]
                if hb & 1: payload = b"[retained]" + payload
                c.sendall(publish_pkt(b"echo/" + topic, payload))
            elif t == 8:  # SUBSCRIBE
                pid = body[0:2]
                c.sendall(b"\x90\x03" + pid + b"\x00")
            elif t == 12:  # PINGREQ
                c.sendall(b"\xd0\x00")
            elif t == 14:  # DISCONNECT
                break
    except Exception as e:
        print("mqtt fake error:", e, file=sys.stderr)
    try: f.close(); c.close()
    except Exception: pass
