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
import asyncio, json, os, shutil, sys, tempfile, time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import cdp  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
BUILT = ROOT / "target" / "pages"
GAME = "#lights/w=5,h=5/update"


def put(site, name):
    """The built site in `site` under the version `name`."""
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
        server = cdp.serve(site)
        with cdp.chromium(profile) as browser:

            async def whole():
                await run(server.server_address[1], browser, site)
                server.shutdown()
                server.server_close()
                async with cdp.tab(browser) as page:
                    await page.call("Page.enable")
                    await offline(page)

            asyncio.run(asyncio.wait_for(whole(), 180))
    print("ok")


if __name__ == "__main__":
    main()
