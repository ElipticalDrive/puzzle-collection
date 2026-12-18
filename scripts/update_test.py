#!/usr/bin/env python3
"""Shows in a headless Chromium that a built site moves to a new version and keeps the game.

    cargo xtask pages && scripts/update_test.py
    cargo xtask dist && scripts/update_test.py --server

Serves a copy of target/pages (with --server: of dist/web, by dist/efpc-server itself), plays a move, then puts a second and a third version in its
place (the same files under another version name, the title changed) and checks:
  1. a page that was touched shows "Update" and stays; the button moves it over, game kept;
  2. a page not yet touched moves over by itself, game kept;
  3. with the host gone the site still opens, game kept.
With --server also, before 3: /api/ and /healthz are answered by the server and never kept,
and the sign-in page, not of the kept version, signs the test player in.
Needs the `websockets` module. Exit code 0: all held.
"""
import asyncio, contextlib, gzip, json, os, select, shutil, subprocess, sys, time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import cdp  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
BUILT = ROOT / "target" / "pages"
DIST = ROOT / "dist"
GAME = "#lights/w=5,h=5/update"


def put(site, name):
    """The built site in `site` under the version `name`, compressed copies too if it has them."""
    built = (BUILT / "sw.js").read_text().split("const VERSION = '")[1].split("'")[0]
    for child in site.iterdir():
        shutil.rmtree(child) if child.is_dir() else child.unlink()
    shutil.copytree(BUILT, site, dirs_exist_ok=True)
    for file in ("sw.js", "index.html"):
        text = (site / file).read_text().replace(built, name)
        (site / file).write_text(text.replace("<title>", f"<title>{name} "))
        # The test's host answers "not modified" by the file's time in whole seconds, and the
        # versions here follow each other faster than that.
        later = time.time() + 10 * ("one", "two", "three").index(name)
        os.utime(site / file, (later, later))
        packed = site / f"{file}.gz"
        if packed.exists():
            packed.write_bytes(gzip.compress((site / file).read_bytes()))
            os.utime(packed, (later, later))


@contextlib.contextmanager
def server(site, data):
    """dist/efpc-server on a free local port; gives the port and a function that ends it."""
    env = {k: v for k, v in os.environ.items() if not k.startswith("EFPC_")}
    command = [str(DIST / "efpc-server"), "--listen", "127.0.0.1:0", "--web", str(site), "--data", str(data),
               "--test-login"]
    process = cdp.launch(command, stdout=subprocess.PIPE, stderr=None, env=env)
    try:
        if not select.select([process.stdout], [], [], 30)[0]:
            sys.exit("update_test.py: efpc-server said nothing")
        line = process.stdout.readline()
        if "http://127.0.0.1:" not in line:
            sys.exit(f"update_test.py: efpc-server did not start: {line!r}")
        yield int(line.rsplit(":", 1)[1]), lambda: cdp.stop(process)
    finally:
        cdp.stop(process)


@contextlib.contextmanager
def plain(site):
    """A plain static host of `site`, as `server`."""
    host = cdp.serve(site)

    def end():
        host.shutdown()
        host.server_close()

    try:
        yield host.server_address[1], end
    finally:
        end()


async def read_state(page):
    return await page.js("""({version: document.querySelector('meta[name="efpc-version"]')?.content,
        status: document.getElementById('status').textContent,
        update: !document.getElementById('update').hidden})""")


SHOWN = "document.getElementById('status')?.textContent !== '' && document.getElementById('busy').hidden"
CONTROLLED = "!!navigator.serviceWorker.controller"
CHECK = "navigator.serviceWorker.getRegistration().then((r) => r.update()).then(() => true)"


def at(version):
    return f"document.querySelector('meta[name=\"efpc-version\"]')?.content === '{version}' && {SHOWN}"


async def run(port, browser, site):
    async with cdp.tab(browser) as page:
        await page.call("Page.enable")
        await page.call("Page.navigate", url=f"http://127.0.0.1:{port}/{GAME}")
        await page.until(at("one"), "the first version on screen")
        await page.until(CONTROLLED, "the service worker in charge")
        manifest = await page.js(MANIFEST)
        icons = ["192x192 any", "192x192 maskable", "512x512 any", "512x512 maskable"]
        assert manifest == ["standalone", True, True, icons], f"the manifest: {manifest}"
        print("0. the manifest and its icons are read from the built site")
        start = (await read_state(page))["status"]
        await page.click("#board")
        await page.until(f"document.getElementById('status').textContent !== {json.dumps(start)}", "a move")
        moved = (await read_state(page))["status"]
        print(f"played: '{start}' -> '{moved}'")

        put(site, "two")
        await page.js(CHECK)
        await page.until("!document.getElementById('update').hidden", "the Update button")
        await asyncio.sleep(2)
        state = await read_state(page)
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


# The manifest the page names and what it names itself: [display, start, scope, icons fetched whole].
MANIFEST = """(async () => {
  const at = document.querySelector('link[rel="manifest"]').href, m = await (await fetch(at)).json();
  const icons = await Promise.all(m.icons.map(async (i) => {
    const picture = await createImageBitmap(await (await fetch(new URL(i.src, at))).blob());
    return `${picture.width}x${picture.height} ${i.purpose ?? 'any'}` + (`${picture.width}x${picture.height}` === i.sizes ? '' : ' wrong');
  }));
  return [m.display, new URL(m.start_url, at).href === new URL('.', location.href).href,
    new URL(m.scope, at).href === new URL('.', location.href).href, icons.sort()];
})()"""

CONFIG = "fetch('api/config').then((r) => r.json())"
KEPT = """caches.keys().then(async (names) => (await Promise.all(names.map(async (n) =>
    (await (await caches.open(n)).keys()).map((r) => new URL(r.url).pathname)))).flat())"""


async def of_the_server(port, browser):
    """What only the server's site has: addresses that are never the browser's copy."""
    async with cdp.tab(browser) as page:
        await page.call("Page.enable")
        before = await page.js(CONFIG)
        assert before["signIn"] and before["account"] is None, before
        assert await page.js("fetch('healthz').then((r) => r.text())") == "ok"
        await page.call("Page.navigate", url=f"http://127.0.0.1:{port}/signin.html")
        await page.until("!!document.querySelector('#buttons button')", "the sign-in page")
        assert await page.js("!!navigator.serviceWorker.controller && !crossOriginIsolated"), \
            "the sign-in page does not have its own headers"
        await page.click("#buttons button")
        await page.until(at("three"), "the game after signing in")
        assert await page.js("crossOriginIsolated"), "the kept page is not isolated"
        after = await page.js(CONFIG)
        assert after["account"], f"api/config is not the server's answer: {after}"
        kept = await page.js(KEPT)
        wrong = [p for p in kept if p.startswith(("/api", "/healthz", "/signin"))]
        assert "/index.html" in kept and not wrong, f"kept: {kept}"
        print("   /api/, /healthz and the sign-in page come from the server and are not kept")


async def offline(page):
    await page.call("Page.reload")
    await asyncio.sleep(1)
    await page.until(at("three"), "the site without its host")
    assert await page.js("fetch('api/config').then(() => 'answered', () => 'none')") == "none"
    print("3. with the host gone the site opens from the browser's copy")


def main():
    global BUILT
    if sys.argv[1:] not in ([], ["--server"]):
        sys.exit("usage: update_test.py [--server]")
    real = bool(sys.argv[1:])
    if real:
        BUILT = DIST / "web"
    if not (BUILT / "sw.js").is_file():
        sys.exit(f"update_test.py: run `cargo xtask {'dist' if real else 'pages'}` first")
    with cdp.scratch() as tmp:
        site, profile = Path(tmp) / "site", Path(tmp) / "profile"
        site.mkdir()
        put(site, "one")
        host = server(site, Path(tmp) / "data") if real else plain(site)
        with host as (port, end), cdp.chromium(profile) as browser:

            async def whole():
                await run(port, browser, site)
                if real:
                    await of_the_server(port, browser)
                end()
                async with cdp.tab(browser) as page:
                    await page.call("Page.enable")
                    await offline(page)

            asyncio.run(asyncio.wait_for(whole(), 180))
    print("ok")


if __name__ == "__main__":
    main()
