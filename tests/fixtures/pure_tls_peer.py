#!/usr/bin/env python3
"""OpenSSL-backed TLS peer used to prove AIL's pure-Rust TLS 1.3 interoperates.
modes:
  server port cert key                  -> one HTTP/1.1 request, body "hello <suite>"
  server_mtls port cert key ca          -> requires a client cert, body "hello <suite> peer=<cn>"
  client host port ca [cert key]        -> AIL-server check: prints the response body
"""
import socket, ssl, sys

mode = sys.argv[1]

if mode in ("server", "server_mtls"):
    port = int(sys.argv[2]); cert = sys.argv[3]; key = sys.argv[4]
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(cert, key)
    if "tls12" in sys.argv:
        ctx.minimum_version = ssl.TLSVersion.TLSv1_2
        ctx.maximum_version = ssl.TLSVersion.TLSv1_2
    if mode == "server_mtls":
        ctx.verify_mode = ssl.CERT_REQUIRED
        ctx.load_verify_locations(sys.argv[5])
    ctx.set_alpn_protocols(["http/1.1"])
    s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.bind(("127.0.0.1", port)); s.listen(5)
    while True:
        try:
            c, _ = s.accept()
        except Exception:
            break
        try:
            sc = ctx.wrap_socket(c, server_side=True)
            data = b""
            while b"\r\n\r\n" not in data:
                chunk = sc.recv(4096)
                if not chunk: break
                data += chunk
            body = "hello " + sc.cipher()[0]
            if mode == "server_mtls":
                peer = sc.getpeercert() or {}
                cn = ""
                for rdn in peer.get("subject", ()):
                    for k, v in rdn:
                        if k == "commonName": cn = v
                body += " peer=" + cn
            b = body.encode()
            sc.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: %d\r\nConnection: close\r\n\r\n" % len(b) + b)
            sc.close(); c.close()
        except Exception as e:
            print("peer server error:", e, file=sys.stderr)
            try: c.close()
            except Exception: pass
    s.close()
elif mode == "client":
    host = sys.argv[2]; port = int(sys.argv[3]); ca = sys.argv[4]
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ctx.load_verify_locations(ca)
    if "tls12" in sys.argv:
        ctx.minimum_version = ssl.TLSVersion.TLSv1_2
        ctx.maximum_version = ssl.TLSVersion.TLSv1_2
    if len(sys.argv) > 6:
        ctx.load_cert_chain(sys.argv[5], sys.argv[6])
    ctx.set_alpn_protocols(["http/1.1"])
    try:
        s = socket.create_connection(("127.0.0.1", port), timeout=5)
        sc = ctx.wrap_socket(s, server_hostname=host)
        sc.sendall(b"GET /x HTTP/1.1\r\nHost: " + host.encode() + b"\r\nConnection: close\r\n\r\n")
        data = b""
        while True:
            ch = sc.recv(4096)
            if not ch: break
            data += ch
        sc.close()
        body = data.split(b"\r\n\r\n", 1)[1].decode()
        print(body)
    except Exception as e:
        print("peer client error:", e, file=sys.stderr)
        sys.exit(2)
