#!/usr/bin/env python3
"""shot: screenshots of the real client in headless Chromium, to look at what a puzzle draws.

  shot.py NAME HASH [--light|--dark] [--size WxH] [--wait MS] [--query Q] [--time]

Builds the engine (cargo xtask web), serves the site on a free local port, opens
`/#HASH` (e.g. `map/w=30,h=20,n=40,c=4/demo`) and writes target/shots/NAME.png; prints the
path and anything the page logged to the console as an error. The page generates on its own
thread here (`?noworker`), because headless Chromium does not wait for a worker. The picture is the puzzle as
generated, unless --query presses something.
--query adds to the address's query: `shot=full` (the page becomes the Screenshot button's
picture of the whole board), `open=new`, `open=custom`, `open=help` or `open=puzzles` (that panel is open;
with a tall --size the last is the contact sheet of all icons, at `icon=40` pixels if asked; `time`
puts how long they took in the status line, in a real browser: the clock stands still here),
`press=ArrowLeft,5,click:1.5:0.5` (keys and left clicks, in world units, sent to the game),
and with it `t=0.5` (the last move's animation stands still halfway) or `reload` (the page then
leaves and opens again without an address: the picture shows what was saved). Saved games do
not pass from one run to the next: each serves at another port, which is another site.
`gesture=%23board,wheel:%23bar,key:u` (after `open`: presses, wheel turns and keys on the page; the
status line then names what has the focus), `find=loopy` (that is typed in the puzzle search),
`zoom=20` (CSS pixels a cell, about the centre).
--time takes no picture but runs in real time with `frames=60`, and prints what that many frames of
the view took, panning: `shot.py t pipes/w=1000,h=1000/demo --time --query zoom=20`.
Needs Chromium: the flatpak org.chromium.Chromium, or `chromium` / `google-chrome` on PATH."""
import argparse
import os
import pathlib
import shutil
import signal
import socket
import subprocess
import sys
import threading
import time

REPO = pathlib.Path(__file__).resolve().parents[1]
SHOTS = REPO / "target/shots"


def browser():
    for exe in ("chromium", "chromium-browser", "google-chrome", "google-chrome-stable"):
        if shutil.which(exe):
            return [exe]
    if shutil.which("flatpak") and subprocess.run(["flatpak", "info", "org.chromium.Chromium"],
                                                  capture_output=True).returncode == 0:
        return ["flatpak", "run", f"--filesystem={SHOTS}", "org.chromium.Chromium"]
    sys.exit("shot.py: no Chromium found")


def stop(process):
    """End a browser started with `start_new_session=True`, with everything it started.

    Under flatpak the process here is only the sandbox's launcher: ending that alone leaves the
    browser running for good (190 of them had 40 GB on 2026-12-18)."""
    for sig in (signal.SIGTERM, signal.SIGKILL):
        try:
            os.killpg(process.pid, sig)
        except ProcessLookupError:
            break
        try:
            process.wait(timeout=3)
        except subprocess.TimeoutExpired:
            pass
        time.sleep(0.5)
    process.wait()


def time_frames(url, size):
    """Open the page with a real clock and print the console line of its `frames` switch."""
    page = subprocess.Popen([*browser(), "--headless", "--disable-gpu", "--no-first-run", "--remote-debugging-port=0",
                             f"--user-data-dir={SHOTS / '.profile-time'}", f"--window-size={size.replace('x', ',')}",
                             "--enable-logging=stderr", "--v=0", url],
                            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True, start_new_session=True)
    watchdog = threading.Timer(120, stop, [page])
    watchdog.start()
    try:
        for line in page.stderr:
            if "CONSOLE" in line and ("frames:" in line or "rror" in line):
                print(line.split("CONSOLE", 1)[1].strip())
                return 0 if "frames:" in line else 1
        print("shot.py: the page reported nothing")
        return 1
    finally:
        watchdog.cancel()
        stop(page)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("name")
    ap.add_argument("hash")
    ap.add_argument("--light", action="store_true")
    ap.add_argument("--dark", action="store_true")
    ap.add_argument("--size", default="1280x800")
    ap.add_argument("--wait", type=int,
                    help="milliseconds to let the page run before the picture (4000; with `reload` 25000)")
    ap.add_argument("--time", action="store_true", help="print how long panned frames take instead")
    ap.add_argument("--query", default="", help="more of the address's query, e.g. shot=full")
    a = ap.parse_args()
    if a.wait is None:
        # This clock runs ahead of the browser's database: each of the two visits may wait for it in vain
        # until the client's patience (web/saves.js) is at its end.
        a.wait = 25000 if "reload" in a.query.split("&") else 4000
    SHOTS.mkdir(parents=True, exist_ok=True)
    r = subprocess.run(["cargo", "xtask", "web"], cwd=REPO, capture_output=True, text=True)
    if r.returncode:
        sys.exit("shot.py: cargo xtask web failed:\n" + (r.stdout + r.stderr)[-2000:])
    r = subprocess.run(["cargo", "build", "-q", "-p", "efpc-server"], cwd=REPO, capture_output=True, text=True)
    if r.returncode:
        sys.exit("shot.py: server build failed:\n" + r.stderr[-2000:])
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    server = subprocess.Popen([REPO / "target/debug/efpc-server", "--listen", f"127.0.0.1:{port}", "--web",
                               REPO / "web"], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        time.sleep(0.4)
        theme = "?noworker" + ("&theme=light" if a.light else "&theme=dark" if a.dark else "")
        theme += f"&{a.query}" if a.query else ""
        if a.time:
            return time_frames(f"http://127.0.0.1:{port}/{theme}&frames=60#{a.hash}", a.size)
        out = SHOTS / f"{a.name}.png"
        out.unlink(missing_ok=True)
        r = subprocess.run([*browser(), "--headless", "--disable-gpu", "--no-first-run",
                            f"--user-data-dir={SHOTS / '.profile'}", f"--window-size={a.size.replace('x', ',')}",
                            f"--virtual-time-budget={a.wait}", "--enable-logging=stderr", "--v=0",
                            f"--screenshot={out}", f"http://127.0.0.1:{port}/{theme}#{a.hash}"],
                           capture_output=True, text=True, timeout=120)
        for line in r.stderr.splitlines():
            if "CONSOLE" in line and ("rror" in line or "Uncaught" in line):
                print("console: " + line.split("CONSOLE", 1)[1][:300])
        print(out if out.exists() else "shot.py: no screenshot was written")
        return 0 if out.exists() else 1
    finally:
        server.terminate()


if __name__ == "__main__":
    sys.exit(main())
