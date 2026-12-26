#!/usr/bin/env python3
"""Minimal Kafka broker (wire v0: Metadata, Produce, Fetch, ListOffsets, CreateTopics) for tests."""
import socket, struct, sys, threading, zlib

PORT = int(sys.argv[1])
LOCK = threading.Lock()
TOPICS = {}  # name -> list of partitions; partition -> list of (msg_bytes_with_crc)

def rd_i16(b, o): return struct.unpack(">h", b[o:o+2])[0], o+2
def rd_i32(b, o): return struct.unpack(">i", b[o:o+4])[0], o+4
def rd_i64(b, o): return struct.unpack(">q", b[o:o+8])[0], o+8
def rd_str(b, o):
    n, o = rd_i16(b, o)
    if n < 0: return None, o
    return b[o:o+n].decode(), o+n
def rd_bytes(b, o):
    n, o = rd_i32(b, o)
    if n < 0: return None, o
    return b[o:o+n], o+n
def w_str(s):
    b = s.encode(); return struct.pack(">h", len(b)) + b
def w_bytes(b):
    if b is None: return struct.pack(">i", -1)
    return struct.pack(">i", len(b)) + b
def w_arr(items):
    return struct.pack(">i", len(items)) + b"".join(items)

def read_frame(f):
    hdr = f.read(4)
    if len(hdr) < 4: return None
    n = struct.unpack(">i", hdr)[0]
    b = f.read(n)
    if len(b) < n: return None
    return b

def parse_msgset(raw):
    out = []
    o = 0
    while o + 12 <= len(raw):
        off, o2 = rd_i64(raw, o)
        sz, o2 = rd_i32(raw, o2)
        if sz < 6 or o2 + sz > len(raw): break
        msg = raw[o2:o2+sz]
        o = o2 + sz
        out.append((off, msg))
    return out, o

def handle_conn(conn):
    f = conn.makefile("rb")
    try:
        while True:
            req = read_frame(f)
            if req is None: break
            key, ver, cid = struct.unpack(">hhi", req[0:8])
            client, o = rd_str(req, 8)
            body = req[o:]
            resp_body = None
            if key == 3:  # Metadata
                cnt, o2 = rd_i32(body, 0)
                topics = []
                for _ in range(cnt):
                    t, o2 = rd_str(body, o2); topics.append(t)
                with LOCK:
                    names = sorted(TOPICS) if cnt == 0 else topics
                    tlist = []
                    for name in names:
                        if name in TOPICS:
                            parts = [struct.pack(">hii", 0, pi, 1) + w_arr([struct.pack(">i", 1)]) + w_arr([struct.pack(">i", 1)]) for pi in range(len(TOPICS[name]))]
                            tlist.append(struct.pack(">h", 0) + w_str(name) + w_arr(parts))
                        else:
                            tlist.append(struct.pack(">h", 3) + w_str(name) + w_arr([]))
                    brokers = [struct.pack(">i", 1) + w_str("127.0.0.1") + struct.pack(">i", PORT)]
                    resp_body = w_arr(brokers) + w_arr(tlist)
            elif key == 0:  # Produce v0
                acks, o2 = rd_i16(body, 0)
                tmo, o2 = rd_i32(body, o2)
                nt, o2 = rd_i32(body, o2)
                resps = []
                for _ in range(nt):
                    topic, o2 = rd_str(body, o2)
                    np_, o2 = rd_i32(body, o2)
                    pres = []
                    for _ in range(np_):
                        part, o2 = rd_i32(body, o2)
                        ms, o2 = rd_bytes(body, o2)
                        entries, used = parse_msgset(ms or b"")
                        with LOCK:
                            if topic not in TOPICS or part < 0 or part >= len(TOPICS[topic]):
                                pres.append(struct.pack(">ihq", part, 3, 0))
                            else:
                                plist = TOPICS[topic][part]
                                base = len(plist)
                                for _off, msg in entries:
                                    # validate crc
                                    crc = struct.unpack(">I", msg[0:4])[0]
                                    if (zlib.crc32(msg[4:]) & 0xffffffff) != crc:
                                        pres.append(struct.pack(">ihq", part, 2, 0))
                                        break
                                    plist.append(msg)
                                else:
                                    pres.append(struct.pack(">ihq", part, 0, base))
                    resps.append(w_str(topic) + w_arr(pres))
                if acks != 0:
                    resp_body = w_arr(resps)
                else:
                    resp_body = None
            elif key == 1:  # Fetch v0
                rid, o2 = rd_i32(body, 0)
                maxw, o2 = rd_i32(body, o2)
                minb, o2 = rd_i32(body, o2)
                nt, o2 = rd_i32(body, o2)
                resps = []
                for _ in range(nt):
                    topic, o2 = rd_str(body, o2)
                    np_, o2 = rd_i32(body, o2)
                    pres = []
                    for _ in range(np_):
                        part, o2 = rd_i32(body, o2)
                        foff, o2 = rd_i64(body, o2)
                        maxb, o2 = rd_i32(body, o2)
                        with LOCK:
                            if topic not in TOPICS or part < 0 or part >= len(TOPICS[topic]):
                                pres.append(struct.pack(">ihq", part, 3, -1) + w_bytes(b""))
                            else:
                                plist = TOPICS[topic][part]
                                hw = len(plist)
                                out = b""
                                for i in range(max(0, foff), hw):
                                    ent = struct.pack(">qi", i, len(plist[i])) + plist[i]
                                    if len(out) + len(ent) > maxb: break
                                    out += ent
                                pres.append(struct.pack(">ihq", part, 0, hw) + w_bytes(out))
                    resps.append(w_str(topic) + w_arr(pres))
                resp_body = w_arr(resps)
            elif key == 2:  # ListOffsets v0
                rid, o2 = rd_i32(body, 0)
                nt, o2 = rd_i32(body, o2)
                resps = []
                for _ in range(nt):
                    topic, o2 = rd_str(body, o2)
                    np_, o2 = rd_i32(body, o2)
                    pres = []
                    for _ in range(np_):
                        part, o2 = rd_i32(body, o2)
                        ts, o2 = rd_i64(body, o2)
                        mno, o2 = rd_i32(body, o2)
                        with LOCK:
                            if topic not in TOPICS or part < 0 or part >= len(TOPICS[topic]):
                                pres.append(struct.pack(">ih", part, 3) + w_arr([]))
                            else:
                                n = len(TOPICS[topic][part])
                                offs = [0] if ts == -2 else [n]
                                pres.append(struct.pack(">ih", part, 0) + w_arr([struct.pack(">q", x) for x in offs[:max(1, mno)]]))
                    resps.append(w_str(topic) + w_arr(pres))
                resp_body = w_arr(resps)
            elif key == 19:  # CreateTopics v0
                nt, o2 = rd_i32(body, 0)
                errs = []
                for _ in range(nt):
                    topic, o2 = rd_str(body, o2)
                    nparts, o2 = rd_i32(body, o2)
                    rf, o2 = rd_i16(body, o2)
                    na, o2 = rd_i32(body, o2)
                    for _ in range(na):
                        p, o2 = rd_i32(body, o2)
                        nr, o2 = rd_i32(body, o2)
                        o2 += 4 * nr
                    nc, o2 = rd_i32(body, o2)
                    for _ in range(nc):
                        _, o2 = rd_str(body, o2); _, o2 = rd_str(body, o2)
                    with LOCK:
                        if topic in TOPICS:
                            errs.append(w_str(topic) + struct.pack(">h", 36))
                        else:
                            TOPICS[topic] = [[] for _ in range(max(1, nparts))]
                            errs.append(w_str(topic) + struct.pack(">h", 0))
                tmo, o2 = rd_i32(body, o2)
                resp_body = w_arr(errs)
            if resp_body is not None:
                conn.sendall(struct.pack(">i", 4 + len(resp_body)) + struct.pack(">i", cid) + resp_body)
    except Exception:
        pass
    finally:
        try: conn.close()
        except Exception: pass

s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", PORT)); s.listen(8)
print("ready", flush=True)
while True:
    c, _ = s.accept()
    threading.Thread(target=handle_conn, args=(c,), daemon=True).start()
