#!/usr/bin/env python3
"""Minimal MySQL protocol 4.1 fake server for tests.
argv: port [mode=native|caching_sha2|caching_sha2_full|switch] [cert key]
Modes:
  native            handshake plugin mysql_native_password, verify scramble, OK
  caching_sha2      handshake plugin caching_sha2_password, verify, AuthMoreData 0x03 then OK
  caching_sha2_full handshake caching_sha2_password, AuthMoreData 0x04 -> cleartext password (TLS only)
  switch            handshake caching_sha2_password, then AuthSwitchRequest to mysql_native_password
Queries:
  SELECT 1 AS one, 'hi' AS two, NULL AS three -> [["1","hi",None]]
  SELECT id, name FROM t ORDER BY id          -> [["1","alice"],["2",None]]
  INSERT ...                                  -> OK affected 2, insert_id 7
  ERROR ...                                   -> ERR 1064 (42000)
  anything else                               -> OK affected 0
Prepared:
  SELECT ? AS a, ? AS b                       -> binary row of both params (VAR_STRING)
  SELECT id, name FROM t WHERE id > ?         -> binary rows (id LONG, name VAR_STRING)
  INSERT ...                                  -> OK affected 1, insert_id 9
  ERROR ...                                   -> ERR 1064
"""
import hashlib, socket, ssl, struct, sys, threading
MIGRATIONS = []
MIG_LOCK = threading.Lock()

port = int(sys.argv[1])
mode = sys.argv[2] if len(sys.argv) > 2 else "native"
cert = sys.argv[3] if len(sys.argv) > 3 else None
key = sys.argv[4] if len(sys.argv) > 4 else None
USER = "u"
PASSWORD = "secret"
PLUGIN = "caching_sha2_password" if mode == "switch" or mode.startswith("caching_sha2") else "mysql_native_password"
CAPS = 1 | 4 | 0x200 | 0x2000 | 0x8000 | 0x80000 | 0x20000 | 0x40000 | (0x800 if cert else 0)

def recv_exact(c, n):
    buf = b""
    while len(buf) < n:
        chunk = c.recv(n - len(buf))
        if not chunk:
            return None
        buf += chunk
    return buf

def read_packet(c):
    hdr = recv_exact(c, 4)
    if hdr is None:
        return None
    n = hdr[0] | (hdr[1] << 8) | (hdr[2] << 16)
    payload = recv_exact(c, n) if n else b""
    return hdr[3], payload

def write_packet(c, seq, payload):
    n = len(payload)
    c.sendall(bytes([n & 255, (n >> 8) & 255, (n >> 16) & 255, seq & 255]) + payload)

def lenenc_str(b):
    n = len(b)
    if n < 251:
        head = bytes([n])
    elif n < 65536:
        head = b"\xfc" + struct.pack("<H", n)
    elif n < 16777216:
        head = b"\xfd" + struct.pack("<I", n)[:3]
    else:
        head = b"\xfe" + struct.pack("<Q", n)
    return head + b

def lenenc_int(n):
    if n < 251:
        return bytes([n])
    if n < 65536:
        return b"\xfc" + struct.pack("<H", n)
    return b"\xfd" + struct.pack("<I", n)[:3]

def read_lenenc(b, off):
    f = b[off]
    if f < 251:
        return f, off + 1
    if f == 252:
        return struct.unpack_from("<H", b, off + 1)[0], off + 3
    if f == 253:
        return b[off + 1] | (b[off + 2] << 8) | (b[off + 3] << 16), off + 4
    return struct.unpack_from("<Q", b, off + 1)[0], off + 9

def err(c, seq, code, state, msg):
    write_packet(c, seq, b"\xff" + struct.pack("<H", code) + b"#" + state.encode() + msg.encode())

def ok(c, seq, affected=0, insert_id=0):
    write_packet(c, seq, b"\x00" + lenenc_int(affected) + lenenc_int(insert_id) + struct.pack("<HH", 2, 0))

def eof(c, seq):
    write_packet(c, seq, b"\xfe" + struct.pack("<HH", 0, 2))

def col_def(name, ctype=253, flags=0):
    b = b""
    for s in ("def", "", "", "", name, name):
        b += lenenc_str(s.encode())
    b += b"\x0c" + struct.pack("<H", 45) + struct.pack("<I", 255) + bytes([ctype]) + struct.pack("<H", flags) + bytes([0, 0, 0])
    return b

def bin_row(vals, types):
    n = len(vals)
    bm = bytearray((n + 9) // 8)
    body = b""
    for i, (v, t) in enumerate(zip(vals, types)):
        if v is None:
            bit = i + 2
            bm[bit // 8] |= 1 << (bit % 8)
        elif t == 3:
            body += v if isinstance(v, bytes) else struct.pack("<i", v)
        else:
            body += lenenc_str(v if isinstance(v, bytes) else str(v).encode())
    return b"\x00" + bytes(bm) + body

def send_text_result(c, s, cols, rows):
    write_packet(c, s, lenenc_int(len(cols))); s += 1
    for (nm, t, fl) in cols:
        write_packet(c, s, col_def(nm, t, fl)); s += 1
    eof(c, s); s += 1
    for row in rows:
        body = b""
        for v in row:
            body += b"\xfb" if v is None else lenenc_str(v if isinstance(v, bytes) else str(v).encode())
        write_packet(c, s, body); s += 1
    eof(c, s)

def send_bin_result(c, s, cols, rows):
    write_packet(c, s, lenenc_int(len(cols))); s += 1
    for (nm, t, fl) in cols:
        write_packet(c, s, col_def(nm, t, fl)); s += 1
    eof(c, s); s += 1
    types = [t for (_nm, t, _fl) in cols]
    for row in rows:
        write_packet(c, s, bin_row(row, types)); s += 1
    eof(c, s)

def handle_query(c, sql, s):
    low = sql.strip().lower()
    if low.startswith("select version from schema_migrations"):
        with MIG_LOCK:
            vers = sorted(MIGRATIONS)
        send_text_result(c, s, [("version", 253, 0)], [[v] for v in vers])
    elif low.startswith("create table") or low.startswith("begin") or low.startswith("commit") or low.startswith("rollback"):
        ok(c, s, affected=0)
    elif low.startswith("select 1 as one"):
        send_text_result(c, s, [("one", 253, 0), ("two", 253, 0), ("three", 253, 0)], [["1", "hi", None]])
    elif low.startswith("select id, name from t order by id"):
        send_text_result(c, s, [("id", 3, 0), ("name", 253, 0)], [["1", "alice"], ["2", None]])
    elif low.startswith("insert"):
        ok(c, s, affected=2, insert_id=7)
    elif low.startswith("error"):
        err(c, s, 1064, "42000", 'You have an error in your SQL syntax near "ERROR"')
    else:
        ok(c, s, affected=0)

def scramble_native(pw, nonce):
    s1 = hashlib.sha1(pw).digest()
    s2 = hashlib.sha1(s1).digest()
    mix = hashlib.sha1(nonce + s2).digest()
    return bytes(a ^ b for a, b in zip(s1, mix))

def scramble_caching(pw, nonce):
    p1 = hashlib.sha256(pw).digest()
    p2 = hashlib.sha256(p1).digest()
    mix = hashlib.sha256(p2 + nonce).digest()
    return bytes(a ^ b for a, b in zip(p1, mix))

def handle_conn(c):
    auth1 = b"12345678"
    auth2 = b"abcdefghijkl\0"
    nonce = auth1 + auth2[:-1]
    hs = b"\x0a" + b"8.0.0-fake\0" + struct.pack("<I", 1) + auth1 + b"\x00"
    hs += struct.pack("<H", CAPS & 0xFFFF) + bytes([45]) + struct.pack("<H", 2) + struct.pack("<H", CAPS >> 16)
    hs += bytes([21]) + b"\x00" * 10 + auth2 + PLUGIN.encode() + b"\x00"
    write_packet(c, 0, hs)
    tls = False
    r = read_packet(c)
    if r is None:
        return
    seq, payload = r
    if len(payload) == 32 and ((payload[0] | (payload[1] << 8)) & 0x800):
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        ctx.load_cert_chain(cert, key)
        c = ctx.wrap_socket(c, server_side=True)
        tls = True
        r = read_packet(c)
        if r is None:
            return
        seq, payload = r
    off = 4 + 4 + 1 + 23
    end = payload.index(b"\x00", off)
    user = payload[off:end].decode()
    off = end + 1
    alen = payload[off]
    off += 1
    auth = payload[off:off + alen]
    ns = seq + 1
    if user != USER:
        err(c, ns, 1045, "28000", "Access denied for user '%s'" % user)
        return
    if mode == "switch":
        if auth != scramble_caching(PASSWORD.encode(), nonce):
            err(c, ns, 1045, "28000", "Access denied")
            return
        write_packet(c, ns, b"\xfe" + b"mysql_native_password\x00" + auth2)
        r2 = read_packet(c)
        if r2 is None:
            return
        seq2, p2 = r2
        if p2 != scramble_native(PASSWORD.encode(), auth2[:-1]):
            err(c, seq2 + 1, 1045, "28000", "Access denied")
            return
        ok(c, seq2 + 1)
    elif mode == "caching_sha2_full":
        if auth != scramble_caching(PASSWORD.encode(), nonce):
            err(c, ns, 1045, "28000", "Access denied")
            return
        write_packet(c, ns, b"\x01\x04")
        if not tls:
            return
        r2 = read_packet(c)
        if r2 is None:
            return
        seq2, p2 = r2
        if p2[:-1] != PASSWORD.encode():
            err(c, seq2 + 1, 1045, "28000", "Access denied")
            return
        ok(c, seq2 + 1)
    elif mode == "caching_sha2":
        if auth != scramble_caching(PASSWORD.encode(), nonce):
            err(c, ns, 1045, "28000", "Access denied")
            return
        write_packet(c, ns, b"\x01\x03")
        ok(c, ns + 1)
    else:
        if auth != scramble_native(PASSWORD.encode(), nonce):
            err(c, ns, 1045, "28000", "Access denied")
            return
        ok(c, ns)
    stmts = {}
    next_stmt = 1
    while True:
        r = read_packet(c)
        if r is None:
            return
        seq, payload = r
        if not payload:
            return
        cmd = payload[0]
        if cmd == 1:
            return
        if cmd == 3:
            handle_query(c, payload[1:].decode(), seq + 1)
        elif cmd == 0x16:
            sql = payload[1:].decode()
            nparams = sql.count("?")
            if sql.startswith("SELECT ? AS a, ? AS b"):
                cols = [("a", 253, 0), ("b", 253, 0)]
            elif sql.startswith("SELECT id, name FROM t WHERE id > ?"):
                cols = [("id", 3, 0), ("name", 253, 0)]
            elif sql.upper().startswith("SELECT"):
                cols = [("v", 253, 0)]
            else:
                cols = []
            sid = next_stmt
            next_stmt += 1
            stmts[sid] = (sql, cols)
            write_packet(c, seq + 1, b"\x00" + struct.pack("<IHHBH", sid, len(cols), nparams, 0, 0))
            s = seq + 2
            for k in range(nparams):
                write_packet(c, s, col_def("?")); s += 1
            if nparams:
                eof(c, s); s += 1
            for (nm, t, fl) in cols:
                write_packet(c, s, col_def(nm, t, fl)); s += 1
            if cols:
                eof(c, s)
        elif cmd == 0x17:
            sid = struct.unpack_from("<I", payload, 1)[0]
            off = 6 + 4
            sql, cols = stmts.get(sid, ("", []))
            nparams = sql.count("?")
            bml = (nparams + 7) // 8
            bm = payload[off:off + bml]; off += bml
            off += 1
            off += 2 * nparams
            params = []
            for k in range(nparams):
                if bm[k // 8] & (1 << (k % 8)):
                    params.append(None)
                else:
                    ln, off = read_lenenc(payload, off)
                    val = payload[off:off + ln]; off += ln
                    params.append(val.decode())
            s = seq + 1
            if sql.startswith("ERROR"):
                err(c, s, 1064, "42000", 'You have an error in your SQL syntax near "ERROR"')
            elif sql.strip().lower().startswith("insert into schema_migrations"):
                with MIG_LOCK:
                    MIGRATIONS.append(params[0] if params and params[0] is not None else "")
                ok(c, s, affected=1)
            elif sql.startswith("SELECT ? AS a, ? AS b"):
                send_bin_result(c, s, cols, [[params[0], params[1]]])
            elif sql.startswith("SELECT id, name FROM t WHERE id > ?"):
                thr = int(params[0]) if params and params[0] is not None else 0
                rows = [(1, "alice"), (2, None)]
                rows = [r for r in rows if r[0] > thr]
                send_bin_result(c, s, cols, [[r[0], r[1]] for r in rows])
            elif sql.startswith("INSERT"):
                ok(c, s, affected=1, insert_id=9)
            elif sql.upper().startswith("SELECT"):
                v = params[0] if params else None
                send_bin_result(c, s, cols, [[v]])
            else:
                ok(c, s, affected=0)
        elif cmd == 0x19:
            pass
        else:
            err(c, seq + 1, 1047, "08S01", "unknown command %d" % cmd)

s = socket.socket()
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", port))
s.listen(8)

def serve(c):
    try:
        handle_conn(c)
    except Exception:
        pass
    try:
        c.close()
    except Exception:
        pass

print("ready", flush=True)
while True:
    c, _ = s.accept()
    threading.Thread(target=serve, args=(c,), daemon=True).start()
