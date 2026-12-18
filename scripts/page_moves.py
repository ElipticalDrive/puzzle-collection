"""What a hand does beyond one click, for page_test.py: drags, the wheel, moving the view and
leaving the page, with real input events.

A part takes a `Board` and gives the line to print when it holds; it raises AssertionError when it
does not. A cell's place on screen is computed as the page fits a board; nothing is asked of web/
beyond what a visitor sees. With PAGE_SHOTS=DIR, pictures of the page are written there."""
import asyncio, base64, json, math, os
from pathlib import Path

SEED = "moves"
# The page's limits (web/app.js): the closest a board is fitted, and the wheel's speed.
FITTED_MOST, WHEEL = 72, 0.0015
CANVAS = "document.getElementById('board')"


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
        held = {"left": 1, "middle": 4}[button]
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
    # From there along every row.
    path = [await board.at(*cell)]
    for y in range(8):
        for x in (0.5, 7.5) if y % 2 == 0 else (7.5, 0.5):
            path.append(await board.at(x, y + 0.5))
    await board.drag(path)
    after = await board.status()
    check(count(after) >= count(one) + 2, f"a drag from a coloured region coloured fewer than two more: {after}")
    await board.button("undo")
    check(await board.status() == one and await board.picture() == painted, "one Undo did not take the drag back")
    return f"a Map Coloring drag copies a colour over {count(after) - count(one)} regions, one Undo restores them"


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


async def leaving(board):
    page = board.page
    await board.open("lights", "w=5,h=5", "leaving")
    there = "(document.getElementById('busy')?.hidden && document.getElementById('status').textContent !== '')"
    for turn in range(20):
        away = turn < 10
        how = "leaving for another page" if away else "a reload"
        await board.fitted(5, 5)
        before = await board.status()
        await board.click(turn % 5 + 0.5, turn // 5 % 5 + 0.5)
        moved = await board.status()
        check(moved != before, f"a click pressed nothing: {moved}")
        if away:
            await page.call("Page.navigate", url="about:blank")
            await page.call("Page.navigate", url=board.site)
            await page.until(there, f"the game after {how}", 10)
        else:
            await page.js("window.old = true")
            await page.call("Page.reload")
            await page.until(f"!window.old && {there}", f"the game after {how}", 10)
        check(await board.status() == moved, f"a move was lost by {how} (try {turn % 10 + 1}): "
              f"{await board.status()!r}, not {moved!r}")
    return "a move made just before leaving the page or reloading it is there again (10 times each)"


PARTS = [("Masyu drag", masyu_drag), ("Map drag", map_drag),
         ("open space", open_space), ("pan and zoom", pan_and_zoom), ("leaving", leaving)]
