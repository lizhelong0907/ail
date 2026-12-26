#!/usr/bin/env python3
"""Minimal PostgreSQL v3 wire-protocol server for tests.

argv: port [auth=trust|md5|scram] [cert] [key]
Supports: SSLRequest (when cert given), StartupMessage, AuthenticationOk / Cleartext / MD5 / SCRAM-SHA-256,
simple Query (Q) and extended Parse/Bind/Describe/Execute/Sync with text params (echoed back in order).
"""
import base64, hashlib, hmac, os, socket, struct, sys, threading

port = int(sys.argv[1])
auth = sys.argv[2] if len(sys.argv) > 2 else "trust"
cert = sys.argv[3] if len(sys.argv) > 3 else None
key = sys.argv[4] if len(sys.argv) > 4 else None
USER = "u"
PASSWORD = "secret"
MIGRATIONS = []
MIG_LOCK = threading.Lock()


def send_msg(c, tag, body=b""):
    c.sendall(tag + struct.pack(">I", len(body) + 4) + body)


def recv_exact(c, n):
    buf = b""
    while len(buf) < n:
        chunk = c.recv(n - len(buf))
        if not chunk:
            return None
        buf += chunk
    return buf


def error(c, code, msg):
    body = b"SERROR\0C" + code.encode() + b"\0M" + msg.encode() + b"\0\0"
    send_msg(c, b"E", body)


def cstr(b, off):
    end = b.index(b"\0", off)
    return b[off:end].decode(), end + 1



def recv_msg(c):
    hdr = recv_exact(c, 5)
    if hdr is None:
        return None
    tag = hdr[0:1]
    n = struct.unpack(">I", hdr[1:5])[0]
    body = recv_exact(c, n - 4) if n > 4 else b""
    return tag, body


def authed_ready(c):
    send_msg(c, b"S", b"server_version\0" + b"16.0\0")
    send_msg(c, b"K", struct.pack(">II", 1234, 5678))
    send_msg(c, b"Z", b"I")


def row_desc(cols):
    body = struct.pack(">H", len(cols))
    for name in cols:
        body += name.encode() + b"\0" + struct.pack(">IHIhih", 0, 0, 25, -1, -1, 0)
    return body


def data_row(vals):
    body = struct.pack(">H", len(vals))
    for v in vals:
        if v is None:
            body += struct.pack(">i", -1)
        else:
            b = v.encode()
            body += struct.pack(">i", len(b)) + b
    return body


def handle_conn(c, tls_cert, tls_key):
    while True:
        hdr = recv_exact(c, 4)
        if hdr is None:
            return
        n = struct.unpack(">I", hdr)[0]
        rest = recv_exact(c, n - 4)
        if not rest:
            return
        code = struct.unpack(">I", rest[0:4])[0]
        if code == 80877103:  # SSLRequest
            if tls_cert:
                c.sendall(b"S")
                import ssl
                ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
                ctx.load_cert_chain(tls_cert, tls_key)
                c = ctx.wrap_socket(c, server_side=True)
                hdr = recv_exact(c, 4)
                if hdr is None:
                    return
                n = struct.unpack(">I", hdr)[0]
                rest = recv_exact(c, n - 4)
                code = struct.unpack(">I", rest[0:4])[0]
            else:
                c.sendall(b"N")
                continue
        if code != 196608:
            return
        params = {}
        off = 4
        while off < len(rest) and rest[off] != 0:
            k, off = cstr(rest, off)
            v, off = cstr(rest, off)
            params[k] = v
        break
    user = params.get("user", "")
    if auth == "cleartext":
        send_msg(c, b"R", struct.pack(">I", 3))
        tag, body = recv_msg(c)
        if tag != b"p" or body[:-1].decode() != PASSWORD:
            error(c, "28P01", "password authentication failed")
            return
        send_msg(c, b"R", struct.pack(">I", 0))
    elif auth == "md5":
        salt = os.urandom(4)
        send_msg(c, b"R", struct.pack(">I", 5) + salt)
        tag, body = recv_msg(c)
        pw = body[:-1].decode()
        inner = hashlib.md5((PASSWORD + USER).encode()).hexdigest()
        want = "md5" + hashlib.md5(inner.encode() + salt).hexdigest()
        if tag != b"p" or pw != want:
            error(c, "28P01", "password authentication failed")
            return
        send_msg(c, b"R", struct.pack(">I", 0))
    elif auth == "scram":
        send_msg(c, b"R", struct.pack(">I", 10) + b"SCRAM-SHA-256\0\0")
        tag, body = recv_msg(c)
        mech_end = body.index(b"\0")
        mech = body[:mech_end].decode()
        clen = struct.unpack(">i", body[mech_end + 1:mech_end + 5])[0]
        client_first = body[mech_end + 5:mech_end + 5 + clen].decode()
        if mech != "SCRAM-SHA-256" or not client_first.startswith("n=,r="):
            error(c, "28000", "bad SASL start")
            return
        cn = client_first[5:]
        salt = os.urandom(16)
        iters = 4096
        # printable nonce suffix (distinct from client nonce)
        sn = cn + base64.b64encode(os.urandom(12)).decode()
        server_first = "r=%s,s=%s,i=%d" % (sn, base64.b64encode(salt).decode(), iters)
        send_msg(c, b"R", struct.pack(">I", 11) + server_first.encode())
        tag, body = recv_msg(c)
        client_final = body.decode()
        parts = client_final.split(",")
        if len(parts) != 3 or parts[0] != "c=biws" or not parts[1].startswith("r=") or not parts[2].startswith("p="):
            error(c, "28000", "bad SASL continue")
            return
        if parts[1][2:] != sn:
            error(c, "28000", "nonce mismatch")
            return
        no_proof = ",".join(parts[:2])
        proof = base64.b64decode(parts[2][2:])
        salted = hashlib.pbkdf2_hmac("sha256", PASSWORD.encode(), salt, iters, 32)
        client_key = hmac.new(salted, b"Client Key", hashlib.sha256).digest()
        stored_key = hashlib.sha256(client_key).digest()
        auth_msg = (client_first + "," + server_first + "," + no_proof).encode()
        client_sig = hmac.new(stored_key, auth_msg, hashlib.sha256).digest()
        recovered = bytes(a ^ b for a, b in zip(proof, client_sig))
        if hashlib.sha256(recovered).digest() != stored_key:
            error(c, "28P01", "SCRAM authentication failed")
            return
        server_key = hmac.new(salted, b"Server Key", hashlib.sha256).digest()
        server_sig = base64.b64encode(hmac.new(server_key, auth_msg, hashlib.sha256).digest()).decode()
        send_msg(c, b"R", struct.pack(">I", 12) + ("v=" + server_sig).encode())
        send_msg(c, b"R", struct.pack(">I", 0))
    else:
        send_msg(c, b"R", struct.pack(">I", 0))
    authed_ready(c)

    parsed_sql = ""
    bound_params = []
    desc_cols = []
    while True:
        m = recv_msg(c)
        if m is None:
            return
        tag, body = m
        if tag == b"X":
            return
        if tag == b"Q":
            sql = body[:-1].decode()
            low = sql.strip().lower()
            if low.startswith("select version from schema_migrations"):
                with MIG_LOCK:
                    vers = sorted(MIGRATIONS)
                send_msg(c, b"T", row_desc(["version"]))
                for v in vers:
                    send_msg(c, b"D", data_row([v]))
                send_msg(c, b"C", ("SELECT %d\0" % len(vers)).encode())
            elif low.startswith("create table"):
                send_msg(c, b"C", b"CREATE TABLE\0")
            elif low.startswith("begin"):
                send_msg(c, b"C", b"BEGIN\0")
            elif low.startswith("commit"):
                send_msg(c, b"C", b"COMMIT\0")
            elif low.startswith("rollback"):
                send_msg(c, b"C", b"ROLLBACK\0")
            elif low.startswith("select id, name"):
                send_msg(c, b"T", row_desc(["id", "name"]))
                send_msg(c, b"D", data_row(["1", "alice"]))
                send_msg(c, b"D", data_row(["2", None]))
                send_msg(c, b"C", b"SELECT 2\0")
            elif low.startswith("select 1"):
                send_msg(c, b"T", row_desc(["?column?"]))
                send_msg(c, b"D", data_row(["1"]))
                send_msg(c, b"C", b"SELECT 1\0")
            elif low.startswith("insert"):
                send_msg(c, b"C", b"INSERT 0 1\0")
            elif low.startswith("error"):
                error(c, "42601", 'syntax error at or near "ERROR"')
            else:
                send_msg(c, b"T", row_desc(["ok"]))
                send_msg(c, b"D", data_row(["1"]))
                send_msg(c, b"C", b"SELECT 1\0")
            send_msg(c, b"Z", b"I")
        elif tag == b"P":
            off = 0
            _, off = cstr(body, off)          # statement name
            parsed_sql, off = cstr(body, off)
            send_msg(c, b"1")
        elif tag == b"B":
            off = 0
            _, off = cstr(body, off)          # portal
            _, off = cstr(body, off)          # statement
            nfmt = struct.unpack(">H", body[off:off + 2])[0]
            off += 2 + 2 * nfmt
            nparams = struct.unpack(">H", body[off:off + 2])[0]
            off += 2
            bound_params = []
            for _ in range(nparams):
                ln = struct.unpack(">i", body[off:off + 4])[0]
                off += 4
                if ln < 0:
                    bound_params.append(None)
                else:
                    bound_params.append(body[off:off + ln].decode())
                    off += ln
            send_msg(c, b"2")
        elif tag == b"D":
            if parsed_sql.strip().lower().startswith("insert into schema_migrations"):
                desc_cols = []
            elif b"$2" in parsed_sql.encode():
                desc_cols = ["a", "b"]
            elif b"$1" in parsed_sql.encode():
                desc_cols = ["a"]
            else:
                desc_cols = []
            if desc_cols:
                send_msg(c, b"T", row_desc(desc_cols))
            else:
                send_msg(c, b"n")
        elif tag == b"E":
            if desc_cols:
                vals = [bound_params[i] if i < len(bound_params) else None for i in range(len(desc_cols))]
                send_msg(c, b"D", data_row(vals))
                send_msg(c, b"C", b"SELECT 1\0")
            else:
                if parsed_sql.strip().lower().startswith("insert into schema_migrations"):
                    with MIG_LOCK:
                        MIGRATIONS.append(bound_params[0] if bound_params else "")
                    if len(desc_cols) == 0:
                        desc_cols = []
                send_msg(c, b"C", b"INSERT 0 1\0")
        elif tag == b"S":
            send_msg(c, b"Z", b"I")
        else:
            error(c, "08P01", "unexpected message")


s = socket.socket()
s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", port))
s.listen(8)
print("ready", flush=True)

def serve(c, cert_, key_):
    try:
        handle_conn(c, cert_, key_)
    except Exception as e:
        try:
            error(c, "XX000", "fake server error: " + str(e))
        except Exception:
            pass
    try:
        c.close()
    except Exception:
        pass

while True:
    c, _ = s.accept()
    threading.Thread(target=serve, args=(c, cert, key), daemon=True).start()
