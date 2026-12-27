#!/usr/bin/env python3
"""Makes the still pictures of the site again, with the same code that draws the page.

pictures.py metal            gear, stack, cogs, plate and name: after a change of gear.js or plate.js
pictures.py app              the clients, from a built site (build.py --app ...)
pictures.py guide            the pictures of docs/guide, from the same built site
pictures.py share            the pictures for links to the site and to the repository, and the top of README.md
Needs Chrome, ImageMagick and the Python package websockets.
"""
import asyncio
import pathlib
import subprocess
import sys
import tempfile
from urllib.parse import quote

from chrome import Chrome, serve

SITE = pathlib.Path(__file__).resolve().parent.parent
IMG = SITE / "img"
TMP = pathlib.Path(tempfile.mkdtemp(prefix="site-pictures-"))


def webp(png, name, quality=84, *more):
    subprocess.run(["magick", png, *more, "-quality", str(quality), "-define", "webp:alpha-quality=90", "-define", "webp:method=6", IMG / name], check=True)
    print(name, (IMG / name).stat().st_size // 1024, "KB")


# Two turns of each, so that the teeth of a stack do not run into one another.
COGS = ("cog-steel-a", "cog-steel-b", "cog-iron-a", "cog-iron-b", "cog-rust-a", "cog-rust-b", "cog-mark-a")


async def metal():
    base = serve(SITE, under="/")
    for what, size in {"gear": (1000, 1000), "stack": (900, 1200), "plate": (1600, 1400), "name": (1600, 986), **{cog: (512, 340) for cog in COGS}}.items():
        async with Chrome(size) as c:
            await c.open(f"{base}tools/stills.html?{what}", 1)
            while await c.js("document.title") != "ready":
                await asyncio.sleep(0.2)
            await c.shot(TMP / f"{what}.png", clear=True)
            if c.problems:
                print(c.problems)
    webp(TMP / "gear.png", "gear.webp")
    for cog in COGS:
        webp(TMP / f"{cog}.png", f"{cog}.webp", 82)
    webp(TMP / "stack.png", "stack.webp")
    webp(TMP / "plate.png", "plate.webp", 60)
    # Around the letters the picture fades, so that it lies on any plate.
    webp(TMP / "name.png", "name-cut.webp", 80, "(", "-size", "1600x986", "xc:black", "-fill", "white", "-draw", "roundrectangle 34,34 1566,952 30,30", "-blur", "0x14", ")", "-alpha", "off", "-compose", "CopyOpacity", "-composite")


PRESS = "[...document.querySelectorAll('button')].find(b=>b.innerText.trim()==={!r}).click()"
BOX = "(e=>{{const r=e.getBoundingClientRect();return [r.x,r.y,r.width,r.height]}})(document.querySelector({!r}))"


async def shows(c, url, words):
    """Opens the client, and waits until it shows these words, then settles."""
    await c.open(url, 1)
    for _ in range(300):
        if await c.js(f"document.body.innerText.includes({words!r})"):
            break
        await asyncio.sleep(0.2)
    else:
        raise SystemExit(f"{url} never showed {words}")
    await asyncio.sleep(3)


async def tidy(c):
    """Answers the line about past sessions, which would push the list down between two pictures."""
    await c.js("document.querySelector('[aria-label=\"Not now\"]')?.click()")
    await asyncio.sleep(0.8)


async def approved(c, room):
    """Approves the command, and waits until the diff and the terminal show what came of it."""
    await c.js(PRESS.format("Approve"))
    await c.js(f"new BroadcastChannel('rustycrew-demo-{room}').postMessage(JSON.stringify({{t:'review',thread:'migrations'}}))")
    await asyncio.sleep(8)
    await tidy(c)


async def app():
    base = serve(SITE.parent / "target/site")
    client = "app/?crew=1&lead=1&theme=dark&room={}&at={}"
    # The window of the page is 16:10, or taller on a screen that is.
    for name, size, dpr in (("desktop", (1300, 812), 1.33), ("square", (1262, 866), 1.3), ("phone", (390, 817), 2)):
        async with Chrome(size, theme="dark", dpr=dpr, mobile=name == "phone") as c:
            await shows(c, base + client.format(name, "/t/migrations"), "Approve")
            await c.shot(TMP / f"{name}-asks.png")
            webp(TMP / f"{name}-asks.png", f"{name}-asks.webp", 80)
            if name != "phone":
                await approved(c, name)
                await c.shot(TMP / f"{name}-done.png")
                webp(TMP / f"{name}-done.png", f"{name}-done.webp", 80)
    # A comment on a line of the diff.
    async with Chrome((1420, 760), theme="dark", dpr=2.6) as c:
        await shows(c, base + client.format("comment", "/t/migrations"), "Approve")
        await c.js("window.mayFocus = () => true")
        await approved(c, "comment")
        x, y, w, h = await c.js("(e=>{const r=e.querySelector('.ln').getBoundingClientRect();return [r.x,r.y,r.width,r.height]})([...document.querySelectorAll('.hunks [data-line]')].find(e=>e.dataset.line==='3'))")
        for kind in ("mousePressed", "mouseReleased"):
            await c.cdp("Input.dispatchMouseEvent", type=kind, x=x + w / 2, y=y + h / 2, button="left", clickCount=1)
        await asyncio.sleep(0.6)
        await c.js("(e=>{e.spellcheck=false;e.focus()})(document.querySelector('[aria-label=\"Comment on the selected lines\"]'))")
        await c.cdp("Input.insertText", text="Name the oldest version we still open in the error message.")
        await asyncio.sleep(0.6)
        x, y, w, h = await c.js(BOX.format(".hunks"))
        await c.shot(TMP / "comment.png", (x, y - 32, w, h + 32))
        webp(TMP / "comment.png", "comment.webp", 82)
    # The code that lets a phone in, and what the phone shows then.
    async with Chrome((430, 900), theme="dark", dpr=3, mobile=True) as c:
        await shows(c, base + client.format("pairing", "/settings/access"), "Create link")
        await c.js(PRESS.format("Create link"))
        await asyncio.sleep(1)
        await c.js("document.querySelector('.pairing').scrollIntoView({block:'center'})")
        await asyncio.sleep(0.6)
        x, y, w, h = await c.js(BOX.format(".pairing"))
        await c.shot(TMP / "pairing.png", (x - 12, y - 12, 232, 262))
        webp(TMP / "pairing.png", "pairing.webp", 84)
    async with Chrome((390, 817), theme="dark", dpr=2, mobile=True) as c:
        await shows(c, base + client.format("list", "/"), "Remove the unused migrations")
        await tidy(c)
        await c.shot(TMP / "list.png")
        webp(TMP / "list.png", "phone-list.webp", 80)


async def guide():
    base = serve(SITE.parent / "target/site")
    for theme in ("light", "dark"):
        for name, at, box, above, high in (("approval", "/t/migrations", ".timeline-column", 0, 445), ("new-thread", "/?project=ledger", ".hero h2", 28, 350)):
            async with Chrome((1300, 812), theme=theme, dpr=2) as c:
                await shows(c, f"{base}app/?crew=1&lead=1&theme={theme}&room=guide&at={quote(at)}", "Approve" if name == "approval" else "start without a project")
                await tidy(c)
                y = (await c.js(BOX.format(box)))[1] - above
                x, _, w, _ = await c.js(BOX.format(".lane"))
                await c.shot(TMP / f"{name}.png", (x, y, w, high))
                webp(TMP / f"{name}.png", SITE.parent / f"docs/guide/images/{name}-{theme}.webp", 84)


async def share():
    base = serve(SITE.parent, under="/")
    for name, size, to in (("site", (1200, 630), IMG / "share.png"), ("repository", (1280, 640), SITE.parent / "assets/social-preview.png")):
        async with Chrome(size) as c:
            await c.open(f"{base}site/tools/share.html?{name}", 2.5)
            await c.shot(TMP / f"{name}.png")
            await asyncio.to_thread(subprocess.run, ["magick", TMP / f"{name}.png", "-strip", "-define", "png:compression-level=9", to], check=True)
            print(to, to.stat().st_size // 1024, "KB", c.problems or "")
    for theme in ("light", "dark"):
        async with Chrome((1200, 700), theme=theme, dpr=2) as c:
            await c.open(f"{base}site/tools/share.html?readme", 2.5)
            await c.shot(TMP / f"{theme}.png", clear=True)
            webp(TMP / f"{theme}.png", SITE.parent / f"assets/readme/app-{theme}.webp", 82)


for part in sys.argv[1:] or sys.exit(__doc__):
    asyncio.run({"metal": metal, "app": app, "guide": guide, "share": share}[part]())
