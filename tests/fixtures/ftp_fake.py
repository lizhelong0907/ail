#!/usr/bin/env python3
"""Minimal passive-mode FTP server for tests: in-memory filesystem, user alice / pw."""
import socket, sys, threading

port = int(sys.argv[1])
FILES = {"/readme.txt": b"hello ftp\n", "/dir/a.txt": b"alpha\n"}
DIRS = {"/", "/dir"}
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", port)); s.listen(8)
print("ready", flush=True)

def listing(path):
    p = path.rstrip("/") or "/"
    prefix = "/" if p == "/" else p + "/"
    out = []
    for d in sorted(DIRS):
        if d != "/" and d.startswith(prefix) and "/" not in d[len(prefix):]:
            name = d[len(prefix):]
            out.append("drwxr-xr-x 1 user group 0 Jan 01 00:00 %s" % name)
    for fp in sorted(FILES):
        if fp.startswith(prefix) and "/" not in fp[len(prefix):]:
            name = fp[len(prefix):]
            out.append("-rw-r--r-- 1 user group %d Jan 01 00:00 %s" % (len(FILES[fp]), name))
    return out

while True:
    c, _ = s.accept()
    try:
        f = c.makefile("rb")
        def send(t): c.sendall((t + "\r\n").encode())
        send("220 fake FTP ready")
        authed = False; user = None; cwd = "/"; pasv = None
        rnfr = None
        while True:
            line = f.readline()
            if not line: break
            t = line.rstrip(b"\r\n").decode("utf-8", "replace")
            parts = t.split(" ", 1)
            cmd = parts[0].upper()
            arg = parts[1] if len(parts) > 1 else ""
            if cmd == "USER":
                user = arg; send("331 password required")
            elif cmd == "PASS":
                if user == "alice" and arg == "pw":
                    authed = True; send("230 logged in")
                else:
                    send("530 login incorrect")
            elif cmd == "QUIT":
                send("221 bye"); break
            elif not authed:
                send("530 not logged in")
            elif cmd == "SYST":
                send("215 UNIX Type: L8")
            elif cmd == "TYPE":
                send("200 type set")
            elif cmd == "NOOP":
                send("200 ok")
            elif cmd == "PWD":
                send('257 "%s" is current directory' % cwd)
            elif cmd == "CWD":
                np = arg if arg.startswith("/") else (cwd.rstrip("/") + "/" + arg)
                if np in DIRS: cwd = np; send("250 ok")
                else: send("550 no such directory")
            elif cmd == "CDUP":
                cwd = "/" if cwd == "/" else cwd.rsplit("/", 1)[0] or "/"
                send("250 ok")
            elif cmd == "MKD":
                np = arg if arg.startswith("/") else (cwd.rstrip("/") + "/" + arg)
                DIRS.add(np); send('257 "%s" created' % np)
            elif cmd == "RMD":
                np = arg if arg.startswith("/") else (cwd.rstrip("/") + "/" + arg)
                if np in DIRS and np != "/": DIRS.remove(np); send("250 removed")
                else: send("550 no such directory")
            elif cmd == "SIZE":
                np = arg if arg.startswith("/") else (cwd.rstrip("/") + "/" + arg)
                if np in FILES: send("213 %d" % len(FILES[np]))
                else: send("550 no such file")
            elif cmd == "MDTM":
                send("213 20260101000000")
            elif cmd == "DELE":
                np = arg if arg.startswith("/") else (cwd.rstrip("/") + "/" + arg)
                if np in FILES: del FILES[np]; send("250 deleted")
                else: send("550 no such file")
            elif cmd == "RNFR":
                rnfr = arg if arg.startswith("/") else (cwd.rstrip("/") + "/" + arg)
                send("350 ready for RNTO")
            elif cmd == "RNTO":
                np = arg if arg.startswith("/") else (cwd.rstrip("/") + "/" + arg)
                if rnfr in FILES:
                    FILES[np] = FILES.pop(rnfr); send("250 renamed")
                else:
                    send("550 no such file")
                rnfr = None
            elif cmd == "PASV":
                if pasv: 
                    try: pasv.close()
                    except Exception: pass
                pasv = socket.socket(); pasv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                pasv.bind(("127.0.0.1", 0)); pasv.listen(1)
                dp = pasv.getsockname()[1]
                send("227 Entering Passive Mode (127,0,0,1,%d,%d)" % (dp // 256, dp % 256))
            elif cmd in ("LIST", "NLST", "RETR", "STOR"):
                if not pasv:
                    send("425 use PASV first"); continue
                pasv.settimeout(5)
                dc, _ = pasv.accept()
                np = arg if arg.startswith("/") else (cwd.rstrip("/") + "/" + arg)
                if cmd in ("LIST", "NLST"):
                    send("150 opening data connection")
                    lines = listing(arg if arg.startswith("/") else (cwd if arg == "" else np))
                    if cmd == "NLST":
                        lines = [l.split()[-1] for l in lines]
                    for l in lines:
                        dc.sendall((l + "\r\n").encode())
                    dc.close(); send("226 transfer complete")
                elif cmd == "RETR":
                    if np not in FILES:
                        dc.close(); send("550 no such file")
                    else:
                        send("150 opening data connection")
                        dc.sendall(FILES[np]); dc.close(); send("226 transfer complete")
                elif cmd == "STOR":
                    send("150 ok to send data")
                    data = b""
                    while True:
                        chunk = dc.recv(65536)
                        if not chunk: break
                        data += chunk
                    FILES[np] = data; dc.close(); send("226 transfer complete")
                try: pasv.close()
                except Exception: pass
                pasv = None
            else:
                send("502 not implemented")
        try: f.close()
        except Exception: pass
        try: c.close()
        except Exception: pass
    except Exception as e:
        print("ftp fake error:", e, file=sys.stderr)
