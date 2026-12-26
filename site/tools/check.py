#!/usr/bin/env python3
"""Opens the pages of a built site in Chrome, in both themes and four widths.

check.py [FOLDER]            the default is target/site
Fails on an error in the console, a request to another host, a page wider than the window, and text
with less contrast than WCAG AA asks for. Text over a picture is not measured.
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
    sys.exit(wrong > 0)


asyncio.run(main())
