#!/usr/bin/env python3
"""Tiny HTTPS test server for the native TLS tests (test fixture only)."""
import http.server, ssl, sys, gzip, zlib

PORT = int(sys.argv[1]); CERT = sys.argv[2]; KEY = sys.argv[3]

class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a):
        pass
    def _send(self, status, body, ctype="application/octet-stream", extra=None):
        self.send_response(status)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        if extra:
            for k, v in extra.items():
                self.send_header(k, v)
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)
    def do_GET(self):
        if self.path == "/hello":
            self._send(200, b"hello tls", "text/plain")
        elif self.path == "/bin":
            self._send(200, bytes([0, 1, 2, 255]))
        elif self.path == "/redirect":
            self._send(302, b"", "text/plain", {"Location": "/hello"})
        elif self.path == "/gzip":
            self._send(200, gzip.compress(b"hello gzip response " * 10), "text/plain", {"Content-Encoding": "gzip"})
        elif self.path == "/deflate":
            self._send(200, zlib.compress(b"hello deflate response " * 10), "text/plain", {"Content-Encoding": "deflate"})
        elif self.path == "/chunked":
            self.send_response(200)
            self.send_header("Content-Type", "text/plain")
            self.send_header("Transfer-Encoding", "chunked")
            self.end_headers()
            self.wfile.write(b"3\r\nabc\r\n")
            self.wfile.flush()
            self.wfile.write(b"3;x=y\r\ndef\r\n0\r\n\r\n")
            self.wfile.flush()
        else:
            self._send(404, b"nf", "text/plain")
    def do_POST(self):
        n = int(self.headers.get("Content-Length", "0"))
        body = self.rfile.read(n)
        self._send(200, body, "application/octet-stream", {"X-Method": self.command})
    do_PUT = do_POST

srv = http.server.ThreadingHTTPServer(("127.0.0.1", PORT), H)
MODE = sys.argv[4] if len(sys.argv) > 4 else ""
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(CERT, KEY)
if MODE.startswith("tls12"):
    ctx.minimum_version = ssl.TLSVersion.TLSv1_2
    ctx.maximum_version = ssl.TLSVersion.TLSv1_2
if MODE == "tls12-p256":
    ctx.set_ecdh_curve("prime256v1")
if MODE == "tls12-aes256":
    ctx.set_ciphers("ECDHE-RSA-AES256-GCM-SHA384:ECDHE-ECDSA-AES256-GCM-SHA384")
if MODE == "chacha12":
    ctx.minimum_version = ssl.TLSVersion.TLSv1_2
    ctx.maximum_version = ssl.TLSVersion.TLSv1_2
    ctx.set_ciphers("ECDHE-RSA-CHACHA20-POLY1305:ECDHE-ECDSA-CHACHA20-POLY1305")
srv.socket = ctx.wrap_socket(srv.socket, server_side=True)
srv.serve_forever()
