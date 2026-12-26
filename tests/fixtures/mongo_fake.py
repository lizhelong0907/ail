#!/usr/bin/env python3
"""Tiny MongoDB wire-protocol fixture: OP_MSG + BSON + SCRAM-SHA-256 + in-memory CRUD/aggregate.
Usage: python3 mongo_fake.py PORT [auth]
"""
import base64, hashlib, hmac, os, socket, struct, sys, threading, time

PORT = int(sys.argv[1])
AUTH = len(sys.argv) > 2 and sys.argv[2] == "auth"
USERS = {"ail": "ailpw"}

class Oid(bytes): pass
class Date(int): pass
class Binary(bytes): pass
class Int64(int): pass
class Timestamp:
    def __init__(self, t, i): self.t, self.i = t, i

def enc_doc(d):
    body = b"".join(enc_elem(k, v) for k, v in d.items())
    return struct.pack("<i", len(body) + 5) + body + b"\x00"

def enc_elem(k, v):
    k = k.encode() + b"\x00"
    if isinstance(v, bool): return b"\x08" + k + (b"\x01" if v else b"\x00")
    if v is None: return b"\x0a" + k
    if isinstance(v, Oid): return b"\x07" + k + bytes(v)
    if isinstance(v, Binary): return b"\x05" + k + struct.pack("<iB", len(v), 0) + bytes(v)
    if isinstance(v, Date): return b"\x09" + k + struct.pack("<q", int(v))
    if isinstance(v, Timestamp): return b"\x11" + k + struct.pack("<II", v.i, v.t)
    if isinstance(v, Int64): return b"\x12" + k + struct.pack("<q", int(v))
    if isinstance(v, float): return b"\x01" + k + struct.pack("<d", v)
    if isinstance(v, int):
        if -2**31 <= v < 2**31: return b"\x10" + k + struct.pack("<i", v)
        return b"\x12" + k + struct.pack("<q", v)
    if isinstance(v, str):
        b = v.encode(); return b"\x02" + k + struct.pack("<i", len(b) + 1) + b + b"\x00"
    if isinstance(v, dict): return b"\x03" + k + enc_doc(v)
    if isinstance(v, (list, tuple)): return b"\x04" + k + enc_doc({str(i): x for i, x in enumerate(v)})
    if isinstance(v, bytes): return b"\x05" + k + struct.pack("<iB", len(v), 0) + v
    raise TypeError(f"cannot encode {type(v)}")

def dec_doc(b, off):
    n = struct.unpack_from("<i", b, off)[0]
    end = off + n - 1
    off += 4
    out = {}
    while off < end:
        t = b[off]; off += 1
        z = b.index(b"\x00", off)
        k = b[off:z].decode(); off = z + 1
        v, off = dec_val(t, b, off)
        out[k] = v
    return out, off + 1

def dec_val(t, b, off):
    if t == 1: return struct.unpack_from("<d", b, off)[0], off + 8
    if t == 2:
        n = struct.unpack_from("<i", b, off)[0]; off += 4
        return b[off:off + n - 1].decode(), off + n
    if t == 3: return dec_doc(b, off)
    if t == 4:
        d, off = dec_doc(b, off); return [d[str(i)] for i in range(len(d))], off
    if t == 5:
        n, sub = struct.unpack_from("<iB", b, off); off += 5
        data = b[off:off + n]; off += n
        return (Binary(data) if sub == 0 else {"$bin": data, "$sub": sub}), off
    if t == 7: return Oid(b[off:off + 12]), off + 12
    if t == 8: return b[off] == 1, off + 1
    if t == 9: return Date(struct.unpack_from("<q", b, off)[0]), off + 8
    if t == 10: return None, off
    if t == 11:
        z = b.index(b"\x00", off); pat = b[off:z].decode(); off = z + 1
        z = b.index(b"\x00", off); opt = b[off:z].decode(); off = z + 1
        return {"$regex": pat, "$options": opt}, off
    if t == 16: return struct.unpack_from("<i", b, off)[0], off + 4
    if t == 17:
        inc, ts = struct.unpack_from("<II", b, off); return Timestamp(ts, inc), off + 8
    if t == 18: return Int64(struct.unpack_from("<q", b, off)[0]), off + 8
    if t == 19: return {"$dec": b[off:off + 16].hex()}, off + 16
    raise ValueError(f"unknown BSON type {t}")

COLLS = {}
CURSORS = {}
NEXT_CURSOR = [1000]
LOCK = threading.RLock()

def get_path(doc, key):
    cur = doc
    for part in key.split("."):
        if isinstance(cur, dict) and part in cur: cur = cur[part]
        elif isinstance(cur, list) and part.isdigit() and int(part) < len(cur): cur = cur[int(part)]
        else: return None
    return cur

def match_doc(doc, f):
    if not isinstance(f, dict): return True
    for k, v in f.items():
        if k == "$and": 
            if not all(match_doc(doc, x) for x in v): return False
            continue
        if k == "$or":
            if not any(match_doc(doc, x) for x in v): return False
            continue
        cur = get_path(doc, k)
        if isinstance(v, dict) and any(kk.startswith("$") for kk in v):
            for op, ov in v.items():
                if op == "$eq" and cur != ov: return False
                if op == "$ne" and cur == ov: return False
                if op == "$gt" and not (cur is not None and cur > ov): return False
                if op == "$gte" and not (cur is not None and cur >= ov): return False
                if op == "$lt" and not (cur is not None and cur < ov): return False
                if op == "$lte" and not (cur is not None and cur <= ov): return False
                if op == "$in" and cur not in ov: return False
                if op == "$nin" and cur in ov: return False
                if op == "$exists" and (cur is not None) != bool(ov): return False
        else:
            if cur != v: return False
    return True

def sort_docs(docs, sort):
    if not isinstance(sort, dict): return docs
    out = list(docs)
    for field, direction in reversed(list(sort.items())):
        def keyfn(d):
            v = get_path(d, field)
            if v is None: return (1, 0)
            if isinstance(v, (int, float)): return (0, v)
            return (0, str(v))
        out.sort(key=keyfn, reverse=int(direction) < 0)
    return out

def coll_of(db, name):
    return COLLS.setdefault((db, name), [])

def maybe_cursor(db, coll, docs, batch_size, key):
    bs = max(1, int(batch_size))
    first, rest = docs[:bs], docs[bs:]
    if rest:
        with LOCK:
            NEXT_CURSOR[0] += 1
            cid = NEXT_CURSOR[0]
            CURSORS[cid] = (db, coll, rest, bs)
        return {"cursor": {key: first, "id": Int64(cid), "ns": f"{db}.{coll}"}, "ok": 1}
    return {"cursor": {key: first, "id": Int64(0), "ns": f"{db}.{coll}"}, "ok": 1}

def field_ref(doc, expr):
    if isinstance(expr, str) and expr.startswith("$"): return get_path(doc, expr[1:])
    return expr

def run_aggregate(docs, pipeline):
    cur = list(docs)
    for stage in pipeline:
        if not isinstance(stage, dict) or not stage: raise ValueError("bad pipeline stage")
        op, arg = next(iter(stage.items()))
        if op == "$match": cur = [d for d in cur if match_doc(d, arg)]
        elif op == "$sort": cur = sort_docs(cur, arg)
        elif op == "$limit": cur = cur[:int(arg)]
        elif op == "$skip": cur = cur[int(arg):]
        elif op == "$count": cur = [{str(arg): len(cur)}] if cur or True else []
        elif op == "$project":
            out = []
            incl = [k for k, v in arg.items() if v and k != "_id"]
            excl = [k for k, v in arg.items() if not v]
            for d in cur:
                if incl:
                    nd = {}
                    if not ("_id" in arg and not arg["_id"]) and "_id" in d: nd["_id"] = d["_id"]
                    for k in incl:
                        if k in d: nd[k] = d[k]
                else:
                    nd = {k: v for k, v in d.items() if k not in excl}
                out.append(nd)
            cur = out
        elif op == "$group":
            spec = arg
            key_expr = spec.get("_id", None)
            groups = {}
            order = []
            for d in cur:
                kv = field_ref(d, key_expr) if key_expr != "$__all__" else None
                if isinstance(kv, (dict, list)): kv = str(kv)
                if kv not in groups:
                    groups[kv] = []; order.append(kv)
                groups[kv].append(d)
            out = []
            for kv in order:
                gdocs = groups[kv]
                nd = {"_id": kv}
                for fname, acc in spec.items():
                    if fname == "_id": continue
                    aop, aarg = next(iter(acc.items()))
                    vals = [field_ref(d, aarg) for d in gdocs]
                    if aop == "$sum": nd[fname] = sum(v for v in vals if isinstance(v, (int, float)))
                    elif aop == "$avg": nd[fname] = (sum(v for v in vals if v is not None) / len(vals)) if vals else None
                    elif aop == "$min": nd[fname] = min(vals)
                    elif aop == "$max": nd[fname] = max(vals)
                    elif aop == "$push":
                        nd[fname] = []
                        for d in gdocs:
                            v = field_ref(d, aarg)
                            if v is not None: nd[fname].append(v)
                    elif aop == "$first": nd[fname] = vals[0] if vals else None
                    elif aop == "$last": nd[fname] = vals[-1] if vals else None
                out.append(nd)
            cur = out
        else: raise ValueError(f"unsupported stage {op}")
    return cur

def cmd_error(msg, code, code_name):
    return {"ok": 0, "errmsg": msg, "code": code, "codeName": code_name}

def handle_command(doc, conn):
    name = next(iter(doc.keys()))
    db = doc.get("$db", "admin")
    if name in ("hello", "isMaster", "ismaster"):
        return {"isWritablePrimary": True, "maxBsonObjectSize": 16777216, "maxMessageSizeBytes": 48000000,
                "maxWriteBatchSize": 100000, "localTime": Date(int(time.time() * 1000)), "minWireVersion": 0,
                "maxWireVersion": 17, "readOnly": False, "ok": 1, "helloOk": True, "connectionId": conn["id"]}
    if name == "ping": return {"ok": 1}
    if name == "buildInfo": return {"version": "7.0.0-ail2-fake", "versionArray": [7, 0, 0, 0], "ok": 1}
    if name == "endSessions": return {"ok": 1}
    if name == "saslStart":
        payload = bytes(doc["payload"]) if isinstance(doc.get("payload"), (bytes, bytearray)) else b""
        if not payload.startswith(b"n,,"): return cmd_error("bad SCRAM client-first", 18, "AuthenticationFailed")
        bare = payload[3:].decode()
        attrs = dict(p.split("=", 1) for p in bare.split(",") if "=" in p)
        user = attrs.get("n", "")
        if user not in USERS: return cmd_error("Authentication failed.", 18, "AuthenticationFailed")
        nonce = attrs.get("r", "") + base64.b64encode(os.urandom(12)).decode()
        salt = os.urandom(16)
        iters = 15000
        server_first = f"r={nonce},s={base64.b64encode(salt).decode()},i={iters}"
        conn["scram"] = {"user": user, "nonce": nonce, "salt": salt, "iters": iters, "bare": bare, "server_first": server_first}
        return {"conversationId": 1, "done": False, "payload": Binary(server_first.encode()), "ok": 1}
    if name == "saslContinue":
        st = conn.get("scram")
        if not st: return cmd_error("No SCRAM exchange in progress", 18, "AuthenticationFailed")
        if st.get("verified"):
            conn["authed"] = True
            return {"conversationId": 1, "done": True, "payload": Binary(b""), "ok": 1}
        cf = bytes(doc.get("payload", b"")).decode()
        attrs = dict(p.split("=", 1) for p in cf.split(",") if "=" in p)
        if attrs.get("r") != st["nonce"]: return cmd_error("SCRAM nonce mismatch", 18, "AuthenticationFailed")
        no_proof = cf.rsplit(",p=", 1)[0]
        auth_msg = (st["bare"] + "," + st["server_first"] + "," + no_proof).encode()
        salted = hashlib.pbkdf2_hmac("sha256", USERS[st["user"]].encode(), st["salt"], st["iters"])
        client_key = hmac.new(salted, b"Client Key", hashlib.sha256).digest()
        stored = hashlib.sha256(client_key).digest()
        client_sig = hmac.new(stored, auth_msg, hashlib.sha256).digest()
        proof = base64.b64encode(bytes(a ^ b for a, b in zip(client_key, client_sig))).decode()
        if not hmac.compare_digest(proof, attrs.get("p", "")):
            return cmd_error("Authentication failed.", 18, "AuthenticationFailed")
        server_key = hmac.new(salted, b"Server Key", hashlib.sha256).digest()
        server_sig = base64.b64encode(hmac.new(server_key, auth_msg, hashlib.sha256).digest()).decode()
        st["verified"] = True
        conn["authed"] = True
        return {"conversationId": 1, "done": True, "payload": Binary(("v=" + server_sig).encode()), "ok": 1}
    if AUTH and not conn.get("authed"):
        return cmd_error("command requires authentication", 13, "Unauthorized")
    with LOCK:
        try:
            if name == "insert":
                coll = doc["insert"]
                docs = doc.get("documents", [])
                cl = coll_of(db, coll)
                n = 0; errs = []
                for i, d in enumerate(docs):
                    d = dict(d)
                    if "_id" not in d: d["_id"] = Oid(os.urandom(12))
                    if any(x.get("_id") == d["_id"] for x in cl):
                        errs.append({"index": i, "code": 11000, "errmsg": f"E11000 duplicate key error collection: {db}.{coll} _id_: {d['_id']!r}"})
                        if doc.get("ordered", True): break
                        continue
                    cl.append(d); n += 1
                rep = {"n": n, "ok": 1}
                if errs: rep["writeErrors"] = errs
                return rep
            if name == "find":
                coll = doc["find"]
                flt = doc.get("filter", {}) or {}
                docs = [d for d in coll_of(db, coll) if match_doc(d, flt)]
                docs = sort_docs(docs, doc.get("sort"))
                skip = int(doc.get("skip", 0) or 0)
                if skip: docs = docs[skip:]
                lim = doc.get("limit", 0) or 0
                if int(lim) > 0: docs = docs[:int(lim)]
                proj = doc.get("projection")
                if isinstance(proj, dict):
                    incl = [k for k, v in proj.items() if v and k != "_id"]
                    excl = [k for k, v in proj.items() if not v]
                    nd = []
                    for d in docs:
                        if incl:
                            x = {}
                            if not ("_id" in proj and not proj["_id"]) and "_id" in d: x["_id"] = d["_id"]
                            for k in incl:
                                if k in d: x[k] = d[k]
                        else:
                            x = {k: v for k, v in d.items() if k not in excl}
                        nd.append(x)
                    docs = nd
                return maybe_cursor(db, coll, docs, doc.get("batchSize", 101), "firstBatch")
            if name == "getMore":
                cid = int(doc["getMore"])
                ent = CURSORS.get(cid)
                if not ent: return cmd_error(f"cursor id {cid} not found", 43, "CursorNotFound")
                cdb, coll, rest, bs = ent
                batch_size = int(doc.get("batchSize", bs) or bs)
                batch, rest = rest[:max(1, batch_size)], rest[max(1, batch_size):]
                if rest: CURSORS[cid] = (cdb, coll, rest, bs); out_id = cid
                else: del CURSORS[cid]; out_id = 0
                return {"cursor": {"nextBatch": batch, "id": Int64(out_id), "ns": f"{cdb}.{coll}"}, "ok": 1}
            if name == "killCursors":
                killed = []
                for cid in doc.get("cursors", []):
                    c = int(cid)
                    if c in CURSORS: del CURSORS[c]; killed.append(Int64(c))
                return {"cursorsKilled": killed, "cursorsNotFound": [], "cursorsAlive": [], "cursorsUnknown": [], "ok": 1}
            if name == "update":
                coll = doc["update"]
                cl = coll_of(db, coll)
                n = 0; nm = 0; upserted = []
                for up in doc.get("updates", []):
                    q = up.get("q", {}); u = up.get("u", {})
                    multi = bool(up.get("multi", False))
                    targets = [i for i, d in enumerate(cl) if match_doc(d, q)]
                    if not multi: targets = targets[:1]
                    for i in targets:
                        d = cl[i]
                        if any(k.startswith("$") for k in u):
                            for op, fields in u.items():
                                if op == "$set":
                                    for k, v in fields.items(): d[k] = v
                                elif op == "$inc":
                                    for k, v in fields.items(): d[k] = d.get(k, 0) + v
                                elif op == "$unset":
                                    for k in fields: d.pop(k, None)
                                elif op == "$push":
                                    for k, v in fields.items(): d.setdefault(k, []).append(v)
                                else: raise ValueError(f"unsupported update operator {op}")
                        else:
                            newd = dict(u)
                            if "_id" not in newd: newd["_id"] = d.get("_id")
                            cl[i] = newd; d = newd
                        n += 1; nm += 1
                    if not targets and up.get("upsert", False):
                        newd = dict(q)
                        if any(k.startswith("$") for k in u):
                            for op, fields in u.items():
                                if op == "$set":
                                    for k, v in fields.items(): newd[k] = v
                                elif op == "$inc":
                                    for k, v in fields.items(): newd[k] = newd.get(k, 0) + v
                        else: newd = dict(u)
                        if "_id" not in newd: newd["_id"] = Oid(os.urandom(12))
                        cl.append(newd)
                        upserted.append({"index": len(upserted), "_id": newd["_id"]})
                        n += 1
                rep = {"n": n, "nModified": nm, "ok": 1}
                if upserted: rep["upserted"] = upserted
                return rep
            if name == "delete":
                coll = doc["delete"]
                cl = coll_of(db, coll)
                removed = 0
                for dl in doc.get("deletes", []):
                    q = dl.get("q", {}); lim = int(dl.get("limit", 0) or 0)
                    kept = []
                    for d in cl:
                        if (lim == 0 or removed < lim) and match_doc(d, q):
                            removed += 1
                        else: kept.append(d)
                    cl[:] = kept
                return {"n": removed, "ok": 1}
            if name == "count":
                coll = doc["count"]
                q = doc.get("query", {}) or {}
                n = sum(1 for d in coll_of(db, coll) if match_doc(d, q))
                return {"n": n, "ok": 1}
            if name == "aggregate":
                coll = doc["aggregate"]
                docs = run_aggregate(coll_of(db, coll), doc.get("pipeline", []))
                bs = ((doc.get("cursor") or {}).get("batchSize", 101)) or 101
                return maybe_cursor(db, coll, docs, bs, "firstBatch")
            if name == "drop":
                COLLS.pop((db, doc["drop"]), None)
                return {"ok": 1, "ns": f"{db}.{doc['drop']}"}
            if name == "listCollections":
                names = [{"name": c, "type": "collection"} for (ddb, c) in COLLS if ddb == db]
                return {"cursor": {"firstBatch": names, "id": Int64(0), "ns": f"{db}.$cmd.listCollections"}, "ok": 1}
            return cmd_error(f"no such command: '{name}'", 59, "CommandNotFound")
        except Exception as e:
            return cmd_error(f"internal error: {e}", 1, "InternalError")

def serve_conn(sock, cid):
    conn = {"id": cid, "authed": False}
    try:
        while True:
            hdr = b""
            while len(hdr) < 16:
                chunk = sock.recv(16 - len(hdr))
                if not chunk: return
                hdr += chunk
            mlen, rid, rto, op = struct.unpack("<iiii", hdr)
            body = b""
            while len(body) < mlen - 16:
                chunk = sock.recv(mlen - 16 - len(body))
                if not chunk: return
                body += chunk
            flags = struct.unpack_from("<I", body, 0)[0]
            off = 4
            doc = None
            while off < len(body):
                kind = body[off]; off += 1
                if kind == 0:
                    doc, off = dec_doc(body, off)
                elif kind == 1:
                    size = struct.unpack_from("<i", body, off)[0]; stop = off + size; off += 4
                    z = body.index(b"\x00", off); ident = body[off:z].decode(); off = z + 1
                    docs = []
                    while off < stop:
                        d, off = dec_doc(body, off); docs.append(d)
                    if doc is None: doc = {}
                    doc.setdefault(ident, []).extend(docs)
                else:
                    raise ValueError(f"bad section kind {kind}")
            if os.environ.get("MONGO_DEBUG"):
                print("CMD", doc, flush=True, file=sys.stderr)
            rep = handle_command(doc, conn)
            if os.environ.get("MONGO_DEBUG"):
                print("REP", rep, flush=True, file=sys.stderr)
            rbody = struct.pack("<IB", 0, 0) + enc_doc(rep)
            rhdr = struct.pack("<iiii", 16 + len(rbody), 9000 + rid + cid, rid, 2013)
            sock.sendall(rhdr + rbody)
    except Exception as e:
        print(f"mongo_fake conn error: {e}", file=sys.stderr)
    finally:
        try: sock.close()
        except OSError: pass

def main():
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("127.0.0.1", PORT))
    srv.listen(64)
    cid = 0
    while True:
        c, _ = srv.accept()
        cid += 1
        threading.Thread(target=serve_conn, args=(c, cid), daemon=True).start()

if __name__ == "__main__":
    main()
