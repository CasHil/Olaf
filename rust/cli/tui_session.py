#!/usr/bin/env python3
# Runs the terminal UI (`olaf` without arguments) in a pseudo-terminal of a
# fresh, private sandbox, types keys and prints what the program draws.
# Used to record cases from upstream's Zig build and to replay them
# against the Rust port (rust/cli/tests/tui_cases.rs).
#
#   python3 rust/cli/tui_session.py <olaf binary> [<set-up>...] <key>...
#
# The working folder, /tmp/olaf-tui-session/cwd, holds the clips of
# rust/fixtures and rust/fixtures/cli and a folder "sub"; HOME is private.
# Set-up arguments come before the keys: "size=<cols>x<rows>" (100x24),
# "many=<n>" creates n empty folders in cwd/many, "file=<name>" an empty
# file in cwd, "env=<NAME>=<value>" sets a variable, and "answer=<kinds>"
# (comma separated: 2027, cpr, kitty, iterm, da1) makes the session answer
# those start-up queries the way a capable terminal would.
#
# A key is typed as written, after \e \r \x7f style escapes. After each
# key the session waits until the screen stops changing (operations show
# a spinner until they finish) and prints the bytes of the last screen,
# one line per row, with ESC, CR and BEL shown as \e, \r and \a. The
# bytes written before the first screen and after the last one are
# printed the same way, then the exit status and the UI's log file. Paths
# into the sandbox are printed as /WORK; the speed of a store ("audio in
# 0.42s = 47x realtime") as [..].
import fcntl
import os
import pty
import re
import select
import shutil
import signal
import struct
import sys
import termios
import time

WORK = "/tmp/olaf-tui-session"
here = os.path.dirname(os.path.abspath(__file__))
rust = os.path.dirname(here)
binary = os.path.abspath(sys.argv[1])
args = sys.argv[2:]
FRAME_START = b"\x1b[?2026h"
FRAME_END = b"\x1b[?2026l"


def sandbox():
    shutil.rmtree(WORK, ignore_errors=True)
    for d in ("cwd/sub", "home"):
        os.makedirs(f"{WORK}/{d}")
    for folder in (f"{rust}/fixtures", f"{rust}/fixtures/cli"):
        for name in sorted(os.listdir(folder)):
            path = f"{folder}/{name}"
            if os.path.isfile(path) and not name.endswith((".md", ".txt")):
                shutil.copy(path, f"{WORK}/cwd/{name}")


def show(data):
    text = data.decode("utf-8", "replace").replace(WORK, "/WORK")
    text = re.sub(r" audio in [^\x1b\n]*", " audio in [..]", text)
    return text.replace("\x1b", "\\e").replace("\r", "\\r").replace("\x07", "\\a")


def main():
    sandbox()
    cols, rows = 100, 24
    keys = []
    extra_env = {}
    answer = set()
    for a in args:
        if a.startswith("size="):
            cols, rows = map(int, a[5:].split("x"))
        elif a.startswith("many="):
            for i in range(int(a[5:])):
                os.makedirs(f"{WORK}/cwd/many/d{i}")
        elif a.startswith("file="):
            open(f"{WORK}/cwd/{a[5:]}", "wb").close()
        elif a.startswith("env="):
            name, value = a[4:].split("=", 1)
            extra_env[name] = value
        elif a.startswith("answer="):
            answer = set(a[7:].split(","))
        else:
            keys.append(a)
    pid, fd = pty.fork()
    if pid == 0:
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        os.chdir(f"{WORK}/cwd")
        os.execve(binary, [binary], {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": f"{WORK}/home",
            "TMPDIR": f"{WORK}/home",
            "TERM": "xterm-256color",
            **extra_env,
        })
    buf = bytearray()
    exited = None
    scanned = 0
    cprs = 0
    replies = [
        ("2027", b"\x1b[?2027$p", lambda: b"\x1b[?2027;2$y"),
        ("cpr", b"\x1b[6n", lambda: b"\x1b[1;%dR" % (1 + 2 * cprs)),
        ("kitty", b"\x1b_Ga=q,i=9931", lambda: b"\x1b_Gi=9931;OK\x1b\\"),
        ("iterm", b"\x1b]1337;Capabilities\x07", lambda: b"\x1b]1337;Capabilities=T3LrMSc7UUw9Ts3BF\x07"),
        ("da1", b"\x1b[c", lambda: b"\x1b[?62;22c"),
    ]

    def respond():
        nonlocal scanned, cprs
        while True:
            hits = [(buf.find(q, scanned), q, kind, make) for kind, q, make in replies
                    if kind in answer and buf.find(q, scanned) >= 0]
            if not hits:
                return
            at, q, kind, make = min(hits, key=lambda h: h[0])
            os.write(fd, make())
            if kind == "cpr":
                cprs += 1
            scanned = at + len(q)

    def last_frame():
        end = buf.rfind(FRAME_END)
        start = buf.rfind(FRAME_START, 0, end)
        return bytes(buf[start:end]) if start >= 0 else b""

    def settle(deadline_s=60.0, idle_s=0.6):
        nonlocal exited
        deadline = time.time() + deadline_s
        last, since = last_frame(), time.time()
        while time.time() < deadline and exited is None:
            r, _, _ = select.select([fd], [], [], 0.05)
            if r:
                try:
                    chunk = os.read(fd, 65536)
                except OSError:
                    chunk = b""
                if not chunk:
                    exited = os.waitpid(pid, 0)[1]
                    break
                buf.extend(chunk)
                respond()
            frame = last_frame()
            if frame != last:
                last, since = frame, time.time()
            elif time.time() - since >= idle_s:
                break

    def print_frame(label):
        frame = last_frame()
        sys.stdout.write(f"--- screen after {label}\n")
        for row in re.split(rb"(?=\x1b\[\d+;1H)", frame[len(FRAME_START):]):
            if row:
                sys.stdout.write(show(row) + "\n")

    settle()
    first = buf.find(FRAME_START)
    sys.stdout.write("--- before the first screen\n" + show(bytes(buf[:first])) + "\n")
    print_frame("start")
    for key in keys:
        if exited is not None:
            break
        data = key.replace("\\e", "\\x1b").encode().decode("unicode_escape").encode("latin-1")
        os.write(fd, data)
        settle()
        print_frame(key.replace("\x1b", "\\e"))
    if exited is None:
        settle(deadline_s=5.0, idle_s=5.0)
    if exited is None:
        os.kill(pid, signal.SIGKILL)
        exited = os.waitpid(pid, 0)[1]
        sys.stdout.write("--- still running, killed\n")
    else:
        tail = bytes(buf[buf.rfind(FRAME_END) + len(FRAME_END):])
        sys.stdout.write("--- after the last screen\n" + show(tail) + "\n")
        code = os.waitstatus_to_exitcode(exited)
        sys.stdout.write(f"--- exit {code}\n")
    log = f"{WORK}/home/.olaf/olaf_tui.log"
    if os.path.exists(log):
        with open(log, "rb") as f:
            sys.stdout.write("--- log\n" + show(f.read()))


main()
