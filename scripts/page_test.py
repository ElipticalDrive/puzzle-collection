#!/usr/bin/env python3
"""Shows in a headless Chromium that the page and every puzzle of it run without an error.

    cargo xtask web && scripts/page_test.py

Serves web/, opens the start page, then every puzzle of the chooser at its first preset's
parameters with a fixed seed, and left-clicks the middle of each board; then drags, turns the wheel, moves the
view and leaves the page (page_moves.py), printing a line for each part that holds. Fails on an uncaught exception, a
failed load, a `console.error` (of the page or its worker), or a puzzle that does not come on
screen; each is printed with the puzzle it happened on and, where known, file and line.
Needs the `websockets` module. Exit code 0: all held."""
import asyncio, json, os, sys, tempfile, time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import cdp  # noqa: E402
import page_moves  # noqa: E402

WEB = Path(__file__).resolve().parent.parent / "web"
SEED = "page"
SETTLED = "new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(() => r(true))))"
# The status line's and the fatal box's complaints, or null.
COMPLAINT = """(() => { const f = document.getElementById('fatal'), s = document.getElementById('status');
    return f && !f.hidden ? f.textContent : s?.className === 'error' ? s.textContent : null; })()"""

problems = []
showing = "start page"


def problem(text, url=None, line=None):
    where = f" ({url}{'' if line is None else f':{line + 1}'})" if url else ""
    entry = f"{showing}: {text}{where}"
    if entry not in problems:
        problems.append(entry)
        print(entry, flush=True)


async def watch(page, message):
    method, params = message["method"], message.get("params", {})
    if method == "Target.attachedToTarget":
        session = params["sessionId"]
        for enable in ("Runtime.enable", "Log.enable", "Runtime.runIfWaitingForDebugger"):
            await page.send(enable, session)
    elif method == "Runtime.exceptionThrown":
        detail = params["exceptionDetails"]
        text = detail.get("exception", {}).get("description", detail["text"]).splitlines()[0]
        frame = (detail.get("stackTrace", {}).get("callFrames") or [detail])[0]
        problem(text, detail.get("url") or frame.get("url"), detail.get("lineNumber"))
    elif method == "Runtime.consoleAPICalled" and params["type"] in ("error", "assert"):
        text = " ".join(str(a.get("value", a.get("description", a["type"]))) for a in params["args"])
        frame = (params.get("stackTrace", {}).get("callFrames") or [{}])[0]
        problem(f"console.{params['type']}: {text}", frame.get("url"), frame.get("lineNumber"))
    elif method == "Log.entryAdded":
        entry = params["entry"]
        # A static host has no server behind api/config.
        expected = entry.get("url", "").endswith("/api/config") and "404" in entry["text"]
        if entry["level"] == "error" and not expected:
            problem(entry["text"], entry.get("url"), entry.get("lineNumber"))


async def opened(page, puzzle, seed=SEED):
    """Wait until the game of `puzzle` (None: any) is on screen; false, and a problem, if it is not."""
    last = f"#{puzzle}/" if puzzle else "#"
    end = f"/{seed}" if puzzle else ""
    there = (f"(localStorage.getItem('efpc.last') || '').startsWith('{last}')"
             f" && localStorage.getItem('efpc.last').endsWith('{end}')"
             " && document.getElementById('busy').hidden && document.getElementById('status').textContent !== ''")
    before = len(problems)
    for _ in range(600):
        if await page.js(f"{there} || {COMPLAINT} !== null"):
            break
        if len(problems) > before and puzzle is None:
            break  # a start page that threw will not come on screen
        await asyncio.sleep(0.05)
    complaint = await page.js(COMPLAINT)
    if complaint or not await page.js(there):
        problem(complaint or "not on screen")
        return False
    await page.js(SETTLED)
    return True


async def shown(page, puzzle):
    """Wait until the game is on screen, then click its board."""
    if not await opened(page, puzzle):
        return False
    await page.click("#board")
    await page.js(SETTLED)
    complaint = await page.js(COMPLAINT)
    if complaint:
        problem(complaint)
    return True


async def run(browser, site):
    global showing
    async with cdp.tab(browser, watch) as page:
        for domain in ("Page", "Runtime", "Log"):
            await page.call(f"{domain}.enable")
        await page.call("Target.setAutoAttach", autoAttach=True, waitForDebuggerOnStart=True, flatten=True)
        await page.call("Page.navigate", url=site)
        if not await shown(page, None):
            return 0
        ids = await page.js("[...new Set([...document.querySelectorAll('#puzzles [data-id]')].map((e) => e.dataset.id))]")
        if not ids:
            problem("the chooser lists no puzzle")
        for puzzle in ids:
            showing = puzzle
            await page.js(f"location.hash = {json.dumps(f'#{puzzle}//{SEED}')}")
            await shown(page, puzzle)
        await asyncio.sleep(1)  # what is still under way: saves, icons
        await page.js(SETTLED)
        board = page_moves.Board(page, site, opened, SETTLED)
        only = os.environ.get('EFPC_PARTS')  # a comma list of parts to run alone, while looking for a failure
        for name, part in page_moves.PARTS:
            if only and name not in only.split(','):
                continue
            showing, before = name, len(problems)
            try:
                line = await part(board)
            except AssertionError as failure:
                problem(str(failure))
            else:
                if len(problems) == before:
                    print(f"ok: {line}", flush=True)
        return len(ids)


def main():
    if not (WEB / "pkg" / "efpc.wasm").is_file():
        sys.exit("page_test.py: web/pkg/efpc.wasm is missing: run `cargo xtask web` first")
    start = time.time()
    server = cdp.serve(WEB)
    with cdp.scratch() as profile, cdp.chromium(profile) as browser:
        count = asyncio.run(asyncio.wait_for(run(browser, f"http://127.0.0.1:{server.server_address[1]}/"), 300))
    server.shutdown()
    if problems:
        sys.exit(f"page_test.py: {len(problems)} problem(s), listed above")
    print(f"ok: the start page and {count} puzzles, {time.time() - start:.0f} s")


if __name__ == "__main__":
    main()
