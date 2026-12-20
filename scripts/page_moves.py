"""What a hand does beyond one click, for page_test.py: drags, the wheel, moving the view and
leaving the page, with real input events.

A part takes a `Board` and gives the line to print when it holds; it raises AssertionError when it
does not. A cell's place on screen is computed as the page fits a board; nothing is asked of web/
beyond what a visitor sees. With PAGE_SHOTS=DIR, pictures of the page are written there."""
import asyncio, base64, json, math, os
from pathlib import Path
from types import SimpleNamespace

SEED = "moves"
# The page's limits (web/app.js): the closest a board is fitted, and the wheel's speed.
FITTED_MOST, WHEEL = 72, 0.0015
CANVAS = "document.getElementById('board')"


# The box of the ink (what differs much from the canvas' corner colour; a board's paper does not), in CSS pixels, then the canvas' size.
DRAWN = f"""(() => {{
  const c = {CANVAS}, d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
  const k = c.clientWidth / c.width;
  let x0 = c.width, y0 = c.height, x1 = -1, y1 = -1;
  for (let y = 0, i = 0; y < c.height; y++) for (let x = 0; x < c.width; x++, i += 4) {{
    if (Math.abs(d[i] - d[0]) + Math.abs(d[i + 1] - d[1]) + Math.abs(d[i + 2] - d[2]) < 100) continue;
    x0 = Math.min(x0, x); x1 = Math.max(x1, x + 1); y0 = Math.min(y0, y); y1 = Math.max(y1, y + 1);
  }}
  return x1 < 0 ? null : [x0 * k, y0 * k, x1 * k, y1 * k, c.clientWidth, c.clientHeight];
}})()"""
# Buttons of the bar and the toolbar that are neither in the window nor reached by the toolbar's scroll.
LOST_BUTTONS = """[...document.querySelectorAll('#bar button, #tools button')].filter((b) => {
  if (!b.getClientRects().length) return false;
  const r = b.getBoundingClientRect(), t = b.closest('#tools');
  if (r.left < 0 || r.right > innerWidth) return true;
  if (!t) return r.top < 0 || r.bottom > innerHeight;
  const box = t.getBoundingClientRect(), y = r.top - box.top + t.scrollTop;
  return box.top < 0 || box.bottom > innerHeight || y < 0 || y + r.height > t.scrollHeight + 1;
}).map((b) => b.id || b.textContent)"""


def check(holds, what):
    if not holds:
        raise AssertionError(what)


class Board:
    """The game on screen, and where the page's camera is: the world point in the middle of the
    canvas and the pixels per world unit."""

    def __init__(self, page, site, opened, settled):
        self.page, self.site, self.opened, self.settled = page, site, opened, settled
        self.x = self.y = 0.0
        self.scale = 1.0

    async def open(self, puzzle, params, seed=SEED):
        await self.page.js(f"location.hash = {json.dumps(f'#{puzzle}/{params}/{seed}')}")
        check(await self.opened(self.page, puzzle, seed), f"#{puzzle}/{params}/{seed} did not come up")

    async def settle(self):
        await self.page.js(self.settled)

    async def loaded(self, what):
        """Wait until a new document (none that has `window.old`) shows a game, and has drawn a
        frame: a click sent before that can be lost, or land where the board no longer is."""
        await self.page.until("!window.old && document.getElementById('busy')?.hidden"
                              " && document.getElementById('status').textContent !== ''", what, 10)
        await self.settle()

    async def reload(self, what="the game after a reload"):
        await self.page.js("window.old = true")
        await self.page.call("Page.reload")
        await self.loaded(what)

    async def status(self):
        return await self.page.js("document.getElementById('status').textContent")

    async def picture(self):
        """The canvas' pixels, once two looks in a row agree."""
        last = None
        for _ in range(100):
            await self.settle()
            now = await self.page.js(f"{CANVAS}.toDataURL()")
            if now == last:
                return now
            last = now
            await asyncio.sleep(0.03)
        raise AssertionError("the board never came to rest")

    async def shot(self, name):
        if folder := os.environ.get("PAGE_SHOTS"):
            data = (await self.page.call("Page.captureScreenshot"))["data"]
            (Path(folder) / f"{name}.png").write_bytes(base64.b64decode(data))

    async def rect(self):
        return await self.page.js(f"(() => {{ const r = {CANVAS}.getBoundingClientRect();"
                                  " return [r.left, r.top, r.width, r.height]; })()")

    async def fitted(self, right, bottom, left=0):
        """Take the camera to be where the page puts it when it fits the world from (left, 0) to
        (right, bottom)."""
        _, _, w, h = await self.rect()
        margin = min(24, w * 0.04)
        self.x, self.y = (left + right) / 2, bottom / 2
        self.scale = min((w - 2 * margin) / (right - left), (h - 2 * margin) / bottom, FITTED_MOST)

    async def at(self, x, y):
        """Where the world point (x, y) is in the window; it must be on the canvas."""
        left, top, w, h = await self.rect()
        px, py = left + w / 2 + (x - self.x) * self.scale, top + h / 2 + (y - self.y) * self.scale
        check(left < px < left + w and top < py < top + h, f"({x}, {y}) is off the canvas")
        return px, py

    async def mouse(self, kind, point, **more):
        await self.page.call("Input.dispatchMouseEvent", type=kind, x=point[0], y=point[1], **more)

    async def drag(self, path, button="left", steps=12):
        """Press at the first point of `path` (window pixels), move through the rest, release."""
        held = {"left": 1, "right": 2, "middle": 4}[button]
        await self.mouse("mouseMoved", path[0])
        await self.mouse("mousePressed", path[0], button=button, buttons=held, clickCount=1)
        for a, b in zip(path, path[1:]):
            for i in range(1, steps + 1):
                point = [a[k] + (b[k] - a[k]) * i / steps for k in (0, 1)]
                await self.mouse("mouseMoved", point, button=button, buttons=held)
        await self.mouse("mouseReleased", path[-1], button=button, buttons=0, clickCount=1)
        await self.settle()

    async def click(self, x, y):
        """A left click on the world point."""
        point = await self.at(x, y)
        for kind in ("mousePressed", "mouseReleased"):
            await self.mouse(kind, point, button="left", clickCount=1)
        await self.settle()

    async def button(self, name):
        # On a narrow or low screen most buttons are in the "more" menu.
        if await self.page.js(f"document.getElementById('more-menu').contains(document.getElementById('{name}'))"):
            await self.page.click("#more")
        await self.page.click(f"#{name}")
        await self.settle()

    async def wheel(self, dx, dy, delta):
        """Turn the wheel with the pointer (dx, dy) from the middle of the canvas."""
        left, top, w, h = await self.rect()
        await self.mouse("mouseWheel", (left + w / 2 + dx, top + h / 2 + dy), deltaX=0, deltaY=delta)
        await self.settle()
        factor = math.exp(-delta * WHEEL)
        # The world point under the pointer stays there.
        self.x += dx / self.scale * (1 - 1 / factor)
        self.y += dy / self.scale * (1 - 1 / factor)
        self.scale *= factor

    async def key(self, name, code):
        for kind in ("keyDown", "keyUp"):
            await self.page.call("Input.dispatchKeyEvent", type=kind, key=name, code=name, windowsVirtualKeyCode=code)
        await self.settle()

    async def pan(self, dx, dy, space=False):
        """Move the view by dragging with the middle button, or with Space held."""
        left, top, w, h = await self.rect()
        start = (left + w / 2, top + h / 2)
        key = {"key": " ", "code": "Space", "windowsVirtualKeyCode": 32}
        if space:
            await self.page.js(f"{CANVAS}.focus()")
            await self.page.call("Input.dispatchKeyEvent", type="keyDown", **key)
        await self.drag([start, (start[0] + dx, start[1] + dy)], "left" if space else "middle")
        if space:
            await self.page.call("Input.dispatchKeyEvent", type="keyUp", **key)
        self.x -= dx / self.scale
        self.y -= dy / self.scale


async def masyu_drag(board):
    await board.open("masyu", "w=6,h=6,d=1")
    await board.fitted(6, 6)
    blank, start = await board.picture(), await board.status()
    check("no lines yet" in start, f"a new board says: {start}")
    path = [await board.at(1.5, 2.5), await board.at(4.5, 2.5), await board.at(4.5, 4.5)]
    await board.drag(path)
    drawn, lines = await board.picture(), await board.status()
    check("loose ends" in lines and drawn != blank, f"a drag over five borders drew no line: {lines}")
    await board.drag(path)
    check(await board.status() == start and await board.picture() == blank, "the same drag again did not remove the lines")
    await board.button("undo")
    check(await board.status() == lines and await board.picture() == drawn, "one Undo did not bring the lines back")
    await board.button("undo")
    check(await board.status() == start and await board.picture() == blank, "a second Undo did not take the first drag back")
    return "a Masyu drag draws lines, the same drag removes them, each is one Undo"


async def map_drag(board):
    await board.open("map", "w=8,h=8,n=10,c=4")
    await board.fitted(8, 8)
    start = await board.status()
    count = lambda status: int(status.split()[0])
    # A region that is not given: the first cell where a click colours something.
    for cell in [(x + 0.5, y + 0.5) for y in range(8) for x in range(8)]:
        await board.click(*cell)
        if await board.status() != start:
            break
    one, painted = await board.status(), await board.picture()
    check(one != start, "no click coloured a region")
    # From there along every row to another region, which a release there alone colours.
    rows = [(x, y + 0.5) for y in range(8) for x in ((0.5, 7.5) if y % 2 == 0 else (7.5, 0.5))]
    for end in [(x + 0.5, y + 0.5) for y in reversed(range(8)) for x in range(8)]:
        path = [await board.at(*point) for point in [cell, *rows[:11], end]]
        await board.drag(path)
        after = await board.status()
        if count(after) > count(one):
            break
        # Cleared or repainted nothing: the board is as it was.
        check(after == one, f"a drag from a coloured region took a colour away: {after}")
    check(count(after) == count(one) + 1, f"a drag did not colour one region: {after}")
    coloured = await board.picture()
    await board.button("undo")
    check(await board.status() == one and await board.picture() == painted, "one Undo did not take the drag back")
    # Held: nothing is coloured yet; the source is framed and the region under
    # the pointer striped (PAGE_SHOTS takes it, light and dark).
    await board.mouse("mouseMoved", path[0])
    await board.mouse("mousePressed", path[0], button="left", buttons=1, clickCount=1)
    for a, b in zip(path, path[1:]):
        for i in range(1, 13):
            point = [a[k] + (b[k] - a[k]) * i / 12 for k in (0, 1)]
            await board.mouse("mouseMoved", point, button="left", buttons=1)
    held = await board.picture()
    check(await board.status() == one and held not in (painted, coloured), "a held drag changed the board, or showed nothing")
    for theme in ("light", "dark"):
        await board.page.call("Emulation.setEmulatedMedia", features=[{"name": "prefers-color-scheme", "value": theme}])
        await board.picture()
        await board.shot(f"map-held-{theme}")
    await board.page.call("Emulation.setEmulatedMedia", features=[])
    # Back where it began: called off.
    await board.mouse("mouseMoved", path[0], button="left", buttons=1)
    await board.mouse("mouseReleased", path[0], button="left", buttons=0, clickCount=1)
    await board.settle()
    check(await board.status() == one and await board.picture() == painted, "a drag back to its start set something")
    return "a Map Coloring drag colours the one region it is released on, one Undo restores it"


async def surface(board):
    """Map Coloring on a surface with holes: the pointer frames all pieces of a region, the board stays as it is."""
    await board.open("map", "w=40,h=30,n=90,c=7,s=0,surface=holes", "demo")
    await board.fitted(40, 30)
    await board.mouse("mouseMoved", await board.at(-0.9, -0.9))
    blank, start = await board.picture(), await board.status()
    framed = {}
    for x, y in [(x + 0.5, y + 0.5) for y in (0, 29) for x in range(0, 40, 2)]:
        await board.mouse("mouseMoved", await board.at(x, y))
        framed.setdefault(await board.picture(), (x, y))
    framed.pop(blank, None)
    check(len(framed) >= 2, "no region in several pieces is framed under the pointer")
    check(await board.status() == start, "the pointer alone changed the board")
    await board.mouse("mouseMoved", await board.at(*next(iter(framed.values()))))
    for theme in ("light", "dark"):
        await board.page.call("Emulation.setEmulatedMedia", features=[{"name": "prefers-color-scheme", "value": theme}])
        await board.picture()
        await board.shot(f"map-surface-{theme}")
    await board.page.call("Emulation.setEmulatedMedia", features=[])
    await board.mouse("mouseMoved", [5, 5])
    check(await board.picture() == blank, "the frame stayed when the pointer left")
    return f"{len(framed)} regions framed under the pointer, gone when it leaves"


async def relief(board):
    """The switch Relief: the net and shading go and come back, over a reload too, and the game, its
    address, its save and its clock stay. A flat map has no such switch."""
    page, params = board.page, "w=40,h=30,n=90,c=7,s=0,surface=holes"
    await board.open("map", params, "demo")
    await board.fitted(40, 30)
    await board.mouse("mouseMoved", [5, 5])
    start = await board.status()
    # Along the lower edge, in the band: the first cell a click colours.
    for cell in [(x + 0.5, 28.5) for x in range(40)]:
        await board.click(*cell)
        if await board.status() != start:
            break
    played, address = await board.status(), await page.js("location.hash")
    check(played != start, "no click coloured a region")
    await board.mouse("mouseMoved", [5, 5])
    checked = "document.getElementById('relief')?.getAttribute('aria-checked')"
    on = await board.picture()
    await board.button("relief")
    off = await board.picture()
    check(off != on and await page.js(checked) == "false", "the switch changed nothing")
    check(await board.status() == played and await page.js("location.hash") == address, "the switch changed the game")
    await board.reload()
    check(await board.status() == played and await page.js(checked) == "false", "a reload lost the game or the choice")
    await board.mouse("mouseMoved", [5, 5])
    # The bars round a game taken up again are a little taller: its pictures are compared among themselves.
    await board.fitted(40, 30)
    off = await board.picture()
    await board.button("relief")
    on = await board.picture()
    check(on != off, "the switch changed nothing after a reload")
    await board.button("relief")
    check(await board.picture() == off, "switched off again it is another picture")
    await board.button("relief")
    check(await board.picture() == on, "switched on again it is another picture")
    note = json.loads(await page.js("localStorage['efpc.play.map'] ?? 'null'"))
    check(note is None or note["key"] == f"{params}/demo", f"the clock is of another game: {note}")
    # A held drag along the band, light and dark (for PAGE_SHOTS).
    path = [await board.at(*cell), await board.at(25.5, 28.5), await board.at(18.5, 26.5)]
    await board.mouse("mousePressed", path[0], button="left", buttons=1, clickCount=1)
    for a, b in zip(path, path[1:]):
        for i in range(1, 13):
            point = [a[k] + (b[k] - a[k]) * i / 12 for k in (0, 1)]
            await board.mouse("mouseMoved", point, button="left", buttons=1)
    for theme in ("light", "dark"):
        await page.call("Emulation.setEmulatedMedia", features=[{"name": "prefers-color-scheme", "value": theme}])
        check(await board.picture() != on, "a held drag showed nothing")
        await board.shot(f"relief-held-{theme}")
    await page.call("Emulation.setEmulatedMedia", features=[])
    await board.mouse("mouseMoved", path[0], button="left", buttons=1)
    await board.mouse("mouseReleased", path[0], button="left", buttons=0, clickCount=1)
    await board.open("map", "w=8,h=8,n=10,c=7", "flat")
    check(await page.js(checked) is None, "a flat map has the switch")
    return "Map Coloring's relief switched off and on: the game, its address and clock stay, a reload keeps the choice"


async def solid(board):
    """The switch 3D: a surface with holes as a solid, turned by the right button; a click on its
    underside colours a region, on top too; upright again and switched off all is as before."""
    page, params = board.page, "w=23,h=15,n=43,c=5,s=0,surface=round-holes"
    checked = "document.getElementById('solid')?.getAttribute('aria-checked')"
    await board.open("map", params, "demo")
    # An offer of the game saved before goes with the first save here, and the canvas would grow by its line.
    await page.js("document.getElementById('versions').style.display = 'none'")
    await board.settle()
    await board.fitted(23, 15)
    await board.mouse("mouseMoved", [5, 5])
    start, address = await board.status(), await page.js("location.hash")
    flat = await board.picture()
    check(await page.js(checked) == "false", "the solid is shown before it is asked for")
    # A picture at rest: while it moves the solid is painted in fewer pixels.
    async def rested():
        await asyncio.sleep(0.2)
        return await board.picture()
    await board.button("solid")
    upright = await rested()
    check(upright != flat and await page.js(checked) == "true", "the switch changed nothing")
    left, top, w, h = await board.rect()
    middle = (left + w / 2, top + h / 2)
    corner = (left + 8, top + 8)
    async def turn(dx, dy):
        await board.drag([middle, (middle[0] + dx, middle[1] + dy)], "right")
        await board.mouse("mouseMoved", [5, 5])
        return await rested()
    for theme in ("light", "dark"):
        await page.call("Emulation.setEmulatedMedia", features=[{"name": "prefers-color-scheme", "value": theme}])
        await rested()
        await board.shot(f"solid-upright-{theme}")
    await page.call("Emulation.setEmulatedMedia", features=[])
    tilted = await turn(90, -80)
    check(tilted != upright, "a drag with the right button did not turn the solid")
    await board.shot("solid-tilted")
    # On to the underside: half a turn in all, at 0.008 a pixel.
    under = await turn(math.pi / 0.008 - 90, 80)
    check(under not in (tilted, upright), "the solid did not turn on")
    check(await board.status() == start, "turning changed the game")
    for dx, dy in [(x, y) for y in (-200, 0, 200, 100, -100) for x in (-300, -200, -100, 100, 200, 300)]:
        await board.mouse("mouseMoved", (middle[0] + dx, middle[1] + dy))
        for kind in ("mousePressed", "mouseReleased"):
            await board.mouse(kind, (middle[0] + dx, middle[1] + dy), button="left", clickCount=1)
        await board.settle()
        if await board.status() != start:
            break
    played = await board.status()
    check(int(played.split()[0]) == int(start.split()[0]) + 1, f"no click on the underside coloured a region: {played}")
    await rested()
    await board.shot("solid-below")
    # Two clicks beside it: upright.
    for count in (1, 2):
        for kind in ("mousePressed", "mouseReleased"):
            await board.mouse(kind, corner, button="left", clickCount=count)
    await board.mouse("mouseMoved", [5, 5])
    again = await rested()
    check(again not in (upright, under), "upright again the top does not show the region coloured underneath")
    await board.button("undo")
    await board.mouse("mouseMoved", [5, 5])
    check(await rested() == upright, "after a double click and Undo it is not the upright picture")
    await board.button("redo")
    await board.button("solid")
    await board.mouse("mouseMoved", [5, 5])
    coloured = await rested()
    check(coloured != flat and await board.status() == played, "the flat board lost what was coloured underneath")
    await board.button("undo")
    await board.mouse("mouseMoved", [5, 5])
    check(await rested() == flat, "switched off it is not the flat picture of before")
    check(await page.js("location.hash") == address, "the switch is in the address")
    # Two fingers turn it; the choice of the solid is kept over a reload, the turn is not.
    await board.button("solid")
    async def fingers(kind, *points):
        await page.call("Input.dispatchTouchEvent", type=kind, touchPoints=[{"x": x, "y": y} for x, y in points])
    pair = lambda by: [(middle[0] - 40 + by, middle[1]), (middle[0] + 40 + by, middle[1])]
    before = await rested()
    await fingers("touchStart", pair(0)[0])
    await fingers("touchStart", *pair(0))
    for by in range(10, 81, 10):
        await fingers("touchMove", *pair(by))
    await fingers("touchEnd")
    check(await rested() != before and await board.status() == start, "two fingers did not turn the solid, or played")
    await board.reload()
    check(await page.js(checked) == "true", "a reload lost the choice of the solid")
    # A board too large to turn says so, and is shown flat.
    await board.open("map", "w=500,h=401,n=2000,c=5,s=0,surface=round-holes", "large")
    check(await page.js(checked) == "false", "a board too large is shown as a solid")
    await board.button("solid")
    check("200000 cells" in await board.status() and await page.js(checked) == "false", "a board too large does not say why")
    await board.open("map", "w=8,h=8,n=10,c=7", "flat")
    check(await page.js(checked) is None, "a flat map has the switch")
    await page.js("localStorage.removeItem('efpc.solid')")
    return "Map Coloring as a solid: turned by the right button, a click underneath colours the region on top too, upright and flat again as before"


async def greys(board):
    await board.open("map", "w=8,h=8,n=10,c=4", "greys")
    start = await board.picture()

    async def pixels():
        """How many of the canvas' pixels have each swatch's colour."""
        return await board.page.js(f"""(() => {{
            const c = {CANVAS}, d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data, n = {{}};
            for (let i = 0; i < d.length; i += 4) {{
                const rgb = d[i] << 16 | d[i + 1] << 8 | d[i + 2];
                n[rgb] = (n[rgb] || 0) + 1;
            }}
            return [...document.querySelectorAll('#swatches button.show')].map((b) => n[b.dataset.rgb] || 0);
        }})()""")

    await board.button("colours")
    before = await pixels()
    shown = [k for k, n in enumerate(before) if n > 100]
    check(len(shown) >= 2, f"the popup lists too few colours of the board: pixels {before}")
    gone, stays = shown[:2]
    await board.page.click(f"#swatches > :nth-child({gone + 1}) .show")
    await board.picture()
    after = await pixels()
    check(after[gone] == 0 and after[stays] == before[stays], f"one colour off: pixels {before}, then {after}")
    await board.page.click("#colour-all [data-set=all]")
    check(await board.picture() == start, "All did not bring the colours back")
    await board.button("colours")
    return "a colour switched off leaves no pixel of it on Map Coloring, the others stay, All restores"


async def triangles(board):
    """Filled triangles as the page paints them: squares of one colour, each with its right half in
    another, on black and on white. Off the cuts every pixel is exactly one of the two, on them a
    blend of both; anything else is a seam that lets the ground through."""
    wrong = await board.page.js("""(async () => {
        const { paint, css, coloursIn } = await import('./paint.js');
        const A = 0x4A8FE0, B = 0xE5564B, N = 8, f = [];
        for (let y = 0; y < N; y++) {
            f.push(1, 0, y, N, 1, A);
            for (let x = 0; x < N; x++) {
                // The right half: the right angle, the corner above or below it, the one beside it.
                const low = (x + y) % 2;
                f.push(6, x + 1, y + low, x + 1, y + 1 - low, x, y + low, B);
            }
        }
        const used = new Set();
        coloursIn(new Float32Array(f), used);
        if (used.size !== 2 || !used.has(A) || !used.has(B)) return `the colours in use: ${[...used]}`;
        const rgb = (c) => [c >> 16, c >> 8 & 255, c & 255], a = rgb(A), b = rgb(B);
        for (const ground of ['#000', '#fff']) for (const s of [7.3, 20, 33.37]) {
            const canvas = document.createElement('canvas');
            canvas.width = canvas.height = Math.round(N * s + 0.4);
            const ctx = canvas.getContext('2d', { alpha: false });
            ctx.fillStyle = ground;
            ctx.fillRect(0, 0, canvas.width, canvas.height);
            paint(ctx, new Float32Array(f), new Uint8Array(0), s, 0.4, 0.4, 1, css);
            const d = ctx.getImageData(0, 0, canvas.width, canvas.height).data, first = Math.round(0.4);
            const end = Math.round(N * s + 0.4);
            for (let py = first; py < end; py++) for (let px = first; px < end; px++) {
                const is = [0, 1, 2].map((k) => d[(py * canvas.width + px) * 4 + k]);
                const x = (px + 0.1) / s, y = (py + 0.1) / s, u = x % 1, v = y % 1;
                const past = (Math.floor(x) + Math.floor(y)) % 2 ? u + v - 1 : u - v;
                const side = Math.min(u, v, 1 - u, 1 - v) * s;
                const share = (is[0] - a[0]) / (b[0] - a[0]);
                const blend = is.every((c, k) => Math.abs(c - a[k] - share * (b[k] - a[k])) < 4);
                const off = Math.abs(past) * s > 3 && side > 1.5;
                if (!blend || share < -0.02 || share > 1.02 || (off && Math.abs(share - (past > 0)) > 0.02))
                    return `rgb(${is}) at ${px}, ${py} with ${s} pixels a cell on ${ground}`;
            }
        }
        return 'none';
    })()""")
    check(wrong == "none", f"triangles beside squares: {wrong}")
    for slopes in ("m=2", "s=3"):  # the setting's old form, for s=1, and a later one
        await board.open("map", f"w=12,h=12,n=36,c=4,{slopes}", "triangles")
        blank = await board.picture()
        await board.button("solve")
        check(await board.picture() != blank, f"Solve painted nothing on a map with slanting borders, {slopes}")
    return "triangles meet the squares beside them without a seam, and Map Coloring's slanting borders draw"


async def grey_tints(board):
    """Battleships' water and Star Battle's regions are mixed from shared colours: with those in
    grey no tinted pixel is left, in both themes, and they come back."""
    # Pixels as far from grey as a tint: the theme's own greys stay under this.
    tinted = f"""(() => {{
        const c = {CANVAS}, d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
        let n = 0;
        for (let i = 0; i < d.length; i += 4)
            n += Math.max(d[i], d[i + 1], d[i + 2]) - Math.min(d[i], d[i + 1], d[i + 2]) > 20;
        return n;
    }})()"""
    for theme in ("light", "dark"):
        await board.page.call("Emulation.setEmulatedMedia", features=[{"name": "prefers-color-scheme", "value": theme}])
        for puzzle, params in (("battleships", "w=8,h=8"), ("starbattle", "")):
            await board.open(puzzle, params, "greys")
            if puzzle == "battleships":
                # A right click marks water, which is tinted.
                await board.fitted(9, 10.6)
                await board.mouse("mousePressed", await board.at(3.5, 3.5), button="right", buttons=2, clickCount=1)
                await board.mouse("mouseReleased", await board.at(3.5, 3.5), button="right", buttons=0, clickCount=1)
            start = await board.picture()
            before = await board.page.js(tinted)
            check(before > 500, f"no tint to be seen on {puzzle}, {theme}: {before} pixels")
            await board.button("colours")
            await board.page.click("#colour-all [data-set=none]")
            await board.picture()
            after = await board.page.js(tinted)
            await board.shot(f"greys-{puzzle}-{theme}")
            await board.page.click("#colour-all [data-set=all]")
            await board.button("colours")
            check(after == 0, f"{after} of {before} tinted pixels left on {puzzle} in grey, {theme}")
            check(await board.picture() == start, f"{puzzle}'s tints did not come back, {theme}")
    await board.page.call("Emulation.setEmulatedMedia", features=[])
    return "Battleships' water and Star Battle's regions go grey with their colours and come back, light and dark"


async def grey_list(board):
    """A colour on a large board that the fitted view's sample misses is listed all the same."""
    await board.open("akari", "w=400,h=400", "greys")
    yellow = "#swatches button[data-rgb='15779134']"
    listed = f"!!document.querySelector(\"{yellow}\")"
    # The keys' frame to a cell of odd row and column, which sampling every other cell passes by.
    status = await board.status()
    right, down, enter = ("ArrowRight", 39), ("ArrowDown", 40), ("Enter", 13)
    await board.page.js(f"{CANVAS}.focus()")
    for key in (right, right, down):  # The first key only shows the frame.
        await board.key(*key)
    for _ in range(40):
        await board.key(*enter)
        if await board.status() != status:
            break
        await board.key(*right)
        await board.key(*right)
    check(await board.status() != status, "no lamp could be placed")
    await board.button("colours")
    await board.page.until(f"!document.querySelector('#swatches[data-scanning]')", "the colours of the board", 30)
    check(await board.page.js(listed), "the lamp's colour is not listed on a 400x400 board")
    await board.button("colours")
    # None, Invert and Invert twice, pressed before the scan has come to the lamp.
    pressed = f"document.querySelector(\"{yellow}\").getAttribute('aria-pressed')"
    for presses, grey in ((["none"], True), (["invert"], True), (["invert", "invert"], False), (["none", "all"], False)):
        early = await board.page.js(f"""(() => {{
            document.getElementById('colours').click();
            const early = !{listed} && !!document.querySelector('#swatches[data-scanning]')
                && !document.getElementById('colour-all').hidden;
            for (const how of {json.dumps(presses)}) document.querySelector(`#colour-all [data-set=${{how}}]`).click();
            return early;
        }})()""")
        check(early, "the lamp's colour was listed before All, None or Invert could be pressed")
        await board.page.until(f"!document.querySelector('#swatches[data-scanning]')", "the colours of the board", 30)
        now = await board.page.js(pressed)
        check(now == ("false" if grey else "true"), f"{presses} during the scan left the later colour pressed={now}")
        await board.page.click("#colour-all [data-set=all]")
        await board.button("colours")
    return "a colour on a few cells of a 400x400 board is listed among the Colours, and obeys None and Invert pressed before"


async def own_colours(board):
    """A colour of the player's own on Map Coloring, kept over a reload, and a tint that follows it."""
    new = 0xFF00C8

    async def count(rgb):
        return await board.page.js(f"""(() => {{
            const c = {CANVAS}, d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
            let n = 0;
            for (let i = 0; i < d.length; i += 4) n += (d[i] << 16 | d[i + 1] << 8 | d[i + 2]) === {rgb};
            return n;
        }})()""")

    async def choose(rgb):
        await board.page.js(f"""(() => {{
            const input = document.querySelector("#swatches [data-rgb='{rgb}'] input");
            input.value = '#{new:06x}';
            input.dispatchEvent(new Event('input', {{ bubbles: true }}));
        }})()""")
        await board.picture()

    async def reload(puzzle):
        await board.page.js("window.old = true")
        await board.page.call("Page.reload")
        await board.page.until("!window.old", "the page reloaded")
        check(await board.opened(board.page, puzzle, "greys"), f"{puzzle} did not come back")

    await board.open("map", "w=8,h=8,n=10,c=4", "greys")
    start = await board.picture()
    await board.button("colours")
    listed = await board.page.js("[...document.querySelectorAll('#swatches > div')].map((s) => +s.dataset.rgb)")
    old = None
    for rgb in listed:
        if await count(rgb) > 100:
            old = rgb
            break
    check(old is not None, f"no listed colour is on the board: {listed}")
    await choose(old)
    check(await count(old) == 0 and await count(new) > 100, "the chosen colour did not replace the old on the board")
    show = f"#swatches [data-rgb='{old}'] .show"
    await board.page.click(show)
    await board.picture()
    check(await count(new) == 0, "a colour switched to grey still shows the chosen one")
    await board.page.click(show)
    await reload("map")
    await board.picture()
    check(await count(old) == 0 and await count(new) > 100, "the chosen colour was not kept over a reload")
    await board.button("theme")
    await board.picture()
    check(await count(new) == 0, "a colour chosen in one theme shows in the other")
    await board.button("theme")
    await board.button("colours")
    await board.page.click(f"#swatches [data-rgb='{old}'] button:last-child")
    check(await board.picture() == start and await count(new) == 0, "Reset did not bring the old colour back")
    await choose(old)
    await board.page.click("#colour-all [data-set=reset]")
    check(await board.picture() == start, "Reset all did not bring the old colour back")
    await board.button("colours")
    # Battleships' water is a quarter of colour 2: with that changed, no bluish pixel is left.
    await board.open("battleships", "w=8,h=8", "own")
    await board.fitted(9, 10.6)
    await board.mouse("mousePressed", await board.at(3.5, 3.5), button="right", buttons=2, clickCount=1)
    await board.mouse("mouseReleased", await board.at(3.5, 3.5), button="right", buttons=0, clickCount=1)
    await board.picture()
    # A quarter of the colour over the theme's cell, and of pink over it.
    dark = await board.page.js("matchMedia('(prefers-color-scheme: dark)').matches")
    water, pink = (0x2D4058, 0x5A1C52) if dark else (0xD1E3F7, 0xFFBFF1)
    await board.button("colours")
    check(await count(water) > 500, "no water to be seen")
    await choose(0x4A8FE0)
    left, now = await count(water), await count(pink)
    await board.page.click("#colour-all [data-set=reset]")
    await board.button("colours")
    await board.page.js("localStorage.removeItem('efpc.theme'); delete document.documentElement.dataset.theme")
    check(left == 0 and now > 500, f"the water did not follow its colour: {left} old pixels, {now} new")
    return ("a chosen colour replaces the old on Map Coloring, gives way to grey, holds over a reload and in its theme "
            "only, Reset and Reset all undo it, and Battleships' water follows")


async def open_space(board):
    # Six points on a circle of radius 5 about (6, 6), the first at (11, 6); the square is 12 wide.
    await board.open("untangle", "n=6,space=open")
    await board.fitted(12, 12)
    before = await board.status()
    home, away = (11, 6), (-7, 3)
    await board.wheel(0, 0, 200)
    await board.drag([await board.at(*home), await board.at(*away)])
    after = await board.status()
    check(after != before, f"dragging a point out of the square changed nothing: {after}")
    await board.button("fit")
    # An open space is fitted around the square and a unit around every point.
    await board.fitted(12, 12, away[0] - 1)
    fitted = await board.picture()
    await board.shot("untangle-away")
    await board.wheel(150, -100, -500)
    await board.pan(-220, 130)
    await board.pan(90, -40, space=True)
    await board.wheel(0, 0, 900)
    check(await board.picture() != fitted, "the wheel and the drags did not move the view")
    check(await board.status() == after, "moving the view changed the game")
    await board.button("fit")
    await board.fitted(12, 12, away[0] - 1)
    check(await board.picture() == fitted, "Fit after moving the view shows another picture than before")
    await board.drag([await board.at(*away), await board.at(*home)])
    back = await board.status()
    check(back == before, f"the point is not where it was put: dragged home from there, {back!r}, not {before!r}")
    return (f"Planar Untangle keeps a point dragged out of the square through zoom, pan and Fit "
            f"({before.rstrip('.')}, {after.rstrip('.')} with it out, and back)")


async def carried_out(board):
    await board.open("untangle", "n=6,space=open", "carried")
    await board.fitted(12, 12)
    before = await board.status()

    async def colour(point):
        left, top, _, _ = await board.rect()
        return await board.page.js(f"""(() => {{
            const c = {CANVAS}, k = c.width / c.getBoundingClientRect().width;
            const d = c.getContext('2d').getImageData(({point[0] - left}) * k, ({point[1] - top}) * k, 1, 1).data;
            return d[0] << 16 | d[1] << 8 | d[2];
        }})()""")

    # Six points on a circle of radius 5 about (6, 6); the square is 12 wide.
    home, away, still = (11, 6), (-5, 3), (1, 6)
    accent = await colour(await board.at(*home))

    async def placed(there, not_there, what):
        check(await colour(await board.at(*there)) == accent, f"{what}: the point is not at {there}")
        if not_there:
            check(await colour(await board.at(*not_there)) != accent, f"{what}: the point is still at {not_there}")

    await board.drag([await board.at(*home), await board.at(*away)])
    out = await board.status()
    check(out != before, f"dragging a point out of the square changed nothing: {out}")
    await placed(away, home, "dragged out")
    # Close in on the middle until the point is out of view, then back out and over to it.
    await board.wheel(0, 0, -900)
    await board.wheel(0, 0, 1200)
    await board.pan(150, 20)
    await placed(away, home, "zoomed and panned")
    await board.drag([await board.at(*away), await board.at(*home)])
    check(await board.status() == before, f"brought back, the status says {await board.status()!r}, not {before!r}")
    await placed(home, away, "brought back")
    await board.button("undo")
    check(await board.status() == out, "Undo did not take the point out again")
    await placed(away, home, "one Undo")
    await board.button("undo")
    check(await board.status() == before, "a second Undo did not take the point home")
    await placed(home, away, "two Undos")

    # Carried to the left edge and held there.
    await board.button("fit")
    await board.fitted(12, 12)
    left, top, w, h = await board.rect()

    async def shift():
        """How far right of its fitted place the still point is, in window pixels."""
        await board.settle()
        x, y = await board.at(*still)
        # A column that has the colour 3 px above and below too is in a point (9 px across, so 4 px is its
        # very rim and a bar a row taller loses it): the carried lines are thin and slanted.
        return await board.page.js(f"""(() => {{
            const c = {CANVAS}, r = c.getBoundingClientRect(), k = c.width / r.width;
            const rows = [-3, 0, 3].map((d) => c.getContext('2d').getImageData(0, ({y - top} + d) * k, c.width, 1).data);
            const has = (i) => rows.every((row) => (row[4 * i] << 16 | row[4 * i + 1] << 8 | row[4 * i + 2]) === {accent});
            let a = 0;
            while (a < c.width && !has(a)) a++;
            let b = a;
            while (b < c.width && has(b)) b++;
            return (a + b) / 2 / k + r.left;
        }})()""") - x

    held = {"button": "left", "buttons": 1}
    start = await board.at(*home)
    edge = (left + 8, (await board.at(6, 3))[1])
    await board.mouse("mouseMoved", start)
    await board.mouse("mousePressed", start, clickCount=1, **held)
    await board.mouse("mouseMoved", edge, **held)
    await asyncio.sleep(0.4)
    early = await shift()
    await board.shot("untangle-carried")
    await asyncio.sleep(0.4)
    late = await shift()
    check(early > 40 and late > early + 40, f"at the edge the view moved {early:.0f} px, then {late:.0f} px")
    inside = (left + w / 2, edge[1])
    await board.mouse("mouseMoved", inside, **held)
    stopped = await shift()
    await asyncio.sleep(0.3)
    check(abs(await shift() - stopped) < 1, "the view went on moving with the pointer back inside")
    await board.mouse("mouseMoved", edge, **held)
    await asyncio.sleep(0.3)
    await board.mouse("mouseReleased", edge, button="left", buttons=0, clickCount=1)
    released = await shift()
    check(released > stopped + 40, "at the edge again the view did not move")
    await asyncio.sleep(0.3)
    check(abs(await shift() - released) < 1, "the view went on moving after the release")
    board.x -= released / board.scale
    there = (board.x + (edge[0] - left - w / 2) / board.scale, board.y + (edge[1] - top - h / 2) / board.scale)
    check(there[0] < -3, f"the point was left at {there}, not well outside the square")
    await placed(there, None, "released at the edge")
    await board.button("undo")
    check(await board.status() == before, "Undo did not take the point back from the edge")
    return ("a Planar Untangle point dragged out of the square is brought back after zoom and pan, Undo returns it; "
            f"held at the edge the view follows ({released:.0f} px), and stops")


async def pan_and_zoom(board):
    await board.open("lights", "w=5,h=5")
    await board.fitted(5, 5)
    blank, start = await board.picture(), await board.status()
    cell = (1.5, 3.5)
    await board.click(*cell)
    pressed, status = await board.picture(), await board.status()
    check(status != start and pressed != blank, f"a click pressed nothing: {status}")
    await board.button("undo")
    await board.wheel(120, -80, -400)
    await board.wheel(-60, 40, -300)
    await board.pan(110, -90)
    check(await board.picture() != blank, "the wheel and the drag did not move the view")
    await board.click(*cell)
    check(await board.status() == status, f"zoomed and moved, the click says {await board.status()!r}, not {status!r}")
    await board.button("fit")
    check(await board.picture() == pressed, "zoomed and moved, the click pressed another cell")
    return "zoomed and panned, a click acts on the cell under the pointer (Lights Off)"


async def touch(board, *path, steps=8):
    """One finger down at the first point of `path`, through the rest, and up."""
    async def send(kind, points):
        await board.page.call("Input.dispatchTouchEvent", type=kind,
                              touchPoints=[{"x": x, "y": y} for x, y in points])

    await send("touchStart", [path[0]])
    for a, b in zip(path, path[1:]):
        for i in range(1, steps + 1):
            await send("touchMove", [[a[k] + (b[k] - a[k]) * i / steps for k in (0, 1)]])
    await send("touchEnd", [])
    await board.settle()


async def drag_to_pan(board):
    await board.open("lights", "w=5,h=5", "hand")
    await board.fitted(5, 5)
    blank, start = await board.picture(), await board.status()
    undo = "document.getElementById('undo').disabled"
    pressed = "document.getElementById('hand').getAttribute('aria-pressed')"

    async def untouched(what):
        check(await board.status() == start and await board.page.js(undo), f"{what} reached the game")

    async def moved(by, path, what):
        before = await board.picture()
        await by(path)
        board.x -= (path[-1][0] - path[0][0]) / board.scale
        board.y -= (path[-1][1] - path[0][1]) / board.scale
        check(await board.picture() != before, f"{what} did not move the view")
        await untouched(what)
        # The camera is where the drag says: the cell clicked there is the one under the pointer.
        await board.button("fit")
        await board.fitted(5, 5)
        check(await board.picture() == blank, f"Fit after {what} shows another board")

    mouse = lambda path: board.drag(path)
    finger = lambda path: touch(board, *path)
    for by, name in ((mouse, "a mouse drag"), (finger, "a finger drag")):
        # From beside the board, across it.
        await moved(by, [await board.at(-1, 2.5), await board.at(3.5, 3.5)], f"{name} from beside the board")
    await board.button("hand")
    check(await board.page.js(pressed) == "true", "the hand button does not show that it is on")
    for by, name in ((mouse, "a mouse drag"), (finger, "a finger drag")):
        await moved(by, [await board.at(1.5, 1.5), await board.at(3.5, 4.5)], f"{name} on the board, hand on")
    await board.click(2.5, 2.5)
    await untouched("a click, hand on,")
    await touch(board, await board.at(2.5, 2.5))
    await untouched("a tap, hand on,")
    await board.page.js(f"{CANVAS}.focus()")
    await board.page.call("Input.dispatchKeyEvent", type="keyDown", key="h", code="KeyH", text="h")
    await board.page.call("Input.dispatchKeyEvent", type="keyUp", key="h", code="KeyH")
    check(await board.page.js(pressed) == "false", "the h key did not switch the hand off")
    for by, name in ((mouse, "a mouse drag"), (finger, "a finger drag")):
        # From a cell to beside the board: the cell is pressed and the view stays.
        await by([await board.at(1.5, 1.5), await board.at(-1, 1.5)])
        check(await board.status() != start, f"hand off, {name} on the board did not play")
        await board.button("undo")
        check(await board.picture() == blank, f"hand off, {name} on the board moved the view")
    return "a drag from beside the board, or any drag with the hand on, pans and makes no move; otherwise it plays"


async def hold(board, point):
    """One finger pressed and held past the long-press time."""
    await board.page.call("Input.dispatchTouchEvent", type="touchStart", touchPoints=[{"x": point[0], "y": point[1]}])
    await asyncio.sleep(0.7)
    await board.page.call("Input.dispatchTouchEvent", type="touchEnd", touchPoints=[])
    await board.settle()


async def right_drag_by_touch(board):
    """A long press holds the right button where the puzzle's right button drags; elsewhere it clicks."""
    page = board.page

    async def send(kind, *points):
        await page.call("Input.dispatchTouchEvent", type=kind, touchPoints=[{"x": x, "y": y} for x, y in points])

    async def inputs():
        """What the game was told since the last look: [kind, button, x, y] each."""
        return await page.js("window.told.splice(0)")

    async def press(point):
        """One finger down until the long press reaches the game."""
        await inputs()
        await send("touchStart", point)
        await page.until("window.told.length > 0", "a long press", 5)

    async def long_drag(path):
        await press(path[0])
        for a, b in zip(path, path[1:]):
            for i in range(1, 9):
                await send("touchMove", [a[k] + (b[k] - a[k]) * i / 8 for k in (0, 1)])
        await send("touchEnd")
        await board.settle()
        return await inputs()

    async def undone(blank, what):
        await board.button("undo")
        check(await board.picture() == blank, f"one Undo did not take {what} back")

    kinds = lambda told: [t[:2] for t in told]
    click = [[0, 1], [2, 1]]
    try:
        await page.call("Emulation.setDeviceMetricsOverride", width=390, height=844, deviceScaleFactor=1, mobile=True)
        await page.until("innerWidth === 390", "a narrow screen", 10)
        await page.js("""import('./engine.js').then(({ Engine }) => {
          const pointer = Engine.prototype.pointer;
          window.told = [];
          window.untold = () => { Engine.prototype.pointer = pointer; };
          Engine.prototype.pointer = function (...input) { window.told.push(input); return pointer.apply(this, input); };
        })""")

        # Three cells, against three right clicks of the mouse.
        await board.open("hitori", "w=6,h=6", "touch")
        await board.fitted(6, 6)
        blank = await board.picture()
        cells = [await board.at(x + 0.5, 1.5) for x in (1, 2, 3)]
        for cell in cells:
            await board.drag([cell, cell], "right")
        three = await board.picture()
        for _ in cells:
            await board.button("undo")
        check(await board.picture() == blank, "Undo did not take the right clicks back")
        told = kinds(await long_drag([cells[0], cells[2]]))
        check(told[0] == [0, 1] and told[-1] == [2, 1] and len(told) > 3 and all(t == [1, 1] for t in told[1:-1]),
              f"a long press and drag told the game {told}")
        check(await board.picture() == three, "a long press and drag over three cells did not mark the three")
        await undone(blank, "the touch drag")

        # Beam Sums: a lantern with room to its right, found with the mouse.
        await board.open("beamsums", "w=6,h=6,diff=easy", "touch")
        await board.fitted(6, 6)
        blank = await board.picture()
        for cell in [(x + 0.5, y + 0.5) for y in range(6) for x in range(3)]:
            path = [await board.at(*cell), await board.at(cell[0] + 1, cell[1]), await board.at(cell[0] + 3, cell[1])]
            await board.drag(path, "right")
            crossed = await board.picture()
            if crossed != blank:
                break
        check(crossed != blank, "no right drag crossed a way off")
        await undone(blank, "the mouse's drag")
        await long_drag(path)
        check(await board.picture() == crossed, "a long press and drag did not cross off what the mouse's right drag does")
        for theme in ("light", "dark"):
            await page.call("Emulation.setEmulatedMedia", features=[{"name": "prefers-color-scheme", "value": theme}])
            await board.picture()
            await board.shot(f"touch-right-drag-{theme}")
        await page.call("Emulation.setEmulatedMedia", features=[])
        await undone(blank, "the touch drag")
        # A long press that only trembles is a right click where it began.
        await board.drag([path[0], path[0]], "right")
        turned = await board.picture()
        check(turned != blank, "a right click turned no lantern")
        await undone(blank, "the right click")
        told = await long_drag([path[0], (path[0][0] + 5, path[0][1])])
        check(kinds(told) == click and told[0][2:] == told[1][2:], f"a long press alone told the game {told}")
        check(await board.picture() == turned, "a long press alone is not the right click")
        await undone(blank, "the long press")

        # A second finger lets go of the button where the first one is, and then both move the view.
        for moved in (False, True):
            await press(path[0])
            first = path[1] if moved else path[0]
            if moved:
                await send("touchMove", first)
            second = (first[0] + 40, first[1] + 120)
            await send("touchStart", first, second)
            await send("touchMove", first, (second[0] + 40, second[1] + 80))
            await send("touchMove", first, (second[0] + 60, second[1] + 120))
            await send("touchEnd")
            await board.settle()
            told = await inputs()
            check(kinds(told) == ([[0, 1], [1, 1], [2, 1]] if moved else click) and told[-1][2:] == told[-2 if moved else 0][2:],
                  f"a second finger during a held right {'drag' if moved else 'press'} told the game {told}")
            await board.button("undo")
            check(await board.picture() != blank, "two fingers did not zoom")
            await board.button("fit")
            check(await board.picture() == blank, "Undo and Fit did not bring the board back")
        await touch(board, path[0])
        check(kinds(await inputs()) == [[0, 0], [2, 0]], "a tap after the two fingers is not a click")
        await undone(blank, "the tap")

        # Lights Off does not ask for it: one right click, at once, and the finger's way is ignored.
        await board.open("lights", "w=5,h=5", "touch")
        await board.fitted(5, 5)
        told = await long_drag([await board.at(1.5, 1.5), await board.at(3.5, 1.5)])
        check(kinds(told) == click and told[0][2:] == told[1][2:], f"Lights Off: a long press and drag told the game {told}")
    finally:
        await page.js("window.untold?.()")
        await page.call("Emulation.setEmulatedMedia", features=[])
        await page.call("Emulation.clearDeviceMetricsOverride")
    return "a long press drags with the right button where that does something, a second finger ends it; elsewhere it is one right click"


async def beside_the_board(board):
    # Gems slides towards a click however far off it is, so the page must not pass one on.
    await board.open("gems", "w=10,h=8", "beside")
    await board.fitted(10, 8)
    # Room beside the board on every side.
    await board.wheel(0, 0, 300)
    blank, start = await board.picture(), await board.status()

    async def nothing(what):
        check(await board.status() == start and await board.page.js("document.getElementById('undo').disabled")
              and await board.picture() == blank, f"{what} beside the board did something")

    for point in [(-0.6, 4), (10.6, 4), (5, -0.6), (5, 8.6)]:
        await board.click(*point)
        await nothing("a click")
        await touch(board, await board.at(*point))
        await nothing("a tap")
    beside = await board.at(-0.8, 4)
    await board.drag([beside, beside], "right")
    await nothing("a right click")
    await hold(board, beside)
    await nothing("a long-press")
    # Mouse: under 4 px is a click, more is a drag. Touch: under 8 px.
    short = lambda by: [beside, (beside[0] + by, beside[1])]
    await board.drag(short(3))
    await nothing("a mouse drag of 3 px")
    await touch(board, *short(6))
    await nothing("a finger drag of 6 px")
    for drag, by, name in ((board.drag, 6, "a mouse drag"), (lambda path: touch(board, *path), 12, "a finger drag")):
        await drag(short(by))
        check(await board.picture() != blank and await board.status() == start, f"{name} of {by} px did not only pan")
        await board.button("fit")
        await board.fitted(10, 8)
        await board.wheel(0, 0, 300)
        check(await board.picture() == blank, "the view did not come back")
    return "beside the board a click, tap, right click or long-press does nothing; a longer drag only pans"


async def the_hand(board):
    await board.open("slither", "w=5,h=5", "hand")
    await board.fitted(5, 5)
    blank = await board.picture()
    undo = "document.getElementById('undo').disabled"
    active = "document.activeElement.id"
    pressed = "document.getElementById('hand').getAttribute('aria-pressed')"
    # Just outside the border is still the line on it.
    await board.click(2.5, -0.15)
    check(not await board.page.js(undo), "a click just outside the border drew no line")
    await board.button("undo")
    # On the line under the first cell's top.
    edge = await board.at(2.5, 1)
    await hold(board, edge)
    check(not await board.page.js(undo), "hand off, a long-press marked nothing")
    await board.button("undo")
    check(await board.picture() == blank, "Undo did not take the mark back")

    button = await board.page.js("(() => { const r = document.getElementById('hand').getBoundingClientRect();"
                                 " return [r.left + r.width / 2, r.top + r.height / 2]; })()")

    async def switched(to, focus, what):
        await board.settle()
        check(await board.page.js(pressed) == to, f"{what} did not switch the hand")
        check(await board.page.js(active) == focus, f"after {what} the focus is on {await board.page.js(active)!r}")

    await board.drag([button, button])
    await switched("true", "board", "a click on the hand")
    for what, act in (("a tap", lambda: touch(board, edge)), ("a long-press", lambda: hold(board, edge)),
                      ("a right click", lambda: board.drag([edge, edge], "right"))):
        await act()
        check(await board.page.js(undo) and await board.picture() == blank, f"hand on, {what} did something")
    await board.shot("hand_on")
    await touch(board, button)
    await switched("false", "board", "a tap on the hand")
    await board.page.js("document.getElementById('hand').focus()")
    for to in ("true", "false"):
        enter = {"key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13}
        await board.page.call("Input.dispatchKeyEvent", type="keyDown", text="\r", **enter)
        await board.page.call("Input.dispatchKeyEvent", type="keyUp", **enter)
        await switched(to, "hand", "Enter on the hand")
    return "with the hand on nothing is pressed; a click or tap on it gives the board the focus, Enter keeps it"


async def leaving(board):
    page = board.page
    await board.open("lights", "w=5,h=5", "leaving")
    for turn in range(20):
        away = turn < 10
        how = "leaving for another page" if away else "a reload"
        await board.fitted(5, 5)
        before = await board.status()
        await board.click(turn % 5 + 0.5, turn // 5 % 5 + 0.5)
        moved = await board.status()
        check(moved != before, f"a click pressed nothing: {moved} (try {turn + 1}, board at {await board.rect()})")
        if away:
            await page.call("Page.navigate", url="about:blank")
            await page.call("Page.navigate", url=board.site)
            await board.loaded(f"the game after {how}")
        else:
            await board.reload(f"the game after {how}")
        check(await board.status() == moved, f"a move was lost by {how} (try {turn % 10 + 1}): "
              f"{await board.status()!r}, not {moved!r}")
    return "a move made just before leaving the page or reloading it is there again (10 times each)"


async def first_visit(board):
    page = board.page
    async def visit(stored):
        """Open #pipes with an empty store but for `stored`; the parameters the address then shows."""
        await page.call("Page.navigate", url="about:blank")
        origin = board.site.rstrip("/")
        await page.call("Storage.clearDataForOrigin", origin=origin, storageTypes="all")
        # Put there before the page's own scripts run.
        script = None
        if stored is not None:
            source = f"localStorage.setItem('efpc.params.pipes', {json.dumps(stored)})"
            script = (await page.call("Page.addScriptToEvaluateOnNewDocument", source=source))["identifier"]
        await page.call("Page.navigate", url=f"{board.site}#pipes")
        check(await board.opened(page, None), "#pipes did not come up")
        if script is not None:
            await page.call("Page.removeScriptToEvaluateOnNewDocument", identifier=script)
        return await page.js("location.hash.split('/')[1]")

    first = await visit(None)
    check("w=5,h=5" in first and "unique=on" in first, f"a first visit to Pipes opened {first}, not its first preset")
    used = await visit("w=7,h=6,wrap=off,unique=off")
    check("w=7,h=6" in used and "unique=off" in used, f"stored parameters were not used: {used}")
    bad = await visit("nothing=1")
    check(bad == first, f"stored parameters that say nothing opened {bad}, not {first}")
    return "a first visit opens a puzzle's first preset; stored parameters are used"


async def undo_tree(board):
    page = board.page
    await board.open("lights", "w=5,h=5", "tree")
    await board.fitted(5, 5)
    rows = """[...document.querySelectorAll('#tree-list [data-node]')].map((row) =>
        [row.textContent, row.getAttribute('aria-selected') === 'true', row.classList.contains('path')])"""
    hidden = "document.getElementById('tree-menu').hidden"

    async def pick(label):
        """Click the row with this label."""
        await page.js(f"""[...document.querySelectorAll('#tree-list [data-node]')]
            .find((row) => row.textContent === {json.dumps(label)}).id = 'wanted'""")
        await page.click("#wanted")
        await board.settle()

    async def seen():
        return await board.picture(), await board.status()

    await board.click(0.5, 0.5)
    one = await seen()
    await board.click(1.5, 0.5)
    await board.click(2.5, 0.5)
    old = await seen()
    await board.button("undo")
    await board.button("undo")
    check(await seen() == one, "two undos do not lead back to the first move")
    await board.click(4.5, 4.5)
    new = await seen()
    await board.button("tree")
    check(await page.js(rows) == [["Start", False, True], ["r1c1 pressed", False, True], ["r5c5 pressed", True, True],
                                  ["r1c2 pressed", False, False], ["r1c3 pressed", False, False]],
          f"the tree after a move made over two undone: {await page.js(rows)}")
    await board.shot("undo-tree")
    await pick("r1c3 pressed")
    check(await seen() == old, "choosing the end of the old branch does not bring its board back")
    check(not await page.js(hidden), "choosing a move closed the tree")
    # The tree follows the buttons, and redo the branch last left.
    await board.button("undo")
    check([row[1] for row in await page.js(rows)].index(True) == 3, "the tree does not follow Undo")
    await board.button("undo")
    await board.button("redo")
    await board.button("redo")
    check(await seen() == old, "redo does not follow the branch last left")
    await pick("r5c5 pressed")
    check(await seen() == new, "choosing the new branch does not bring its board back")
    # By keys: up to the first move. The game gets none of them.
    await page.js("document.getElementById('tree-list').focus()")
    await board.key("ArrowUp", 38)
    await board.key("Enter", 13)
    check(await seen() == one, "the arrow keys and Enter do not lead to the first move")
    await board.key("Escape", 27)
    check(await page.js(hidden), "Escape does not close the tree")
    # It is saved, with where the game is in it.
    await asyncio.sleep(1.5)
    await board.reload()
    check(await seen() == one, "the game after a reload is not where it was in the tree")
    await board.button("tree")
    check([row[1] for row in await page.js(rows)] == [False, True, False, False, False], "a reload lost the tree")
    await board.button("redo")
    check(await seen() == new, "after a reload redo does not follow the branch last left")
    # A long one: only what is in view is made.
    await board.open("nonogram", "w=60,h=50", "tree")
    await board.button("solve")
    await board.button("tree")
    count = await page.js("Number(document.querySelector('#tree-list [data-node]').getAttribute('aria-setsize'))")
    made = await page.js("document.querySelectorAll('#tree-list [data-node]').length")
    last = await page.js("document.querySelector('#tree-list [aria-selected=true]')?.textContent")
    check(count > 500 and made < 40, f"{made} rows made for a tree of {count}")
    check(last == f"Solve, {count - 1} of {count - 1}", f"the tree does not open at the last step, but at {last}")
    await board.key("Escape", 27)
    return "a move after an undo starts a branch, the tree shows both and goes to either, by mouse and by keys, also after a reload"


async def narrow_screens(board):
    page = board.page
    puzzles = [("slither", "w=7,h=7"), ("nonogram", "w=30,h=10"), ("untangle", "n=10")]
    try:
        for width in (390, 320):
            await page.call("Emulation.setDeviceMetricsOverride", width=width, height=844, deviceScaleFactor=1,
                            mobile=True)
            for puzzle, params in puzzles:
                what = f"{puzzle} at {width} px"
                await board.open(puzzle, params, f"narrow{width}")
                await board.picture()
                wide = await page.js("[innerWidth, document.documentElement.scrollWidth]")
                check(wide == [width, width], f"{what}: the page is {wide} px wide")
                left, _, w, _ = await board.rect()
                check(left >= 0 and left + w <= width, f"{what}: the canvas runs past the window")
                seen = await page.js(DRAWN)
                check(seen is not None, f"{what}: nothing is drawn")
                x0, y0, x1, y1, cw, ch = seen
                margin = min(24, cw * 0.04) / 2
                check(x0 >= margin and y0 >= margin and x1 <= cw - margin and y1 <= ch - margin,
                      f"{what}: the board ({x0}, {y0})..({x1}, {y1}) does not fit the canvas of {cw}x{ch}")
                check(x1 - x0 > 0.6 * cw or y1 - y0 > 0.6 * ch, f"{what}: the board is not fitted, only {seen}")
                lost = await page.js(LOST_BUTTONS)
                check(lost == [], f"{what}: buttons out of reach: {lost}")
                await board.shot(f"narrow_{puzzle}_{width}")
    finally:
        await page.call("Emulation.clearDeviceMetricsOverride")
        await board.settle()
    return "at 390 and 320 px no page runs wide, a fresh board is wholly in the canvas, every button in reach"


# Bars on screen, the canvas' height, where undo is, and whether the browser is in full screen.
FULL = """[['bar', 'foot'].filter((id) => document.getElementById(id).getClientRects().length).length,
  document.getElementById('board').clientHeight, document.getElementById('undo').parentElement.id,
  !!document.fullscreenElement]"""


async def full_screen(board):
    """Full screen: the bars go, the board is fitted to the room, and Escape or the button bring them back."""
    page = board.page
    try:
        for width, height in [(1280, 800), (390, 844), (844, 390)]:
            what = f"full screen at {width}x{height}"
            await page.call("Emulation.setDeviceMetricsOverride", width=width, height=height, deviceScaleFactor=1,
                            mobile=width < 1000)
            await board.open("slither", "w=7,h=7", f"full{width}")
            before = await board.picture()
            bars, tall, home, _ = await page.js(FULL)
            check(bars == 2 and home != "float", f"{what}: before, {[bars, home]}")
            for way_out in ("Escape", "leave-full"):
                await board.button("full")
                await board.picture()
                bars, full, home, _ = await page.js(FULL)
                check(bars == 0 and home == "float", f"{what}: bars {bars}, undo in {home}")
                check(full > tall, f"{what}: the canvas is {full} high, was {tall}")
                _, y0, _, y1, _, ch = seen = await page.js(DRAWN)
                await board.fitted(7, 7)
                await board.click(3.5, 3)
                await board.picture()
                await board.shot(f"full_{width}")
                check(y0 >= 0 and y1 <= ch and (y1 - y0 > 0.6 * ch or seen[2] - seen[0] > 0.6 * seen[4]),
                      f"{what}: not refitted, {seen}")
                check(await page.js("!document.getElementById('undo').disabled"), f"{what}: a click made no move")
                await board.button("undo")
                check(await page.js("document.getElementById('undo').disabled"), f"{what}: undo did nothing")
                if way_out == "Escape":
                    await board.key("Escape", 27)
                else:
                    await board.button("leave-full")
                await board.picture()
                bars, back, home, native = await page.js(FULL)
                check(bars == 2 and home != "float" and back == tall and not native,
                      f"{what}: after {way_out}: bars {bars}, height {back} of {tall}, undo in {home}, {native}")
        check(await page.js(LOST_BUTTONS) == [], f"{what}: buttons out of reach")
        # The menu: there on a small screen, its buttons work, a press on the board only closes it.
        await page.click("#more")
        await board.settle()
        small = await page.js("[...document.querySelectorAll('#more-menu button')].filter((b) => "
                              "b.getBoundingClientRect().height < 40).map((b) => b.id || b.textContent)")
        check(small == [], f"the menu's targets under 40 px: {small}")
        await board.shot("more_menu")
        await page.click("#board")
        await board.settle()
        check(await page.js("document.getElementById('more-menu').hidden && document.getElementById('undo').disabled"),
              "a press on the board did not just close the menu")
    finally:
        # A failure must not leave the page in full screen for the parts after this one.
        await page.js("document.getElementById('leave-full').click()")
        await page.call("Emulation.clearDeviceMetricsOverride")
        await board.settle()
    check(await page.js("document.getElementById('more-menu').childElementCount === 0"
                        " && !!document.getElementById('theme').closest('.group')"), "the menu's buttons are not back")
    return "full screen hides the bars, refits, takes a move and is left by Escape or its button; the menu holds 40 px"


# The ink of the canvas' middle `w` by `h` CSS pixels, as points from its corner (one pixel a CSS pixel).
MIDDLE = f"""((w, h) => {{
  const c = {CANVAS}, x = c.getContext('2d'), paper = x.getImageData(0, 0, 1, 1).data;
  const d = x.getImageData(Math.floor((c.width - w) / 2), Math.floor((c.height - h) / 2), w, h).data;
  const ink = [];
  for (let i = 0; i < d.length; i += 4) {{
    if (Math.abs(d[i] - paper[0]) + Math.abs(d[i + 1] - paper[1]) + Math.abs(d[i + 2] - paper[2]) >= 100) ink.push([i / 4 % w, Math.floor(i / 4 / w)]);
  }}
  return ink;
}})"""


def strays(a, b, w, h):
    """How many points of `a`, away from the edges, have none of `b` within 2 pixels."""
    near = {(x + i, y + j) for x, y in b for i in range(-2, 3) for j in range(-2, 3)}
    return sum((x, y) not in near for x, y in a if 3 <= x < w - 3 and 3 <= y < h - 3)


async def turned(board):
    """A fitted view is fitted again when the screen turns; a zoomed one keeps its centre and scale."""
    page = board.page

    async def turn(width, height):
        await page.call("Emulation.setDeviceMetricsOverride", width=width, height=height, deviceScaleFactor=1,
                        mobile=True)
        await page.until(f"innerWidth === {width} && innerHeight === {height}", f"a {width}x{height} screen", 10)
        await board.picture()

    async def size():
        return await page.js(f"[{CANVAS}.width, {CANVAS}.height]")

    try:
        for puzzle, params in [("slither", "w=7,h=7"), ("nonogram", "w=30,h=10"), ("untangle", "n=10")]:
            await turn(390, 844)
            await board.open(puzzle, params, "turned")
            for width, height in [(844, 390), (390, 844)]:
                what = f"{puzzle} turned to {width}x{height}"
                await turn(width, height)
                seen = await page.js(DRAWN)
                await board.shot(f"turned_{puzzle}_{width}")
                await board.button("fit")
                await board.picture()
                fresh = await page.js(DRAWN)
                check(seen is not None and fresh is not None, f"{what}: nothing is drawn")
                x0, y0, x1, y1, cw, ch = seen
                check(x0 > 0 and y0 > 0 and x1 < cw and y1 < ch, f"{what}: the board is cut, {seen}")
                check(all(abs(a - b) <= 1 for a, b in zip(seen, fresh)), f"{what}: {seen}, a fresh fit is {fresh}")
            await board.wheel(0, 0, -500)
            await board.picture()
            tall = await size()
            await turn(844, 390)
            wide = await size()
            w, h = min(tall[0], wide[0]), min(tall[1], wide[1])
            after = await page.js(f"{MIDDLE}({w}, {h})")
            await turn(390, 844)
            before = await page.js(f"{MIDDLE}({w}, {h})")
            off = strays(before, after, w, h) + strays(after, before, w, h)
            check(len(before) > 100 and off <= len(before) // 50,
                  f"{puzzle}, zoomed and turned: {off} of {len(before)} points of the middle moved")
    finally:
        await page.call("Emulation.clearDeviceMetricsOverride")
        await board.settle()
    return "a fitted board is fitted again after a turn, a zoomed one keeps its centre and scale"


# The box of the pixels of one colour, in CSS pixels, their number, then the canvas' size.
INKED = """((rgb) => {
  const c = document.getElementById('board'), d = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
  const k = c.clientWidth / c.width;
  let x0 = c.width, y0 = c.height, x1 = -1, y1 = -1, n = 0;
  for (let y = 0, i = 0; y < c.height; y++) for (let x = 0; x < c.width; x++, i += 4) {
    if (Math.abs(d[i] - rgb[0]) + Math.abs(d[i + 1] - rgb[1]) + Math.abs(d[i + 2] - rgb[2]) > 12) continue;
    n++; x0 = Math.min(x0, x); x1 = Math.max(x1, x + 1); y0 = Math.min(y0, y); y1 = Math.max(y1, y + 1);
  }
  return n ? [x0 * k, y0 * k, x1 * k, y1 * k, n, c.clientWidth, c.clientHeight] : null;
})"""
# The most frequent colour that is on the canvas now and was not in the picture `before`.
NEW_INK = """(async (before) => {
  const c = document.getElementById('board'), image = new Image();
  image.src = before;
  await image.decode();
  const other = new OffscreenCanvas(c.width, c.height).getContext('2d');
  other.drawImage(image, 0, 0);
  const a = other.getImageData(0, 0, c.width, c.height).data;
  const b = c.getContext('2d').getImageData(0, 0, c.width, c.height).data;
  const seen = new Set(), count = new Map();
  for (let i = 0; i < a.length; i += 4) seen.add((a[i] << 16) | (a[i + 1] << 8) | a[i + 2]);
  for (let i = 0; i < b.length; i += 4) {
    const v = (b[i] << 16) | (b[i + 1] << 8) | b[i + 2];
    if (!seen.has(v)) count.set(v, (count.get(v) || 0) + 1);
  }
  const top = [...count].sort((p, q) => q[1] - p[1])[0];
  return top ? [top[0] >> 16, (top[0] >> 8) & 255, top[0] & 255] : null;
})"""
ARROWS = {"ArrowLeft": 37, "ArrowUp": 38, "ArrowRight": 39, "ArrowDown": 40}


async def follows(board):
    """The view follows the keyboard cursor over a zoomed board, and a fitted one stays still."""
    page = board.page

    async def shown(puzzle, params):
        """Open, show the cursor, and give the colour it is drawn in."""
        await board.open(puzzle, params, "follows")
        await page.js(f"{CANVAS}.focus()")
        bare = await board.picture()
        await board.key("ArrowRight", 39)
        await board.picture()
        ink = await page.js(f"{NEW_INK}({json.dumps(bare)})")
        check(ink is not None, f"{puzzle}: no cursor appeared")
        return ink

    async def frame(ink, what):
        await board.picture()
        found = await page.js(f"{INKED}({json.dumps(ink)})")
        check(found is not None, f"{what}: the cursor is out of sight")
        x0, y0, x1, y1, _, w, h = found
        check(x0 > 1 and y0 > 1 and x1 < w - 1 and y1 < h - 1, f"{what}: the cursor is cut, {found}")
        return found

    ink = await shown("slither", "w=15,h=15")
    fitted = await page.js(DRAWN)
    for name in ["ArrowRight"] * 15 + ["ArrowDown"] * 15 + ["ArrowLeft"] * 15:
        await board.key(name, ARROWS[name])
        await board.picture()
        check(await page.js(DRAWN) == fitted, f"a fitted board moved on {name}")

    ink = await shown("slither", "w=16,h=16")
    await board.wheel(0, 0, -900)
    await board.picture()
    for name, times in [("ArrowRight", 16), ("ArrowDown", 16), ("ArrowLeft", 16), ("ArrowUp", 16),
                        ("ArrowRight", 16), ("ArrowDown", 16)]:
        for n in range(times):
            await board.key(name, ARROWS[name])
            x0, y0, x1, y1, *_ = await frame(ink, f"Slitherlink, {name} {n + 1}")
            # The whole of it: as high as wide, at this zoom far more than a few pixels.
            check(x1 - x0 > 60 and abs((x1 - x0) - (y1 - y0)) < 3, f"{name} {n + 1}: part of a frame, {x1 - x0}x{y1 - y0}")
    await board.shot("follows_corner")
    # A drag of the view is left alone until the cursor moves again; a click moves nothing.
    await board.pan(300, 200)
    held = await board.picture()
    await board.key("ArrowRight", 39)  # at the edge: it does not move
    check(await board.picture() == held, "a key that moved nothing moved the view")
    await board.key("ArrowLeft", 37)
    await frame(ink, "after a pan by hand")

    ink = await shown("map", "w=30,h=30,n=120,c=4")
    await board.wheel(0, 0, -900)
    await board.picture()
    for name in ["ArrowRight"] * 14 + ["ArrowDown"] * 14:
        await board.key(name, ARROWS[name])
        await frame(ink, f"Map Coloring, {name}")
    await board.shot("follows_map")
    return "the view follows the cursor on zoomed Slitherlink and Map Coloring boards; a fitted one stays still"


async def mistakes(board):
    """The Mistake button: the view goes to one marked mistake after another at its scale, a frame
    round it, until the player moves the view or puts it right."""
    page = board.page
    note = "document.getElementById('mistake-note').hidden ? '' : document.getElementById('mistake-note').textContent"
    ink = "getComputedStyle(document.documentElement).getPropertyValue('--accent').trim().match(/\\w\\w/g).map((v) => parseInt(v, 16))"

    async def frame():
        await board.picture()
        return await page.js(f"{INKED}({ink})")

    async def press(what):
        await board.button("mistake")
        found = await frame()
        check(found is not None, f"{what}: no frame")
        x0, y0, x1, y1, _, w, h = found
        check(abs((x0 + x1) - w) < 5 and abs((y0 + y1) - h) < 5, f"{what}: the frame is not in the middle, {found}")
        return found

    await board.open("lights", "w=5,h=5")
    check(await page.js("document.getElementById('mistake').hidden"), "Lights Off has the Mistake button")
    try:
        for width, height in [(1280, 800), (390, 844)]:
            await page.call("Emulation.setDeviceMetricsOverride", width=width, height=height, deviceScaleFactor=1,
                            mobile=width < 1000)
            what = f"mistakes at {width}x{height}"
            await board.open("masyu", "w=20,h=20", f"mistakes{width}")
            await board.fitted(20, 20)
            bare = await board.picture()
            await board.button("mistake")
            check(await page.js(note) == "No mistake marked", f"{what}: a new board says {await page.js(note)!r}")
            check(await board.picture() == bare, f"{what}: with nothing to find the board changed")
            for x, y in [(3.5, 2.5), (15.5, 13.5)]:  # two small loops
                await board.drag([await board.at(x + a, y + b) for a, b in [(0, 0), (1, 0), (1, 1), (0, 1), (0, 0)]])
            check(await frame() is None, f"{what}: a frame that nobody asked for")
            far = await press(f"{what}, far out")
            await board.shot(f"mistake_far_{width}")
            check(far[2] - far[0] >= 14, f"{what}: the frame is {far[2] - far[0]} wide")
            await board.button("fit")
            check(await frame() is None, f"{what}: Fit leaves the frame")
            await board.wheel(0, 0, -700)
            seen = []
            while (now := await board.picture()) not in seen[1:]:
                check(len(seen) < 12, f"{what}: the mistakes do not come round")
                seen.append(now)
                x0, y0, x1, y1, *_ = await press(f"{what}, mistake {len(seen)}")
                # Round a loop of one cell, or a circle with its lines: at this scale, which is kept.
                check(board.scale < x1 - x0 < 5 * board.scale + 20, f"{what}: {x1 - x0} wide at {board.scale} a cell")
            check(len(seen) >= 3, f"{what}: {len(seen) - 1} mistakes of two loops")
            await board.shot(f"mistake_near_{width}")
            for how, move in [("a wheel turn", lambda: board.wheel(0, 0, 100)), ("a pan", lambda: board.pan(60, 40))]:
                await press(f"{what}, before {how}")
                await move()
                check(await frame() is None, f"{what}: {how} leaves the frame")
            await page.js(f"{CANVAS}.focus()")
            for kind in ("keyDown", "keyUp"):
                await page.call("Input.dispatchKeyEvent", type=kind, key="m", code="KeyM", text="m" if kind == "keyDown" else "")
            check(await frame() is not None, f"{what}: the key m shows no mistake")
            await board.button("undo")
            await board.button("undo")
            check(await frame() is None, f"{what}: the frame stays when the mistake is gone")
    finally:
        await page.call("Emulation.clearDeviceMetricsOverride")
    return "the Mistake button goes round the marked mistakes at the view's scale; moving the view or undoing takes the frame away (Masyu)"


async def tree_lanes(board):
    """A row of the undo tree is whole however many branch lanes are left of it. 50000 moves
    allow 16 lanes, and a tree that has them takes thousands of moves to play: the rows here are
    made up, a fork a row, and given to the page's own list."""
    page = board.page
    for width, height in [(390, 700), (1280, 800)]:
        await page.call("Emulation.setDeviceMetricsOverride", width=width, height=height,
                        deviceScaleFactor=1, mobile=False)
        await board.open("lights", "w=5,h=5", "lanes")
        await board.button("tree")
        cut = await page.js("""import(new URL('history.js', document.baseURI)).then(({ HistoryList }) => {
            const old = document.getElementById('tree-list');
            const list = old.cloneNode(false);
            old.replaceWith(list);
            window.treeList = old;
            const rows = new Uint32Array(16 * 4);
            // Forked, on the path, something after it; the last is where the game is.
            for (let i = 0; i < 16; i++) rows.set([i, i, (1 << i) - 1, i === 0 ? 10 : i < 15 ? 14 : 7], 4 * i);
            const engine = { history: () => rows, nodeLabel: () => 'path 999999: 4000000 erased +999' };
            new HistoryList(list, document.createElement('p'), () => {}).update(engine, true);
            const box = list.getBoundingClientRect();
            const words = [...list.querySelectorAll('[data-node] span')];
            const last = words.at(-1).parentElement.getBoundingClientRect();
            const end = words.at(-1).getBoundingClientRect();
            return {
                rows: words.length,
                whole: words.every((w) => w.scrollWidth <= w.clientWidth),
                shown: end.left >= box.left && end.right <= box.left + list.clientWidth
                    && last.bottom <= box.top + list.clientTop + list.clientHeight + 0.5,
                reached: words.every((w) => w.offsetLeft + w.offsetWidth <= list.scrollWidth),
                // The first lane whose row is wider than the list.
                first: words.findIndex((w) => w.offsetLeft + w.offsetWidth > list.clientWidth),
                sideways: list.scrollLeft,
            };
        })""")
        check(cut["rows"] == 16 and cut["whole"] and cut["shown"] and cut["reached"] and cut["sideways"] > 0,
              f"16 lanes at {width} px: {cut}")
        await board.shot(f"tree-lanes-{width}")
        # The page's own list back, and the panel closed, for what comes after.
        await page.js("document.getElementById('tree-list').replaceWith(window.treeList)")
        await board.key("Escape", 27)
    await page.call("Emulation.clearDeviceMetricsOverride")


# The kinds' saves as the database holds them: [id, moves] per record.
RECORDS = """new Promise((done) => { indexedDB.open('efpc').onsuccess = (e) => {
  const all = e.target.result.transaction('games').objectStore('games').getAll();
  all.onsuccess = () => done(all.result.filter((r) => r.id.startsWith('slither')).map((r) => [r.id, r.at]));
}; })"""
# A click as the page hears it, for a tab out of sight, which takes no input from the protocol.
UNSEEN = """(([x, y]) => { const board = document.getElementById('board');
  board.setPointerCapture = () => {};  // there is no such pointer to capture
  for (const type of ['pointerdown', 'pointerup'])
    board.dispatchEvent(new PointerEvent(type, { clientX: x, clientY: y, pointerId: 7, button: 0, bubbles: true }));
  delete board.setPointerCapture; })"""


async def two_tabs(board):
    """The same puzzle in two tabs: neither tab's moves are lost."""
    first = board.page
    address = "#slither/w=5,h=5/tabs"
    await board.open("slither", "w=5,h=5", "tabs")
    await board.fitted(5, 5)
    fresh = await board.status()
    target = (await first.call("Target.createTarget", url=f"{board.site}{address}"))["targetId"]
    second = type(first)(first.ws, first.on_event)
    second.shot = lambda name: Board.shot(SimpleNamespace(page=second), name)
    second.n = 10 ** 6  # apart from the first's requests
    second.session = (await first.call("Target.attachToTarget", targetId=target, flatten=True))["sessionId"]
    status = "document.getElementById('status').textContent"
    versions = "document.getElementById('versions').hidden ? '' : document.getElementById('versions-text').textContent"

    async def front(page):
        await (first.call("Target.activateTarget", targetId=target) if page is second
               else first.call("Page.bringToFront"))
        # A tab just brought to the front takes input once it has drawn.
        await page.js(board.settled)

    async def saved(moves):
        await first.until(f"{RECORDS}.then((r) => JSON.stringify(r) !== {json.dumps(json.dumps(moves, separators=(',', ':')))})", "a save")
        return await first.js(RECORDS)

    try:
        await second.call("Runtime.enable")
        await second.until(f"{status} === {json.dumps(fresh)}", "the puzzle in a second tab")
        before = await first.js(RECORDS)

        await front(first)
        await board.click(1.5, 1)
        one = await board.status()
        records = await saved(before)
        await front(second)
        await second.until(f"{status}.startsWith({json.dumps(one)}) && {status}.includes('another tab')",
                           "the second tab shows the first's move and says so")
        await second.shot("two_tabs_taken")

        # A move in each, the first tab's out of sight and so without it having seen the second's.
        point = await board.at(3.5, 5)
        for kind in ("mousePressed", "mouseReleased"):
            await second.call("Input.dispatchMouseEvent", type=kind, x=point[0], y=point[1], button="left", clickCount=1)
        records = await saved(records)
        theirs = records[0][1]
        await first.js(f"{UNSEEN}({json.dumps(await board.at(2.5, 3))})")
        # A tab out of sight draws nothing and so saves nothing by itself: what it does on leaving.
        await first.js("document.dispatchEvent(new Event('visibilitychange'))")
        await first.until(f"{versions}.includes('another tab')", "the first tab keeps the second's game")
        kept = dict(await first.js(RECORDS))
        check(kept.get("slither~other") == theirs and kept["slither"] > theirs, f"not both kept: {kept}, theirs {theirs}")
        ours = await board.status()

        await front(first)
        await front(second)
        await second.until(f"{status}.startsWith({json.dumps(ours)}) && {versions}.includes('another tab')",
                           "the second tab shows the later game and offers the other")
        await second.shot("two_tabs_forked")
        await second.click("#restore")
        await second.until(f"{status} !== '' && !{status}.startsWith({json.dumps(ours)})", "the other version restored")
        await front(first)
        other = await second.js(status)
        await first.until(f"{status}.startsWith({json.dumps(other)})", "the first tab follows the restored game")
    finally:
        await first.call("Target.closeTarget", targetId=target)
        await front(first)
    return "two tabs of one puzzle: the other's moves are taken over and said, a fork keeps both"


async def raw_save(board):
    """A save without a kept description, made from parameters over a cap, resumes."""
    lines = (Path(__file__).parent.parent / "crates/core/tests/raw_saves.txt").read_text().splitlines()
    _, params, _, _, save = next(line for line in lines if line.startswith("map\t")).split("\t")
    await board.open("lights", "w=5,h=5", "elsewhere")
    await board.page.js(f"""new Promise((done) => {{ indexedDB.open('efpc').onsuccess = (e) => {{
        const change = e.target.result.transaction('games', 'readwrite');
        change.objectStore('games').put({{ id: 'map', at: Date.now(), first: Date.now(), open: 1,
            save: new Uint8Array({list(bytes.fromhex(save))}) }});
        change.oncomplete = () => done(true);
    }}; }})""")
    await board.page.js(f"location.hash = '#map/{params}/raw'")
    await board.page.until("!document.getElementById('undo').disabled && location.hash.includes('n=50,')",
                           "the save resumed, its count shown as capped")
    await board.shot("f-caps-raw-save")
    page = board.page
    await board.button("undo")
    start = await board.picture()
    await page.js("navigator.clipboard.writeText = (text) => { window.copied = text; return Promise.resolve(); }")
    await board.button("share")
    link = await page.js("window.copied")
    check(link and link.endswith("n=500,c=4,m=1"), f"the link names what the board was made from: {link}")
    # A page that has no save of the puzzle: another kind is shown while its record is removed.
    await board.open("lights", "w=5,h=5", "elsewhere")
    await page.js("""new Promise((done) => { indexedDB.open('efpc').onsuccess = (e) => {
        const change = e.target.result.transaction('games', 'readwrite');
        change.objectStore('games').delete('map');
        change.oncomplete = () => done(true);
    }; })""")
    await page.js(f"location.hash = {json.dumps(link[link.index('#'):])}")
    await page.until("document.getElementById('name').textContent === 'Map Coloring'"
                     " && document.getElementById('busy').hidden && location.hash.includes('n=50,')", "the link opened")
    await page.until("document.getElementById('share').textContent === 'Copy link'", "the button's label back")
    await board.shot("h-caps-link")
    check(await board.picture() == start, "the link opens another board than the save it was copied from")
    # A move saves it, with what it was made from; the reload resumes it.
    await board.button("solve")
    solved = await board.picture()
    await board.reload()
    check(await board.picture() == solved, "the link's board, solved, after a reload")
    return "a save without a description from parameters over a cap: resumed with its move, the cap shown, its link opens it"


# The record of Lights Off as the database holds it, or null.
LIGHTS_RECORD = """new Promise((done) => { indexedDB.open('efpc-records').onsuccess = (e) => {
  const one = e.target.result.transaction('puzzles').objectStore('puzzles').get('lights');
  one.onsuccess = () => { e.target.result.close(); done(one.result || null); };
}; })"""


async def records(board):
    """A game solved by clicks is recorded once; one shown by Solve is not; the panel opens it."""
    page = board.page
    await board.open("lights", "w=3,h=3", "records")
    await board.fitted(3, 3)
    await board.click(0.5, 0.5)
    await board.button("undo")
    # Every set of cells, one click apart from the last: one of them solves it.
    for i in range(1, 512):
        bit = (i & -i).bit_length() - 1
        await board.click(bit % 3 + 0.5, bit // 3 + 0.5)
        if (await board.status()).startswith("Solved"):
            break
    await page.until(f"{LIGHTS_RECORD}.then((r) => r?.solved === 1)", "the solve in the records")
    kept = await page.js(LIGHTS_RECORD)
    solve = kept["largest"]
    check(solve["cells"] == 9 and solve["undos"] == 1 and solve["moves"] > 0 and solve["ms"] > 0 and not solve["solve"],
          f"the record of the solve: {solve}")
    await board.button("undo")
    await board.button("redo")
    await board.reload()
    check(await board.opened(page, "lights", "records"), "the solved game did not come back")
    await board.open("lights", "w=3,h=3", "records2")
    await board.button("solve")
    check((await board.status()).startswith("Solved"), "Solve did not solve")
    await board.open("masyu", "w=6,h=6,d=1")
    await board.button("records-button")
    row = "#records-list a[data-id=lights]"
    await page.until(f"document.querySelector('{row}') !== null", "the row of Lights Off")
    text = await page.js(f"document.querySelector('{row}').textContent")
    again = await page.js(LIGHTS_RECORD)
    check(again["solved"] == 1 and "Solved1" in text and "3×3" in text, f"after a reload and Solve: {again['solved']}, {text}")
    await board.shot("records")
    await page.click(row)
    await page.until("location.hash.startsWith('#lights/') && document.getElementById('records').hidden",
                     "the row opens the puzzle")
    await board.key("p", 80)
    await page.until(f"document.querySelector('{row}') !== null && !document.getElementById('records').hidden",
                     "the key p opens the records")
    await board.button("records-clear")
    check(await page.js(LIGHTS_RECORD) is not None, "records were cleared without asking")
    await board.button("records-yes")
    await page.until("!document.getElementById('records-empty').hidden", "the records empty after clearing")
    check(await page.js(LIGHTS_RECORD) is None, "a record stayed after clearing")
    await board.key("Escape", 27)
    check(await page.js("document.getElementById('records').hidden"), "Escape left the records open")
    return "a solve by clicks is recorded once, one by Solve is not; the records list it, open it and are cleared on confirmation"


async def renamed_setting(board):
    """Map Coloring's slopes were the setting m, one more than s: a game begun then keeps its clock,
    and a best time of then is shown. So does one begun before there was the setting `surface`."""
    page, params = board.page, "w=8,h=8,n=10,c=4"
    await board.open("map", f"{params},s=0", "clock")
    await board.fitted(8, 8)

    async def move(cells):
        before = await board.status()
        for x, y in cells:
            await board.click(x + 0.5, y + 0.5)
            if await board.status() != before:
                return
        check(False, "no click coloured a region")

    cells = [(x, y) for y in range(8) for x in range(8)]
    await move(cells)
    await board.open("lights", "w=3,h=3", "elsewhere")
    check(await page.js("JSON.parse(localStorage['efpc.play.map']).key") == f"{params},s=0,surface=flat/clock", "the clock's note")
    # Both as the page wrote them before the setting was renamed, and since.
    for old, order in (("m=1", reversed(cells)), ("s=0", cells)):
        await page.js(f"""(() => {{
            const note = JSON.parse(localStorage['efpc.play.map']);
            localStorage['efpc.play.map'] = JSON.stringify({{ ...note, key: '{params},{old}/clock', ms: 600000, flushed: 600000 }});
            return new Promise((done) => {{ indexedDB.open('efpc-records').onsuccess = (e) => {{
                const change = e.target.result.transaction('puzzles', 'readwrite'), all = change.objectStore('puzzles');
                all.get('map').onsuccess = (got) => all.put({{ ...got.target.result, params: '{params},{old}',
                    fastest: {{ '{params},{old}': {{ params: '{params},{old}', at: 1, ms: 61000 }} }} }});
                change.oncomplete = () => done(true);
            }}; }});
        }})()""")
        await board.open("map", f"{params},{old}", "clock")
        await board.fitted(8, 8)
        await move(order)
        await board.button("records-button")
        await page.until("document.querySelector('#records-list a[data-id=map]')?.textContent.includes('1:01')",
                         f"the best time from under {old}")
        await page.call("Input.dispatchKeyEvent", type="keyDown", key="Escape", code="Escape", windowsVirtualKeyCode=27)
        await board.open("lights", "w=3,h=3", "elsewhere")
        note = json.loads(await page.js("localStorage['efpc.play.map']"))
        check(note["key"] == f"{params},s=0,surface=flat/clock" and note["ms"] > 600000 and note["known"],
              f"a game begun under {old} lost its clock: {note}")
    return "a Map Coloring game begun before its setting was renamed keeps its clock, and the best time of then is shown"


async def true_chips(board):
    """A board that has less than was asked for: the chip says what it has, the address what was asked."""
    page = board.page
    asked = "w=6,h=6,style=lanes,moves=40"
    chips = ("[...document.querySelectorAll('#chips .chip')].map((c) => [c.textContent, c.title])"
             ".find(([text]) => text.startsWith('Moves'))")

    async def told(when):
        chip = await page.js(chips)
        check(chip == ["Moves at least 30", "Moves at least: asked 40"], f"the chip {when}: {chip}")
        address = await page.js("location.hash")
        check(address == f"#slidingblocks/{asked}/0", f"the address {when}: {address}")

    await board.open("slidingblocks", asked, "0")
    await told("of a new board")
    await board.shot("true-chips")
    start = await board.picture()
    await board.reload()
    await told("after a reload")
    check(await board.picture() == start, "another board after a reload")
    await board.open("slidingblocks", "w=6,h=6,style=lanes,moves=8", "0")
    chip = await page.js(chips)
    check(chip == ["Moves at least 8", "Moves at least"], f"the chip where nothing differs: {chip}")
    return "a board with fewer moves than asked: the chip says so, the address and a reload keep what was asked"


PARTS = [("true chips", true_chips), ("records", records), ("renamed setting", renamed_setting), ("tree lanes", tree_lanes), ("beside the board", beside_the_board), ("the hand", the_hand), ("right drag by touch", right_drag_by_touch), ("narrow screens", narrow_screens),
         ("turned screen", turned), ("full screen", full_screen), ("view follows", follows), ("mistakes", mistakes), ("undo tree", undo_tree), ("Masyu drag", masyu_drag), ("Map drag", map_drag), ("triangles", triangles), ("surface", surface), ("relief", relief), ("solid", solid), ("greys", greys), ("grey tints", grey_tints),
         ("grey list", grey_list), ("own colours", own_colours),
         ("open space", open_space), ("carried out", carried_out),
         ("pan and zoom", pan_and_zoom), ("drag to pan", drag_to_pan),
         ("leaving", leaving), ("first visit", first_visit), ("two tabs", two_tabs), ("raw save", raw_save)]
