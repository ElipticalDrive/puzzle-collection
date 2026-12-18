#!/usr/bin/env python3
"""A headless Chromium driven over the DevTools protocol, and a static host for it to open.

Needs the `websockets` module. With the environment variable CI set the browser runs without its
sandbox, which the CI runner does not let it set up.

No wait for the browser is without an end, and every script that starts one does it here: in a
process group of its own, ended with `stop` however the block is left, its profile in a
`scratch` directory. `cdp.py --self-test` shows that with stand-ins for a browser."""
import asyncio, collections, contextlib, functools, http.server, json, os, shutil, signal, subprocess, sys
import tempfile, threading, time, urllib.request
from pathlib import Path

SHOTS = Path(__file__).resolve().parents[1] / "target/shots"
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


def browser():
    for exe in ("chromium", "chromium-browser", "google-chrome", "google-chrome-stable"):
        if shutil.which(exe):
            return [exe]
    if shutil.which("flatpak") and subprocess.run(["flatpak", "info", "org.chromium.Chromium"],
                                                  capture_output=True).returncode == 0:
        return ["flatpak", "run", f"--filesystem={SHOTS}", "org.chromium.Chromium"]
    sys.exit(f"{Path(sys.argv[0]).name}: no Chromium found")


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


def launch(command):
    """`command` as a process leading its own group, its standard error a pipe to read."""
    return subprocess.Popen(command, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True,
                            errors="replace", start_new_session=True)


@contextlib.contextmanager
def running(command):
    """The process of `command`, ended with its group when the block is left, however."""
    process = launch(command)
    try:
        yield process
    finally:
        stop(process)


def output(command, limit):
    """What `command` printed to standard error by its end, which `limit` seconds must bring."""
    with running(command) as process:
        return process.communicate(timeout=limit)[1]


@contextlib.contextmanager
def scratch():
    """A directory for a run's browser profile and files, removed afterwards.

    It is under target/shots, which a flatpak browser shares with us: its own /tmp is another
    place (in /run/user), where nothing of ours would ever be removed (52 profiles had filled
    it on 2026-12-18).

    Inside the block SIGTERM ends the script as an exception does, so that the browser started
    there is stopped and the directory removed; Ctrl-C is an exception already."""
    SHOTS.mkdir(parents=True, exist_ok=True)
    main = threading.current_thread() is threading.main_thread()  # only it may set a handler
    before = signal.signal(signal.SIGTERM, lambda *_: sys.exit(128 + signal.SIGTERM)) if main else None
    try:
        with tempfile.TemporaryDirectory(dir=SHOTS, prefix=".run-") as directory:
            yield directory
    finally:
        if main:
            signal.signal(signal.SIGTERM, before)


def start(command, wait):
    """Start a browser; gives its process and debugging port.

    One that has not named the port after `wait` seconds, or has ended without doing so, is ended
    with its process group, and the RuntimeError raised holds the last lines it printed."""
    process = launch(command)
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
    import websockets  # here, so that shot.py runs without the module
    async with websockets.connect(target["webSocketDebuggerUrl"], max_size=None) as ws:
        yield Page(ws, on_event)


class Page:
    def __init__(self, ws, on_event=None):
        self.ws, self.n, self.on_event = ws, 0, on_event
        self.session = None  # set for another target, attached over the same socket

    async def send(self, method, session=None, **params):
        """Ask without waiting for the answer; `session` is that of an attached worker."""
        self.n += 1
        message = {"id": self.n, "method": method, "params": params}
        if session := session or self.session:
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


def ending_test():
    """Stand-ins for a browser, run through `scratch` and `output` to every kind of end."""
    def raised():
        raise ValueError("a failure in the block")

    cases = (("its own end", "", 10, None, None),
             ("a timeout", "wait", 1, None, subprocess.TimeoutExpired),
             ("an exception", "", None, raised, ValueError),
             ("Ctrl-C", "wait", 20, signal.SIGINT, KeyboardInterrupt),
             ("SIGTERM", "wait", 20, signal.SIGTERM, SystemExit))
    interrupt = signal.signal(signal.SIGINT, signal.default_int_handler)  # a background shell ignores it
    try:
        for name, then, limit, event, expected in cases:
            caught, timer = None, None
            try:
                with scratch() as tmp:
                    started = Path(tmp) / "started"
                    # The shell leads the group; its `sleep` holds none of its pipes and outlives it.
                    command = ["sh", "-c", f"sleep 100 >/dev/null 2>&1 & echo $$ > '{started}'; {then}"]
                    group = None
                    if event is raised:
                        with running(command) as process:
                            group = process.pid
                            raised()
                    if event:
                        timer = threading.Timer(1, os.kill, [os.getpid(), event])
                        timer.start()
                    try:
                        output(command, limit)
                    finally:
                        group = int(started.read_text())
            except BaseException as failure:
                caught = type(failure)
            finally:
                if timer:
                    timer.cancel()
            assert caught is expected, f"{name}: ended with {caught}"
            assert group and gone(group), f"{name}: the process group was left"
            assert not Path(tmp).exists(), f"{name}: the directory was left"
    finally:
        signal.signal(signal.SIGINT, interrupt)
    print("ok: a browser is ended with its group and its directory on every way out")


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
    ending_test()
