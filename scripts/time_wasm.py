#!/usr/bin/env python3
"""time_wasm: how long boards take to generate in WebAssembly in a headless Chromium.

  time_wasm.py ID/PARAMS[/SEED] ... [--limit SECS]
  time_wasm.py --self-test

Builds the site (cargo xtask web) and the native `gen` example (release), opens the real client and
asks a worker of the page's own (web/worker.js, as the page's generation does) for each board.
The worker first makes a small board of the same puzzle, so that loading the engine is not counted.
Prints one line each: id, parameters, milliseconds in WebAssembly, the native time of the same
board and seed, and their ratio. A board that takes longer than --limit (default 120 s) is ended.
`--self-test` times one small board in WebAssembly only and shows that the browser is gone after.
Needs what shot.py needs, and the `websockets` module."""
import argparse
import asyncio
import json
import re
import socket
import subprocess
import sys
import time

from cdp import chromium, launch, scratch, serve, stop, tab
from shot import REPO

SEED = "time"
UNITS = {"s": 1000, "ms": 1, "µs": 0.001, "ns": 0.000001}

# Starts a worker, warms it up with job 0 and times job 1; the result appears in window.timing.
ASK = """(([id, params, seed]) => {
  window.timing = null;
  const worker = new Worker(new URL('./worker.js', location.href), { type: 'module' });
  let start = 0;
  const done = (result) => { window.timing = result; worker.terminate(); window.timingWorker = null; };
  worker.onmessage = ({ data }) => {
    if (data.error) return done({ error: data.error });
    if (data.job === 0) { start = performance.now(); worker.postMessage({ job: 1, id, params, seed }); return; }
    done({ ms: performance.now() - start, bytes: data.desc.length });
  };
  worker.onerror = (event) => done({ error: event.message || 'the worker failed' });
  window.timingWorker = worker;
  worker.postMessage({ job: 0, id, params: '', seed });
  return true;
})"""


def build(*command):
    r = subprocess.run(command, cwd=REPO, capture_output=True, text=True)
    if r.returncode:
        sys.exit(f"time_wasm.py: {' '.join(command)} failed:\n" + (r.stdout + r.stderr)[-2000:])


def native(board, limit):
    """The `gen` example's time in ms, the normalized parameters and the description's size; or why not."""
    process = launch([REPO / "target/release/examples/gen", *board], stdout=subprocess.PIPE)
    try:
        out, err = process.communicate(timeout=limit)
    except subprocess.TimeoutExpired:
        return {"error": f"over {limit:g} s"}
    finally:
        stop(process)
    found = re.search(r"\[(.*?)\]: generated in ([\d.]+)(s|ms|µs|ns), .*?(\d+) bytes", out)
    if process.returncode or not found:
        return {"error": (err.strip() or f"ended with {process.returncode}").splitlines()[-1]}
    params, number, unit, size = found.groups()
    return {"ms": float(number) * UNITS[unit], "params": params, "bytes": int(size)}


async def ask(port, url, board, limit):
    async with tab(port) as page:
        await page.call("Page.navigate", url=url)
        await page.until("document.getElementById('busy')?.hidden"
                         " && document.getElementById('status').textContent !== ''", "the client showing a game")
        await asyncio.sleep(1)  # the chooser's icons are drawn meanwhile
        if not await page.js(f"{ASK}({json.dumps(board)})"):
            return {"error": "the worker could not be started"}
        end = time.monotonic() + limit
        while time.monotonic() < end:
            if result := await page.js("window.timing"):
                return result
            await asyncio.sleep(0.05)
        await page.js("window.timingWorker?.terminate()")
        return {"error": f"over {limit:g} s"}


def wasm(url, board, limit):
    """The board timed in a browser of its own, and that browser's port."""
    with scratch() as profile, chromium(profile) as port:
        try:
            return asyncio.run(ask(port, url, board, limit)), port
        except Exception as failure:  # a crashed tab, say: the next board gets a new browser
            return {"error": f"{type(failure).__name__}: {str(failure)[:200]}"}, port


def spent(result):
    return f"{result['ms']:.1f} ms" if "ms" in result else result["error"]


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("boards", nargs="*", metavar="ID/PARAMS[/SEED]")
    ap.add_argument("--limit", type=float, default=120, help="seconds a board may take (120)")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if bool(a.boards) == a.self_test:
        ap.error("name boards, or --self-test alone")
    boards = []
    for named in a.boards or ["sudoku/bw=2,bh=2,diff=easy"]:
        parts = named.split("/", 2)
        boards.append([parts[0], parts[1] if len(parts) > 1 else "", parts[2] if len(parts) > 2 else SEED])

    build("cargo", "xtask", "web")
    if not a.self_test:
        build("cargo", "build", "-q", "--release", "-p", "efpc-core", "--example", "gen")
    server = serve(REPO / "web")
    url = f"http://127.0.0.1:{server.server_address[1]}/"
    failed = False
    try:
        for board in boards:
            here, port = wasm(url, board, a.limit)
            if a.self_test:
                assert "ms" in here and here["bytes"] > 0, here
                with socket.socket() as probe:
                    probe.settimeout(5)
                    assert probe.connect_ex(("127.0.0.1", port)) != 0, "the browser is still there"
                print(f"ok: a board generated in the page's worker in {spent(here)}, the browser gone afterwards")
                continue
            there = native(board, a.limit)
            ratio = f"{here['ms'] / there['ms']:.2f}" if "ms" in here and there.get("ms") else "-"
            print(f"{board[0]}  {there.get('params', board[1])}  wasm {spent(here)}  native {spent(there)}"
                  f"  ratio {ratio}", flush=True)
            if "bytes" in here and "bytes" in there and here["bytes"] != there["bytes"]:
                print(f"time_wasm.py: the two boards differ: {here['bytes']} and {there['bytes']} bytes")
                failed = True
            failed |= "ms" not in here
    finally:
        server.shutdown()
        server.server_close()
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
