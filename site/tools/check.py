#!/usr/bin/env python3
"""Opens the pages of a built site in Chrome, in both themes and four widths, then uses the home page.

check.py [FOLDER]            the default is target/site
Fails on an error in the console, a request to another host, a page wider than the window, and text
with less contrast than WCAG AA asks for. Text over a picture is not measured.
With the client in the site (build.py --app), it also checks what the two clients do to the page:
who has the keyboard, which thread is shown, and what happens when nobody answers.
Needs Chrome and the Python package websockets.
"""
import asyncio
import pathlib
import sys

from chrome import Chrome, serve

OUT = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else pathlib.Path(__file__).resolve().parents[2] / "target/site")
SIZES = [(320, 640), (390, 844), (900, 1000), (1440, 900)]

LOOK = """(async () => {
  document.querySelectorAll('details').forEach(d => d.open = true);
  const shade = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
  const rgba = (c) => { shade.clearRect(0,0,1,1); shade.fillStyle = c; shade.fillRect(0,0,1,1); const d = shade.getImageData(0,0,1,1).data; return [d[0],d[1],d[2],d[3]/255]; };
  const over = (a, b) => a.slice(0,3).map((v,i) => v*a[3] + b[i]*(1-a[3])).concat(1);
  const light = (c) => { const [r,g,b] = c.map(v => (v/=255) <= .04045 ? v/12.92 : ((v+.055)/1.055)**2.4); return .2126*r+.7152*g+.0722*b; };
  const seen = new Map(), walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) {
    const e = walk.currentNode.parentElement, text = walk.currentNode.data.trim();
    if (!text || e.closest('script,style,iframe,noscript,svg,[aria-hidden=true],dialog:not([open])')) continue;
    if (!e.checkVisibility({ opacityProperty: true, visibilityProperty: true, contentVisibilityAuto: true })) continue;
    if (e.closest('.vh,.skip,:disabled')) continue;
    const layers = []; let picture = false, dim = 1;
    for (let n = e; n; n = n.parentElement) {
      const s = getComputedStyle(n);
      dim *= +s.opacity;
      if (s.backgroundImage !== 'none') picture = true;
      const c = rgba(s.backgroundColor); if (c[3]) layers.push(c); if (c[3] === 1) break;
    }
    if (picture || dim < 1) continue;
    let back = [255,255,255,1]; for (const l of layers.reverse()) back = over(l, back);
    const s = getComputedStyle(e), a = light(over(rgba(s.color), back)), b = light(back);
    const ratio = (Math.max(a,b)+.05)/(Math.min(a,b)+.05), size = parseFloat(s.fontSize), large = size >= 24 || (size >= 18.66 && +s.fontWeight >= 700);
    if (ratio < (large ? 3 : 4.5)) seen.set(`${ratio.toFixed(2)} ${e.tagName.toLowerCase()}.${e.className} "${text.slice(0,40)}"`, 1);
  }
  return { faint: [...seen.keys()], wide: document.documentElement.scrollWidth - innerWidth };
})()"""


# Where the scene with both clients begins, and what is on the screen.
CLIENTS = "document.querySelector('.crew .stage').clientHeight * (innerWidth <= 900 ? 1.1 : 1.35) * 1.03"
AT = "new URLSearchParams(document.querySelector('.window iframe')?.contentWindow.location.search).get('at')"
READY = "document.querySelector('.both').classList.contains('warm') && document.querySelectorAll('.live').length === 2"
ANSWER = "document.querySelector('.both').dataset.answer"
FOCUS = "(e => e.tagName + '.' + e.className)(document.activeElement)"


async def until(c, code, seconds=20):
    for _ in range(int(seconds * 10)):
        if await c.js(code):
            return True
        await asyncio.sleep(0.1)
    return False


async def slide(c, to, ms):
    await c.js(f"new Promise(done=>{{const a=scrollY,b={to},t0=performance.now();(function f(t){{const k=Math.min(1,(t-t0)/{ms});scrollTo({{top:a+(b-a)*k,behavior:'instant'}});k<1?requestAnimationFrame(f):done()}})(t0)}})")


async def tab(c, code, most=40):
    """Presses Tab until something has the focus. Returns how often, or None."""
    for n in range(most):
        await c.key("Tab")
        if await c.js(code):
            return n + 1
    return None


async def behaves(base):
    wrong = []

    def expect(ok, what):
        print("ok   " if ok else "WRONG", what)
        if not ok:
            wrong.append(what)

    async with Chrome((1440, 900)) as c:
        await c.open(base, 0)
        expect(await until(c, READY, 40), "both clients open")
        await asyncio.sleep(5)
        expect("IFRAME" not in await c.js(FOCUS), "no client takes the keyboard by itself")
        await c.key(" ", 32)
        await asyncio.sleep(0.8)
        expect(await c.js("scrollY") > 300, "the space bar scrolls the page")
        await c.js("scrollTo({top:0,behavior:'instant'})")
        await asyncio.sleep(0.5)
        # Another thread than the first, and at once down to the clients.
        await c.click('.world .pane[data-id=contours]')
        await c.js("window.seen=[];(function f(){const w=document.querySelector('.window');if(w.style.opacity>.1&&document.querySelector('.both').classList.contains('on'))seen.push(%s);requestAnimationFrame(f)})()" % AT)
        await slide(c, CLIENTS, 500)
        await asyncio.sleep(1.5)
        expect(set(await c.js("seen")) == {"/t/contours"}, "the window shows only the thread that was chosen")
        expect(await until(c, "document.querySelector('.told').style.opacity === '1'", 3), "the words arrive")

    async with Chrome((1440, 900)) as c:
        await c.open(base, 0)
        await until(c, READY, 40)
        expect(await tab(c, "document.activeElement.matches('.go')"), "Tab reaches Open thread")
        await c.key("Enter")
        expect(await until(c, "document.activeElement.matches('.told h2')", 6), "the focus follows down to the clients")
        found = await tab(c, "(f=>f.matches('.phone iframe') && f.contentDocument.activeElement.textContent.trim()==='Approve')(document.activeElement)")
        expect(found, f"Tab reaches Approve on the phone ({found} times)")
        expect(await c.js(ANSWER) == "open", "the page does not answer for somebody who is at it")
        await c.key("Enter")
        expect(await until(c, ANSWER + " === 'yes'", 5), "Enter approves")
        expect(await tab(c, "document.activeElement.matches('.on')", 12), "Tab leaves the phone again")
        await c.key("Enter")
        await asyncio.sleep(0.5)
        expect(await c.js("Math.abs(document.querySelector('.weight').getBoundingClientRect().top) < 5"), "a link goes on to the next part")

    for size, calm in (((1440, 900), False), ((390, 844), False), ((1440, 900), True)):
        async with Chrome(size, calm=calm, mobile=size[0] < 900) as c:
            name = f"{size[0]} px{', reduced motion' if calm else ''}"
            await c.open(base, 1)
            if size[0] > 900:
                await until(c, READY, 40)
            await slide(c, CLIENTS, 900)
            await asyncio.sleep(3)
            expect(await c.js(ANSWER) == "open", f"{name}: the question is there to be answered")
            if calm:
                await asyncio.sleep(6)
                expect(await c.js(ANSWER) == "open", f"{name}: nothing is pressed without the visitor")
                await slide(c, CLIENTS + " + innerHeight", 900)
            expect(await until(c, ANSWER + " === 'yes'", 9), f"{name}: the page answers when nobody does")
            expect("Nobody answered" in await c.js("document.querySelector('.story').textContent"), f"{name}: and says so")
            await c.js("document.querySelector('.both .again').click()")
            expect(await until(c, ANSWER + " === 'open'", 4) and await until(c, "document.querySelector('.both').classList.contains('asks')", 12), f"{name}: Ask again asks again")

    for size in ((320, 640), (360, 640), (390, 844), (768, 1024), (1024, 700), (1280, 720), (1366, 650), (1536, 730), (1920, 1080)):
        async with Chrome(size, mobile=size[0] < 1000) as c:
            await c.open(base, 1)
            small = await c.js("Math.min(...[...document.querySelectorAll('.world .pane *')].filter(e=>e.checkVisibility()&&[...e.childNodes].some(n=>n.nodeType===3&&n.data.trim())&&!e.closest('.tile')).map(e=>parseFloat(getComputedStyle(e).fontSize)).filter(Boolean))")
            low = await c.js("Math.max(...[...document.querySelectorAll('.say>*')].filter(e=>e.checkVisibility()).map(e=>e.getBoundingClientRect().bottom)) - innerHeight")
            expect(small >= 11, f"{size[0]}x{size[1]}: the smallest text in a pane has {small:.1f} px")
            expect(low < 0, f"{size[0]}x{size[1]}: the words end {-low:.0f} px above the edge")
            expect(await c.js("document.querySelector('.try').checkVisibility() && document.querySelector('.hint').checkVisibility()"), f"{size[0]}x{size[1]}: the demo can be found")

    async with Chrome((1440, 900), scripts=False) as c:
        await c.open(base, 0.5)
        text = (await c.cdp("Runtime.evaluate", expression="document.body.innerText", returnByValue=True))["result"]["value"]
        expect("Press Approve" not in text and "Approve or Decline" not in text, "without scripts nothing asks to press")
    return len(wrong)


async def main():
    base = serve(OUT)
    pages = sorted(p.relative_to(OUT).as_posix().removesuffix("index.html") for p in OUT.rglob("*.html") if "app" not in p.relative_to(OUT).parts)
    wrong = 0
    for theme in ("light", "dark"):
        async with Chrome(SIZES[0], theme=theme) as c:
            for page in pages:
                for size in SIZES:
                    await c.resize(*size)
                    c.problems.clear()
                    c.asked.clear()
                    await c.open(base + page, 0.6)
                    found = await c.js(LOOK)
                    host = base.split("/rustycrew")[0]
                    told = [f"console: {p[:200]}" for p in c.problems if "integrity" not in p]
                    told += [f"asks {u}" for u in c.asked if not u.startswith((host, "data:", "blob:"))]
                    told += [f"contrast {f}" for f in found["faint"]]
                    if found["wide"] > 0:
                        told.append(f"{found['wide']} px too wide")
                    wrong += len(told)
                    for line in told:
                        print(f"/{page} {theme} {size[0]}: {line}")
    print(f"{len(pages)} pages, {wrong} problems")
    if (OUT / "app").is_dir() and any((OUT / "app").glob("*.wasm")):
        wrong += await behaves(base)
    sys.exit(wrong > 0)


asyncio.run(main())
