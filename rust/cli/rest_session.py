#!/usr/bin/env python3
# Runs `olaf rest` servers and talks HTTP to them in a fresh, private
# sandbox, so one recorded case covers a server's answers, its log and the
# clients. Used to record cases from upstream's Zig build and to replay
# them against the Rust port (rust/cli/tests/rest_cases.rs).
#
#   python3 rust/cli/rest_session.py <olaf binary> <step> [-- <step>]...
#
# The working folder, /tmp/olaf-rest-session, holds the clips of
# rust/fixtures and rust/fixtures/cli; HOME and TMPDIR are private. Steps:
#   config=<name> ...      use rust/rest-cases/configs/<name>.json from now on
#   serve=<port> [sorted] <args>
#                          start `olaf <args>` in the background and wait
#                          until <port> accepts connections; "sorted"
#                          sorts its log (instances that log concurrently)
#   req=<port> <METHOD> <target> [<file>|-]
#                          send one request (the file as the body, with a
#                          content-length) and print the response
#   raw=<port> <text>      send <text> (\r \n \xNN escapes, {file:name}
#                          for a file's bytes) and print what comes back
#                          until the server closes the connection
#   form=<port> <target> <file> [<field>]
#                          POST <file> as multipart/form-data (field
#                          "audio" unless given)
#   wav=<port> <target> <raw> <seconds> [<header: value>]...
#                          POST <seconds> of a 16 kHz f32 .raw file as a
#                          mono PCM16 WAV (content-type audio/wav)
#   tls=<port> <backend port> <cert>
#                          terminate TLS on <port> with certificate <cert>
#                          and pass the plain bytes on to <backend port>
#   trust=<ca> ...         from now on, run olaf in a private mount
#                          namespace (unshare) in which the system CA
#                          bundle, /etc/ssl/certs/ca-certificates.crt, is
#                          authority <ca>
# The certificates are made afresh (openssl) for each session: authorities
# "ca" and "other"; "server" (127.0.0.1 and localhost) and "wronghost"
# (example.org) signed by ca; "untrusted" signed by other.
#   stop                   stop the servers, printing their logs
#   <args>                 run `olaf <args>`, like cli_session.sh
# Servers still running at the end are stopped and their logs printed.
# Paths into the sandbox are printed as /WORK. Long base64 strings and
# large bodies are printed as their size and SHA-256; a results page as
# the JSON data it carries.
import os
import hashlib
import re
import struct
import shutil
import signal
import socket
import subprocess
import ssl
import sys
import threading
import time

WORK = "/tmp/olaf-rest-session"
here = os.path.dirname(os.path.abspath(__file__))
rust = os.path.dirname(here)
binary = os.path.abspath(sys.argv[1])
servers = []
trusted = []
CA_BUNDLE = "/etc/ssl/certs/ca-certificates.crt"


def command(args):
    """`olaf <args>`, inside a namespace with the trusted CA bundle."""
    if not trusted:
        return [binary] + args
    return ["unshare", "-rm", "sh", "-c", 'mount --bind "$0" "$1" && shift && exec "$@"',
            trusted[-1], CA_BUNDLE, binary] + args


def env():
    return {
        "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
        "HOME": f"{WORK}/home",
        "TMPDIR": f"{WORK}/tmp",
        "OLAF_APE_PATH": f"{WORK}/launcher",
    }


def norm(data):
    return data.decode("utf-8", "replace").replace(WORK, "/WORK")


def out(text):
    sys.stdout.write(text)
    sys.stdout.flush()


def wait_for(port, proc):
    deadline = time.time() + 30
    while time.time() < deadline:
        if proc.poll() is not None:
            return False
        try:
            socket.create_connection(("127.0.0.1", port), timeout=1).close()
            return True
        except OSError:
            time.sleep(0.05)
    return False


def serve(port, args):
    sort = args[:1] == ["sorted"]
    if sort:
        args = args[1:]
    out(f"$ olaf {' '.join(args)} &\n")
    log = open(f"{WORK}/server{len(servers)}.log", "wb")
    proc = subprocess.Popen(command(args), cwd=f"{WORK}/cwd", env=env(),
                            stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT)
    servers.append((args, proc, log, sort))
    if not wait_for(port, proc):
        out(f"[not listening on {port}]\n")
        stop()


def stop():
    for args, proc, log, _ in servers:
        if proc.poll() is None:
            proc.send_signal(signal.SIGTERM)
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait()
        log.close()
    for i, (args, proc, log, sort) in enumerate(servers):
        out(f"--- log of olaf {' '.join(args)}{' (sorted)' if sort else ''}\n")
        with open(f"{WORK}/server{i}.log", "rb") as f:
            text = norm(f.read())
        if sort:
            # Ignore the times, which would order lines by speed.
            text = "".join(sorted(text.splitlines(keepends=True),
                                  key=lambda l: re.sub(r" in \d+ ms", " in ms", l)))
        out(text)
    servers.clear()


def unescape(text):
    def file_bytes(m):
        with open(f"{WORK}/cwd/{m.group(1)}", "rb") as f:
            return f.read()
    parts = re.split(rb"(\{file:[^}]+\})", text.encode())
    data = b""
    for p in parts:
        m = re.fullmatch(rb"\{file:([^}]+)\}", p)
        if m:
            data += file_bytes(type("M", (), {"group": lambda self, i: m.group(i).decode()})())
        else:
            data += p.decode().encode("latin-1", "backslashreplace").decode("unicode_escape").encode("latin-1")
    return data


def digest(data):
    return f"{len(data)} bytes, sha256 {hashlib.sha256(data).hexdigest()[:16]}"


DATA_START = b'<script id="olaf-data" type="application/json">'


def show_body(body):
    if DATA_START in body:
        at = body.index(DATA_START) + len(DATA_START)
        end = body.index(b"</script>", at)
        out(f"[results page, template {digest(body[:at] + body[end:])}]\n")
        body = body[at:end] + b"\n"
    elif len(body) > 4096 and b'"' not in body[:1]:
        if not body.lstrip().startswith((b"{", b"[")):
            out(f"[{digest(body)}]\n")
            return
    text = re.sub(rb'"([A-Za-z0-9+/=]{200,})"',
                  lambda m: f'"<base64 {digest(m.group(1))}>"'.encode(), body)
    out(norm(text))
    if text and not text.endswith(b"\n"):
        out("\n")


def show_response(data):
    """The response with its content-length checked against the body."""
    head, sep, body = data.partition(b"\r\n\r\n")
    if not sep:
        out(norm(data) + "\n[incomplete response]\n")
        return
    lines = head.split(b"\r\n")
    length = None
    for line in lines:
        name, _, value = line.partition(b":")
        if name.lower() == b"content-length":
            length = int(value.strip())
    for line in lines:
        name, _, value = line.partition(b":")
        if name.lower() == b"content-length" and length == len(body):
            out("content-length: <body>\n")
        else:
            out(norm(line) + "\n")
    out("\n")
    show_body(body)


def exchange(port, payload, until_close):
    s = socket.create_connection(("127.0.0.1", port), timeout=60)
    try:
        s.sendall(payload)
    except OSError as e:
        out(f"[send failed: {e.__class__.__name__}]\n")
    data = b""
    try:
        if not until_close:
            s.shutdown(socket.SHUT_WR)
        while True:
            chunk = s.recv(65536)
            if not chunk:
                break
            data += chunk
    except OSError as e:
        out(f"[receive failed: {e.__class__.__name__}]\n")
    s.close()
    # Let the server write its log line before the next step.
    time.sleep(0.05)
    return data


def request(port, method, target, body_file=None):
    out(f"> {method} {target}{' < ' + body_file if body_file else ''}\n")
    body = b""
    if body_file and body_file != "-":
        with open(f"{WORK}/cwd/{body_file}", "rb") as f:
            body = f.read()
    head = f"{method} {target} HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\nconnection: close\r\n"
    if body_file:
        head += f"content-length: {len(body)}\r\n"
    data = exchange(port, head.encode() + b"\r\n" + body, False)
    show_response(data)


def post(port, target, content_type, body, headers=()):
    head = (f"POST {target} HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\nconnection: close\r\n"
            f"content-type: {content_type}\r\ncontent-length: {len(body)}\r\n")
    for h in headers:
        head += h + "\r\n"
    show_response(exchange(port, head.encode() + b"\r\n" + body, False))


def form(port, target, name, field="audio"):
    out(f"> form {target} {field}={name}\n")
    with open(f"{WORK}/cwd/{name}", "rb") as f:
        data = f.read()
    boundary = "----olafsession7MA4YWxk"
    body = (f"--{boundary}\r\ncontent-disposition: form-data; name=\"note\"\r\n\r\nhi\r\n"
            f"--{boundary}\r\ncontent-disposition: form-data; name=\"{field}\"; filename=\"{name}\"\r\n"
            f"content-type: application/octet-stream\r\n\r\n").encode() + data + f"\r\n--{boundary}--\r\n".encode()
    post(port, target, f"multipart/form-data; boundary={boundary}", body)


def wav(port, target, raw_name, seconds, *headers):
    out(f"> wav {target} {raw_name} {seconds}s {' '.join(headers)}\n")
    with open(f"{WORK}/cwd/{raw_name}", "rb") as f:
        raw_bytes = f.read()
    n = min(len(raw_bytes) // 4, int(float(seconds) * 16000))
    samples = struct.unpack(f"<{n}f", raw_bytes[:n * 4])
    pcm = struct.pack(f"<{n}h", *(max(-32768, min(32767, int(x * 32767))) for x in samples))
    header = (b"RIFF" + struct.pack("<I", 36 + len(pcm)) + b"WAVEfmt " +
              struct.pack("<IHHIIHH", 16, 1, 1, 16000, 32000, 2, 16) + b"data" + struct.pack("<I", len(pcm)))
    post(port, target, "audio/wav", header + pcm, headers)


def raw(port, text):
    out(f"> raw {text}\n")
    data = exchange(port, unescape(text), True)
    responses = data.split(b"HTTP/1.1 ")
    if responses[0]:
        out(norm(responses[0]) + "\n")
    for r in responses[1:]:
        show_response(b"HTTP/1.1 " + r)


def run(args):
    out(f"$ olaf {' '.join(args)}\n")
    p = subprocess.run(command(args), cwd=f"{WORK}/cwd", env=env(),
                       stdin=subprocess.DEVNULL, capture_output=True, timeout=120)
    out(norm(p.stdout))
    sys.stderr.write(norm(p.stderr))
    sys.stderr.flush()
    out(f"[exit {p.returncode}]\n")


def pipe(src, dst):
    try:
        while True:
            data = src.recv(65536)
            if not data:
                break
            dst.sendall(data)
    except OSError:
        pass
    for s in (src, dst):
        try:
            s.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass


def tls_connection(context, conn, backend):
    try:
        conn = context.wrap_socket(conn, server_side=True)
        plain = socket.create_connection(("127.0.0.1", backend), timeout=60)
    except (OSError, ssl.SSLError):
        conn.close()
        return
    threading.Thread(target=pipe, args=(plain, conn), daemon=True).start()
    pipe(conn, plain)


def make_certificates():
    folder = f"{WORK}/tls"
    if os.path.isdir(folder):
        return folder
    os.makedirs(folder)

    def openssl(*args):
        subprocess.run(["openssl", *args], cwd=folder, check=True, capture_output=True)
    key = ["-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes"]
    for ca, name in (("ca", "olaf test CA"), ("other", "untrusted test CA")):
        openssl("req", "-x509", *key, "-keyout", f"{ca}.key", "-out", f"{ca}.crt", "-days", "3650",
                "-subj", f"/CN={name}", "-addext", "basicConstraints=critical,CA:TRUE",
                "-addext", "keyUsage=critical,keyCertSign,cRLSign")
    for leaf, ca, names in (("server", "ca", "IP:127.0.0.1,DNS:localhost"),
                            ("wronghost", "ca", "DNS:example.org"),
                            ("untrusted", "other", "IP:127.0.0.1,DNS:localhost")):
        openssl("req", *key, "-keyout", f"{leaf}.key", "-out", f"{leaf}.csr", "-subj", "/CN=olaf test server")
        with open(f"{folder}/{leaf}.ext", "w") as f:
            f.write(f"subjectAltName={names}\nbasicConstraints=CA:FALSE\n"
                    "keyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\n")
        openssl("x509", "-req", "-in", f"{leaf}.csr", "-CA", f"{ca}.crt", "-CAkey", f"{ca}.key",
                "-CAcreateserial", "-out", f"{leaf}.crt", "-days", "3650", "-extfile", f"{leaf}.ext")
    return folder


def tls(port, backend, cert):
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    folder = make_certificates()
    context.load_cert_chain(f"{folder}/{cert}.crt", f"{folder}/{cert}.key")
    listener = socket.socket()
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listener.bind(("127.0.0.1", int(port)))
    listener.listen(16)

    def accept():
        while True:
            conn, _ = listener.accept()
            threading.Thread(target=tls_connection, args=(context, conn, int(backend)),
                             daemon=True).start()
    threading.Thread(target=accept, daemon=True).start()
    out(f"[tls on {port} -> {backend}, {cert}]\n")


def step(words):
    while words and words[0].startswith(("config=", "trust=")):
        if words[0].startswith("trust="):
            trusted.append(f"{make_certificates()}/{words[0][6:]}.crt")
        else:
            os.makedirs(f"{WORK}/home/.olaf", exist_ok=True)
            shutil.copy(f"{rust}/rest-cases/configs/{words[0][7:]}.json",
                        f"{WORK}/home/.olaf/olaf_config.json")
        words = words[1:]
    if not words:
        return
    first = words[0]
    if first.startswith("serve="):
        serve(int(first[6:]), words[1:])
    elif first.startswith("req="):
        request(int(first[4:]), *words[1:])
    elif first.startswith("raw="):
        raw(int(first[4:]), words[1])
    elif first.startswith("form="):
        form(int(first[5:]), *words[1:])
    elif first.startswith("wav="):
        wav(int(first[4:]), *words[1:])
    elif first.startswith("tls="):
        tls(first[4:], *words[1:])
    elif first == "stop":
        stop()
    else:
        run(words)


def main():
    shutil.rmtree(WORK, ignore_errors=True)
    for d in ("home", "tmp", "cwd"):
        os.makedirs(f"{WORK}/{d}")
    open(f"{WORK}/launcher", "w").close()
    for folder in (f"{rust}/fixtures", f"{rust}/fixtures/cli"):
        for name in os.listdir(folder):
            path = os.path.join(folder, name)
            if os.path.isfile(path) and (folder.endswith("cli") or name.endswith(".ogg")):
                shutil.copy(path, f"{WORK}/cwd/")
    try:
        words = []
        for a in sys.argv[2:]:
            if a == "--":
                step(words)
                words = []
            else:
                words.append(a)
        step(words)
        stop()
    finally:
        for _, proc, _, _ in servers:
            proc.kill()
        shutil.rmtree(WORK, ignore_errors=True)


main()
