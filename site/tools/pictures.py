#!/usr/bin/env python3
"""Makes the still pictures of the site again, with the same code that draws the page.

pictures.py metal            gear, stack, plate and name: after a change of gear.js or plate.js
pictures.py app              the clients, from a built site (build.py --app ...)
pictures.py share            the pictures for links to the site and to the repository
Needs Chrome, ImageMagick and the Python package websockets.
"""
import asyncio
import pathlib
import subprocess
import sys
import tempfile

from chrome import Chrome, serve

SITE = pathlib.Path(__file__).resolve().parent.parent
IMG = SITE / "img"
TMP = pathlib.Path(tempfile.mkdtemp(prefix="site-pictures-"))


def webp(png, name, quality=84, *more):
    subprocess.run(["magick", png, *more, "-quality", str(quality), "-define", "webp:alpha-quality=90", "-define", "webp:method=6", IMG / name], check=True)
    print(name, (IMG / name).stat().st_size // 1024, "KB")


async def metal():
    base = serve(SITE, under="/")
    for what, size in {"gear": (1000, 1000), "stack": (900, 1200), "plate": (1600, 1400), "name": (1600, 986)}.items():
        async with Chrome(size) as c:
            await c.open(f"{base}tools/stills.html?{what}", 1)
            while await c.js("document.title") != "ready":
                await asyncio.sleep(0.2)
            await c.shot(TMP / f"{what}.png", clear=True)
            if c.problems:
                print(c.problems)
    webp(TMP / "gear.png", "gear.webp")
    webp(TMP / "stack.png", "stack.webp")
    webp(TMP / "plate.png", "plate.webp", 60)
    # Around the letters the picture fades, so that it lies on any plate.
    webp(TMP / "name.png", "name-cut.webp", 80, "(", "-size", "1600x986", "xc:black", "-fill", "white", "-draw", "roundrectangle 34,34 1566,952 30,30", "-blur", "0x14", ")", "-alpha", "off", "-compose", "CopyOpacity", "-composite")


async def app():
    base = serve(SITE.parent / "target/site")
    thread = "app/?crew=1&lead=1&theme=dark&room={}&at=/t/migrations"
    approve = "[...document.querySelectorAll('button')].find(b=>b.innerText.trim()==='Approve').click()"
    # The window of the page is 16:10, or taller on a screen that is. On a small screen the desktop is seen from nearer: the conversation, then the diff.
    for name, size, dpr, asks, done in (
        ("desktop", (1330, 831), 1.3, None, None),
        ("square", (1262, 866), 1.3, None, None),
        ("small", (870, 780), 1.7, (248, 0, 622, 777), None),
        ("small", (1320, 770), 1.7, None, (780, 0, 540, 675)),
        ("phone", (390, 817), 2, None, None),
    ):
        async with Chrome(size, theme="dark", dpr=dpr, mobile=name == "phone") as c:
            await c.open(base + thread.format(name), 4)
            if not done:
                await c.shot(TMP / f"{name}-asks.png", asks)
                webp(TMP / f"{name}-asks.png", f"{name}-asks.webp", 80)
            if done or name in ("desktop", "square"):
                await c.js(approve)
                await c.js(f"new BroadcastChannel('rustycrew-demo-{name}').postMessage(JSON.stringify({{t:'review',thread:'migrations'}}))")
                await asyncio.sleep(9)
                await c.shot(TMP / f"{name}-done.png", done)
                webp(TMP / f"{name}-done.png", f"{name}-done.webp", 80)


async def share():
    base = serve(SITE.parent, under="/")
    for name, size, to in (("site", (1200, 630), IMG / "share.png"), ("repository", (1280, 640), SITE.parent / "assets/social-preview.png")):
        async with Chrome(size) as c:
            await c.open(f"{base}site/tools/share.html?{name}", 2.5)
            await c.shot(TMP / f"{name}.png")
            subprocess.run(["magick", TMP / f"{name}.png", "-strip", "-define", "png:compression-level=9", to], check=True)
            print(to, to.stat().st_size // 1024, "KB", c.problems or "")


for part in sys.argv[1:] or sys.exit(__doc__):
    asyncio.run({"metal": metal, "app": app, "share": share}[part]())
