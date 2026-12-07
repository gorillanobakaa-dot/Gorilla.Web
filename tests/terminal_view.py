"""Opens the terminal view in a real pseudo terminal (Linux, macOS), reads a page and leaves.

    python3 tests/terminal_view.py target/release/gorilla-web
"""
import fcntl
import os
import pty
import select
import struct
import sys
import termios
import time


def wait_for(fd, wanted, seconds, seen=b""):
    end = time.time() + seconds
    while wanted not in seen:
        left = end - time.time()
        if left <= 0 or not select.select([fd], [], [], left)[0]:
            sys.exit(f"{wanted!r} did not appear in {seconds} s; the last output was {seen[-2000:]!r}")
        try:
            data = os.read(fd, 65536)
        except OSError:  # Linux: the program has ended
            data = b""
        if not data:
            sys.exit(f"the program ended before {wanted!r}; the last output was {seen[-2000:]!r}")
        seen += data
    return seen


pid, fd = pty.fork()
if pid == 0:
    os.environ.update(TERM="xterm-256color", GORILLA_WEB_LANG="ro")
    # The size is set before the program starts, so that it never sees a screen of 0 by 0.
    fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 90, 0, 0))
    os.execv(sys.argv[1], [sys.argv[1], "open"])

wait_for(fd, "Scrie jos, apoi apasă Enter".encode(), 20)
os.write(fd, b"example.com\r")
wait_for(fd, b"https://example.com/  Example Domain", 60)
os.write(fd, b"q\r")
wait_for(fd, b"\x1b[?1049l", 20)  # the person's own screen is back
code = os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1])
print("terminal view: opened, read a page, left with exit code", code)
sys.exit(code)
