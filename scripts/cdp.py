#!/usr/bin/env python3
"""A headless Chromium driven over the DevTools protocol, and a static host for it to open.

Needs the `websockets` module. With the environment variable CI set the browser runs without its
sandbox, which the CI runner does not let it set up.

No wait for the browser is without an end. `cdp.py --self-test` shows that with stand-ins for a
browser that hangs."""
import asyncio, collections, contextlib, functools, http.server, json, os, shutil, subprocess, sys, tempfile
import threading, time, urllib.request
from pathlib import Path

import websockets

from shot import SHOTS, browser, stop

START_WAIT = 30  # seconds for a started browser to name its DevTools port
CALL_WAIT = 60  # seconds for the browser to answer one request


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


def start(command, wait):
    """Start a browser; gives its process and debugging port.

    One that has not named the port after `wait` seconds, or has ended without doing so, is ended
    with its process group, and the RuntimeError raised holds the last lines it printed."""
    process = subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True,
                               errors="replace", start_new_session=True)
    lines, ports, heard = collections.deque(maxlen=15), [], threading.Event()

    def listen():
        # Reads on for as long as the browser runs: a full pipe would stop it.
        for line in process.stderr:
            lines.append(line.rstrip())
            if not ports and "DevTools listening on" in line:
                ports.append(int(line.split("127.0.0.1:")[1].split("/")[0]))
                heard.set()
        heard.set()

    reader = threading.Thread(target=listen, daemon=True)
    try:
        reader.start()
        answered = heard.wait(wait)
        if ports:
            return process, ports[0]
    except BaseException:
        stop(process)
        raise
    stop(process)
    reader.join(1)  # what was still in the pipe
    what = "ended without naming" if answered else f"did not name within {wait} s"
    printed = "\n  ".join(list(lines)) or "(nothing)"
    raise RuntimeError(f"the browser {what} its DevTools port; it printed last:\n  {printed}")


@contextlib.contextmanager
def chromium(profile, executable=None, wait=START_WAIT):
    """A headless browser with its profile in `profile`; gives its debugging port.

    A start that fails is tried once more, with the profile empty again: a first start under load
    can be slow. `executable` is the command to run in the browser's place."""
    sandbox = ["--no-sandbox"] if os.environ.get("CI") else []
    command = [*(executable or browser()), "--headless", "--disable-gpu", "--no-first-run", *sandbox,
               "--remote-debugging-port=0", f"--user-data-dir={profile}", "--window-size=1280,800", "about:blank"]
    for again in (True, False):
        try:
            chrome, port = start(command, wait)
            break
        except RuntimeError as failure:
            shutil.rmtree(profile, ignore_errors=True)
            if not again:
                raise
            print(f"cdp.py: {failure}\ncdp.py: starting it once more", file=sys.stderr, flush=True)
    try:
        yield port
    finally:
        stop(chrome)


@contextlib.asynccontextmanager
async def tab(port, on_event=None):
    """The browser's page. `on_event(page, message)` is awaited for every event read while a call waits."""
    with urllib.request.urlopen(f"http://127.0.0.1:{port}/json", timeout=CALL_WAIT) as response:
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
        """Ask and wait for the answer, at most CALL_WAIT seconds whatever else arrives."""
        try:
            return await asyncio.wait_for(self.answered(method, params), CALL_WAIT)
        except asyncio.TimeoutError:  # not the built-in one before Python 3.11
            raise TimeoutError(f"{method}: no answer from the browser within {CALL_WAIT} s") from None

    async def answered(self, method, params):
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


def gone(group):
    """Whether the process group `group` ends within a few seconds (a zombie still counts in it)."""
    for _ in range(100):
        try:
            os.killpg(group, 0)
        except ProcessLookupError:
            return True
        time.sleep(0.05)
    return False


def self_test():
    """Stand-ins for a browser, run through `chromium` and `Page.call` with short limits."""
    global CALL_WAIT
    with scratch() as tmp:
        tmp = Path(tmp)
        profile, started = tmp / "profile", tmp / "started"

        def fake(script):
            # The shell leads the new process group; its `sleep` is what `stop` must end with it.
            return ["sh", "-c", f"echo $$ >> '{started}'; {script}; sleep 100 & wait"]

        def groups():
            found = [int(line) for line in started.read_text().split()]
            started.unlink()
            return found

        for script, expected in (("echo stuck >&2", "did not name within 1 s"),
                                 ("echo stuck >&2; exit 1", "ended without naming")):
            try:
                with chromium(profile, fake(script), wait=1):
                    raise AssertionError("a browser without a port was accepted")
            except RuntimeError as failure:
                assert expected in str(failure) and "stuck" in str(failure), failure
            found = groups()
            assert len(found) == 2, f"started {len(found)} times, not twice"
            assert all(map(gone, found)), "a process group was left"
            assert not profile.exists(), "the profile was left"

        ready = "echo 'DevTools listening on ws://127.0.0.1:1234/devtools' >&2"
        # The first start hangs and the second answers.
        second = f"if [ -e '{tmp}/once' ]; then {ready}; fi; : > '{tmp}/once'"
        with chromium(profile, fake(second), wait=1) as port:
            assert port == 1234, port
        found = groups()
        assert len(found) == 2 and all(map(gone, found)), f"after a second start: {found}"

    class Silent:
        """A websocket with events and never an answer."""
        async def send(self, _):
            pass

        async def recv(self):
            await asyncio.sleep(0.01)
            return json.dumps({"method": "Page.frameNavigated"})

    limit, CALL_WAIT = CALL_WAIT, 1
    try:
        asyncio.run(Page(Silent()).call("Runtime.evaluate"))
    except TimeoutError as failure:
        assert "Runtime.evaluate" in str(failure), failure
    else:
        raise AssertionError("a request without an answer ended")
    finally:
        CALL_WAIT = limit
    print("ok: a hung or dead browser start and an unanswered request end, leaving nothing behind")


if __name__ == "__main__":
    if sys.argv[1:] != ["--self-test"]:
        sys.exit("usage: cdp.py --self-test")
    self_test()
