#!/usr/bin/env python3
"""Shows in a headless Chromium that a built site moves to a new version and keeps the game.

    cargo xtask pages && scripts/update_test.py

Serves a copy of target/pages, plays a move, then puts a second and a third version in its
place (the same files under another version name, the title changed) and checks:
  1. a page that was touched shows "Update" and stays; the button moves it over, game kept;
  2. a page not yet touched moves over by itself, game kept;
  3. with the host gone the site still opens, game kept.
Needs the `websockets` module. Exit code 0: all held.
"""
import asyncio, functools, http.server, json, os, shutil, subprocess, sys, tempfile, threading, urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
from shot import browser  # noqa: E402
import websockets  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
BUILT = ROOT / "target" / "pages"
GAME = "#lights/w=5,h=5/update"


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def put(site, name):
    """The built site in `site` under the version `name`."""
    built = (BUILT / "sw.js").read_text().split("const VERSION = '")[1].split("'")[0]
    for child in site.iterdir():
        shutil.rmtree(child) if child.is_dir() else child.unlink()
    shutil.copytree(BUILT, site, dirs_exist_ok=True)
    for file in ("sw.js", "index.html"):
        text = (site / file).read_text().replace(built, name)
        (site / file).write_text(text.replace("<title>", f"<title>{name} "))


class Page:
    def __init__(self, ws):
        self.ws, self.n = ws, 0

    async def call(self, method, **params):
        self.n += 1
        await self.ws.send(json.dumps({"id": self.n, "method": method, "params": params}))
        while True:
            answer = json.loads(await self.ws.recv())
            if answer.get("id") == self.n:
                if "error" in answer:
                    raise RuntimeError(f"{method}: {answer['error']}")
                return answer["result"]

    async def js(self, expression):
        result = await self.call("Runtime.evaluate", expression=expression, awaitPromise=True, returnByValue=True)
        if "exceptionDetails" in result:
            return None  # the page is between two documents
        return result["result"].get("value")

    async def until(self, expression, what, seconds=30):
        for _ in range(seconds * 5):
            try:
                if await self.js(expression):
                    return
            except RuntimeError:
                pass
            await asyncio.sleep(0.2)
        seen = await self.js("[location.href, document.title, document.getElementById('fatal')?.textContent,"
                             " document.getElementById('tools')?.hidden, document.getElementById('busy')?.hidden]")
        raise AssertionError(f"never happened: {what}; the page: {seen}")

    async def state(self):
        return await self.js("""({version: document.querySelector('meta[name="efpc-version"]')?.content,
            status: document.getElementById('status').textContent,
            update: !document.getElementById('update').hidden})""")


SHOWN = "document.getElementById('status')?.textContent !== '' && document.getElementById('busy').hidden"
CONTROLLED = "!!navigator.serviceWorker.controller"
CHECK = "navigator.serviceWorker.getRegistration().then((r) => r.update()).then(() => true)"


def at(version):
    return f"document.querySelector('meta[name=\"efpc-version\"]')?.content === '{version}' && {SHOWN}"


async def run(port, debug, site):
    with urllib.request.urlopen(f"http://127.0.0.1:{debug}/json") as response:
        target = next(t for t in json.load(response) if t["type"] == "page")
    async with websockets.connect(target["webSocketDebuggerUrl"], max_size=None) as ws:
        page = Page(ws)
        await page.call("Page.enable")
        await page.call("Page.navigate", url=f"http://127.0.0.1:{port}/{GAME}")
        await page.until(at("one"), "the first version on screen")
        await page.until(CONTROLLED, "the service worker in charge")
        start = (await page.state())["status"]
        box = await page.js("(() => { const r = document.getElementById('board').getBoundingClientRect();"
                            " return [r.left + r.width / 2, r.top + r.height / 2]; })()")
        for kind in ("mousePressed", "mouseReleased"):
            await page.call("Input.dispatchMouseEvent", type=kind, x=box[0], y=box[1], button="left", clickCount=1)
        await page.until(f"document.getElementById('status').textContent !== {json.dumps(start)}", "a move")
        moved = (await page.state())["status"]
        print(f"played: '{start}' -> '{moved}'")

        put(site, "two")
        await page.js(CHECK)
        await page.until("!document.getElementById('update').hidden", "the Update button")
        await asyncio.sleep(2)
        state = await page.state()
        assert state["version"] == "one" and state["status"] == moved, f"a touched page did not stay: {state}"
        print("1. a touched page stays on its version and shows Update")
        await page.js("document.getElementById('update').click()")
        await page.until(at("two"), "the second version after Update")
        await page.until(f"document.getElementById('status').textContent === {json.dumps(moved)}", "the game after Update")
        print("   Update moves it to the new version with the game kept")

        put(site, "three")
        await page.js(CHECK)
        await page.until(at("three"), "the third version by itself")
        await page.until(f"document.getElementById('status').textContent === {json.dumps(moved)}", "the game after moving")
        print("2. an untouched page moves to the new version by itself, game kept")
        names = await page.js("caches.keys()")
        assert len(names) == 1 and names[0].endswith("#three"), f"old versions are kept: {names}"


async def offline(page):
    await page.call("Page.reload")
    await asyncio.sleep(1)
    await page.until(at("three"), "the site without its host")
    print("3. with the host gone the site opens from the browser's copy")


def main():
    if not (BUILT / "sw.js").is_file():
        sys.exit("update_test.py: run `cargo xtask pages` first")
    with tempfile.TemporaryDirectory() as tmp:
        site, profile = Path(tmp) / "site", Path(tmp) / "profile"
        site.mkdir()
        put(site, "one")
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=str(site)))
        threading.Thread(target=server.serve_forever, daemon=True).start()
        chrome = subprocess.Popen([*browser(), "--headless", "--disable-gpu", "--no-first-run",
                                   "--remote-debugging-port=0", f"--user-data-dir={profile}",
                                   "--window-size=1280,800", "about:blank"],
                                  stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
        try:
            debug = None
            for line in chrome.stderr:
                if "DevTools listening on" in line:
                    debug = int(line.split("127.0.0.1:")[1].split("/")[0])
                    break
            threading.Thread(target=lambda: [None for _ in chrome.stderr], daemon=True).start()

            async def whole():
                with urllib.request.urlopen(f"http://127.0.0.1:{debug}/json") as response:
                    target = next(t for t in json.load(response) if t["type"] == "page")
                await run(server.server_address[1], debug, site)
                server.shutdown()
                server.server_close()
                async with websockets.connect(target["webSocketDebuggerUrl"], max_size=None) as ws:
                    page = Page(ws)
                    await page.call("Page.enable")
                    await offline(page)

            asyncio.run(asyncio.wait_for(whole(), 180))
        finally:
            chrome.terminate()
            chrome.wait()
    print("ok")


if __name__ == "__main__":
    main()
