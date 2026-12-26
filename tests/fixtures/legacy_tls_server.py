#!/usr/bin/env python3
"""Legacy TLS 1.0/1.1 echo server fixture (OpenSSL 3 needs SECLEVEL=0 for these suites).
Usage: legacy_tls_server.py <port> <tls10|tls11> <cert.pem> <key.pem> <connections> [client_ca.pem]
Prints 'ready <version>' then echoes each newline-terminated message as 'ECHO:<msg>'."""
import socket, ssl, sys, warnings
warnings.filterwarnings("ignore")
port = int(sys.argv[1]); ver = sys.argv[2]; cert = sys.argv[3]; key = sys.argv[4]
want = int(sys.argv[5]); client_ca = sys.argv[6] if len(sys.argv) > 6 else None
v = ssl.TLSVersion.TLSv1 if ver == "tls10" else ssl.TLSVersion.TLSv1_1
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.minimum_version = v; ctx.maximum_version = v
ctx.set_ciphers("DEFAULT:@SECLEVEL=0")
ctx.load_cert_chain(cert, key)
if client_ca:
    ctx.load_verify_locations(client_ca); ctx.verify_mode = ssl.CERT_REQUIRED
ls = socket.socket(); ls.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
ls.bind(("127.0.0.1", port)); ls.listen(8)
print("ready", ver, flush=True)
handled = 0; errors = 0
while handled < want:
    c, _ = ls.accept()
    try:
        s = ctx.wrap_socket(c, server_side=True)
        data = b""
        while b"\n" not in data:
            d = s.recv(4096)
            if not d: break
            data += d
        s.sendall(b"ECHO:" + data)
        s.close(); handled += 1
    except Exception:
        errors += 1
        try: c.close()
        except Exception: pass
print("handled", handled, "errors", errors, flush=True)
