"""A headless Chromium driven over the DevTools protocol, and a static host for it to open.

Needs the `websockets` module. With the environment variable CI set the browser runs without its
sandbox, which the CI runner does not let it set up."""
import asyncio, contextlib, functools, http.server, json, os, subprocess, tempfile, threading, urllib.request

import websockets

from shot import SHOTS, browser, stop


class Quiet(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map,
                      ".js": "text/javascript", ".wasm": "application/wasm"}

    def log_message(self, *_):
        pass


def serve(directory):
    """A server of `directory` on a free local port, running until its `shutdown`."""
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=str(directory)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server


def scratch():
    """A directory for a run's browser profile and files, removed afterwards.

    It is under target/shots, which a flatpak browser shares with us: its own /tmp is another
    place (in /run/user), where nothing of ours would ever be removed (52 profiles had filled
    it on 2026-12-18)."""
    SHOTS.mkdir(parents=True, exist_ok=True)
    return tempfile.TemporaryDirectory(dir=SHOTS, prefix=".run-")


@contextlib.contextmanager
def chromium(profile):
    """A headless browser with its profile in `profile`; gives its debugging port."""
    sandbox = ["--no-sandbox"] if os.environ.get("CI") else []
    chrome = subprocess.Popen([*browser(), "--headless", "--disable-gpu", "--no-first-run", *sandbox,
                               "--remote-debugging-port=0", f"--user-data-dir={profile}",
                               "--window-size=1280,800", "about:blank"],
                              stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True, start_new_session=True)
    try:
        for line in chrome.stderr:
            if "DevTools listening on" in line:
                port = int(line.split("127.0.0.1:")[1].split("/")[0])
                break
        else:
            raise RuntimeError("the browser did not start")
        threading.Thread(target=lambda: [None for _ in chrome.stderr], daemon=True).start()
        yield port
    finally:
        stop(chrome)


@contextlib.asynccontextmanager
async def tab(port, on_event=None):
    """The browser's page. `on_event(page, message)` is awaited for every event read while a call waits."""
    with urllib.request.urlopen(f"http://127.0.0.1:{port}/json") as response:
        target = next(t for t in json.load(response) if t["type"] == "page")
    async with websockets.connect(target["webSocketDebuggerUrl"], max_size=None) as ws:
        yield Page(ws, on_event)


class Page:
    def __init__(self, ws, on_event=None):
        self.ws, self.n, self.on_event = ws, 0, on_event

    async def send(self, method, session=None, **params):
        """Ask without waiting for the answer; `session` is that of an attached worker."""
        self.n += 1
        message = {"id": self.n, "method": method, "params": params}
        if session:
            message["sessionId"] = session
        await self.ws.send(json.dumps(message))
        return self.n

    async def call(self, method, **params):
        n = await self.send(method, **params)
        while True:
            answer = json.loads(await self.ws.recv())
            if answer.get("id") == n:
                if "error" in answer:
                    raise RuntimeError(f"{method}: {answer['error']}")
                return answer["result"]
            if "method" in answer and self.on_event:
                await self.on_event(self, answer)

    async def js(self, expression):
        result = await self.call("Runtime.evaluate", expression=expression, awaitPromise=True, returnByValue=True)
        if "exceptionDetails" in result:
            return None  # the page is between two documents
        return result["result"].get("value")

    async def until(self, expression, what, seconds=30):
        for _ in range(seconds * 20):
            try:
                if await self.js(expression):
                    return
            except RuntimeError:
                pass
            await asyncio.sleep(0.05)
        seen = await self.js(
            "(async () => { const r = await navigator.serviceWorker?.getRegistration();"
            " return [location.href, document.title, document.getElementById('fatal')?.textContent,"
            " document.getElementById('busy')?.hidden, document.getElementById('status')?.textContent,"
            " 'version ' + document.querySelector('meta[name=\"efpc-version\"]')?.content,"
            " 'workers ' + [r?.installing?.state, r?.waiting?.state, r?.active?.state],"
            " 'controlled ' + !!navigator.serviceWorker?.controller]; })()")
        raise AssertionError(f"never happened: {what}; the page: {seen}")

    async def click(self, selector):
        """A left click in the middle of the element."""
        x, y = await self.js(f"(() => {{ const r = document.querySelector({json.dumps(selector)})"
                             ".getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; })()")
        for kind in ("mousePressed", "mouseReleased"):
            await self.call("Input.dispatchMouseEvent", type=kind, x=x, y=y, button="left", clickCount=1)
