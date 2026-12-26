#!/usr/bin/env python3
"""Legacy TLS 1.0/1.1 client fixture used to test AIL legacy TLS servers.
Usage: legacy_tls_client.py <port> <tls10|tls11> [client_cert.pem client_key.pem]
Sends 'ping\\n', expects a reply starting with 'PONG', prints JSON and exits 0 on success."""
import json, socket, ssl, sys, warnings
warnings.filterwarnings("ignore")
port = int(sys.argv[1]); ver = sys.argv[2]
v = ssl.TLSVersion.TLSv1 if ver == "tls10" else ssl.TLSVersion.TLSv1_1
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
ctx.minimum_version = v; ctx.maximum_version = v
ctx.set_ciphers("DEFAULT:@SECLEVEL=0")
ctx.check_hostname = False; ctx.verify_mode = ssl.CERT_NONE
if len(sys.argv) > 4:
    ctx.load_cert_chain(sys.argv[3], sys.argv[4])
s = ctx.wrap_socket(socket.create_connection(("127.0.0.1", port), timeout=8), server_hostname="localhost")
s.sendall(b"ping\n")
data = b""
while b"\n" not in data:
    d = s.recv(4096)
    if not d: break
    data += d
version = s.version(); cipher = s.cipher()[0]
s.close()
reply = data.decode("utf-8", "replace").strip()
print(json.dumps({"version": version, "cipher": cipher, "reply": reply}))
sys.exit(0 if reply.startswith("PONG") else 2)
