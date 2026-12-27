#!/usr/bin/env python3
"""Draws the nine letters of the title from the two of the icon, and prepares their cutting.

parts/letters.svg  the outlines    img/letters.webp  R distance to the outline, G when the
js/letters.json    what plate.js                     nearest point is cut (0 to 1), B which
                   needs                             letter
Needs numpy, scipy, shapely and Pillow.
"""
import json, math, pathlib, re, sys
import numpy as np
from PIL import Image
from scipy.spatial import cKDTree
from shapely.geometry import Polygon, box, Point
from shapely.affinity import translate, scale
from shapely.ops import unary_union
from shapely import contains_xy

SITE = pathlib.Path(__file__).resolve().parent.parent
ICON = (SITE.parent / "assets/icon.svg").read_text()

def arc(p, q, r, big, sweep, n=48):
    (x1, y1), (x2, y2) = p, q
    dx, dy = (x1 - x2) / 2, (y1 - y2) / 2
    d2 = dx * dx + dy * dy
    r = max(r, math.sqrt(d2))
    k = math.sqrt(max(0, (r * r - d2) / d2)) * (-1 if big == sweep else 1)
    cx, cy = k * dy + (x1 + x2) / 2, -k * dx + (y1 + y2) / 2
    a, b = math.atan2(y1 - cy, x1 - cx), math.atan2(y2 - cy, x2 - cx)
    if sweep and b < a: b += 2 * math.pi
    if not sweep and b > a: b -= 2 * math.pi
    return [(cx + r * math.cos(a + (b - a) * i / n), cy + r * math.sin(a + (b - a) * i / n)) for i in range(1, n + 1)]

def path(d):
    """The few path commands the icon uses."""
    t = re.findall(r"[MLHVAQZz]|-?(?:\d+(?:\.\d+)?|\.\d+)", d)
    i, rings, cur, cmd = 0, [], [], None
    def num():
        nonlocal i
        i += 1
        return float(t[i - 1])
    while i < len(t):
        if t[i].isalpha():
            cmd = t[i]; i += 1
            if cmd in "Zz":
                rings.append(cur); cur = []
                continue
        if cmd == "M": cur = [(num(), num())]; cmd = "L"
        elif cmd == "L": cur.append((num(), num()))
        elif cmd == "H": cur.append((num(), cur[-1][1]))
        elif cmd == "V": cur.append((cur[-1][0], num()))
        elif cmd == "A":
            r = num(); num(); num(); big = num() > 0; sweep = num() > 0
            cur += arc(cur[-1], (num(), num()), r, big, sweep, 12 if r > 100 else 48)
        elif cmd == "Q":
            a, c, b = cur[-1], (num(), num()), None
            b = (num(), num())
            cur += [((1-u)**2*a[0]+2*u*(1-u)*c[0]+u*u*b[0], (1-u)**2*a[1]+2*u*(1-u)*c[1]+u*u*b[1]) for u in np.linspace(0, 1, 25)[1:]]
    out = Polygon(rings[0])
    for hole in rings[1:]: out = out.difference(Polygon(hole))
    return out

ds = re.findall(r'<path d="([^"]+)"', ICON)
iconR, iconC, iconStar = path(ds[2]).buffer(3), path(ds[3]).buffer(3), path(ds[4])
# A counter that is cut all round would fall out: a tab holds the one of the R.
iconR = iconR.difference(box(109, 230, 119, 300))
R = translate(iconR, -41, -137)
C = translate(iconC, -iconC.bounds[0], -256 + 119)
star = translate(iconStar, -iconC.bounds[0], -256 + 119)
H, S, B = 238, 65, 55
round_ = lambda p: p.buffer(-3).buffer(3)
circle = lambda x, y, r: Point(x, y).buffer(r, 64)
U = unary_union([box(0, 0, 184, 146), circle(92, 146, 92)]).difference(unary_union([box(S, -5, 184 - S, 146), circle(92, 146, 92 - S)]))
r = (H + B) / 4; w = 176
top = unary_union([circle(r, r, r), box(r, 0, w, 2 * r)]).difference(unary_union([circle(r, r, r - B), box(r, B, w + 9, 2 * r - B)]))
low = unary_union([circle(w - r, H - r, r), box(4, H - 2 * r, w - r, H)]).difference(unary_union([circle(w - r, H - r, r - B), box(-9, H - 2 * r + B, w - r, H - B)]))
S_ = unary_union([top, low]).difference(unary_union([box(w - r, r, w + 9, r).buffer(0)]))
top = top.difference(box(r + (w - 2 * r) , B, w + 9, 2 * r))
S_ = unary_union([top, low.difference(box(-9, H - 2 * r, r - 1 if r < w - r else w - r, H - B))])
T = unary_union([box(0, 0, 178, B), box(89 - S / 2, 0, 89 + S / 2, H)])
Y = Polygon([(0, 0), (73, 0), (99, 72), (125, 0), (198, 0), (99 + S / 2, 148), (99 + S / 2, H), (99 - S / 2, H), (99 - S / 2, 148)])
E = unary_union([box(0, 0, S, H), box(0, 0, 152, B), box(0, (H - B) / 2, 140, (H + B) / 2), box(0, H - B, 152, H)])
W = Polygon([(0, 0), (66, 0), (87, 136), (111, 28), (157, 28), (181, 136), (202, 0), (268, 0), (224, H), (156, H), (134, 134), (112, H), (44, H)])
U, S_, T, Y, E, W = map(round_, (U, S_, T, Y, E, W))
GAP = 20
def row(letters):
    x, out = 0, []
    for name, shape, gap in letters:
        out.append((name, translate(shape, x - shape.bounds[0], 0))); x += shape.bounds[2] - shape.bounds[0] + gap
    return out, x - letters[-1][2]
one, w1 = row([("R", R, GAP), ("U", U, GAP), ("S", S_, GAP - 4), ("T", T, 2), ("Y", Y, 0)])
two, w2 = row([("C", C, GAP - 6), ("R", R, GAP), ("E", E, GAP - 6), ("W", W, 0)])
k = w1 / w2
M, LEAD = 40, 26
place = lambda p, s, dy: translate(scale(p, s, s, origin=(0, 0)), M, M + dy)
shapes = [(n, place(p, 1, 0)) for n, p in one] + [(n, place(p, k, H + LEAD)) for n, p in two]
shapes.append(("star", place(translate(star, 0, 0), k, H + LEAD)))
width, height = w1 + 2 * M, H + LEAD + H * k + 2 * M + 4

def rings(p):
    for g in getattr(p, "geoms", [p]):
        yield list(g.exterior.coords)
        for i in g.interiors: yield list(i.coords)
def d_of(p): return "".join("M" + "L".join(f"{x:.1f} {y:.1f}" for x, y in r[:-1]) + "Z" for r in rings(p.simplify(0.12)))

if "--check" in sys.argv:
    assert all(r[0] == r[-1] for _, p in shapes for r in rings(p)) and all(p.is_valid for _, p in shapes)
    print(f"{len(shapes) - 1} letters, 1 star\nevery outline is closed"); raise SystemExit

svg = "\n".join(f'<path data-letter="{n}" d="{d_of(p)}"/>' for n, p in shapes)
open(SITE / "parts/letters.svg", "w").write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width:.1f} {height:.1f}">{svg}</svg>')

# Four heads cut at the same time, one for each agent.
crew = [[0, 1], [2, 3, 4], [5, 9, 6], [7, 8]]
bx = iconC.bounds[0]
gear = (M + (352 - bx) * k, M + H + LEAD + (256 - 256 + 119) * k, k)
pts, when, owner, heads, ends = [], [], [], [], [0] * 10
for jobs in crew:
    leg, pos, at = [], None, 0
    for j in jobs:
        for ring in rings(shapes[j][1]):
            ring = np.array(ring)
            s = np.argmin(ring[:-1] @ [1, 1]); ring = np.vstack([ring[s:-1], ring[:s + 1]])
            if pos is not None: at += np.hypot(*(ring[0] - pos)) * 0.35
            seg = np.hypot(*np.diff(ring, axis=0).T); cum = np.r_[0, np.cumsum(seg)]
            n = int(cum[-1]); u = np.linspace(0, cum[-1], n, endpoint=False)
            p = np.c_[np.interp(u, cum, ring[:, 0]), np.interp(u, cum, ring[:, 1])]
            leg.append((j, p, at + u)); at += cum[-1]; pos = ring[-1]
    track = []
    for j, p, u in leg:
        u = u / at
        pts.append(p); when.append(u); owner += [j] * len(p); ends[j] = max(ends[j], u[-1])
        track += [[round(float(a), 1) for a in (*q, 1000 * v)] for q, v in zip(p[::6], u[::6])] + [[round(float(p[-1][0]), 1), round(float(p[-1][1]), 1), round(1000 * float(u[-1]), 1)]]
    heads.append(track)
pts, when, owner = np.vstack(pts), np.concatenate(when), np.array(owner)
TW = 1280; TH = round(TW * height / width)
gx, gy = np.meshgrid((np.arange(TW) + .5) * width / TW, (np.arange(TH) + .5) * height / TH)
near, idx = cKDTree(pts).query(np.c_[gx.ravel(), gy.ravel()])
inside = np.zeros(gx.size, bool)
for _, p in shapes: inside |= contains_xy(p, gx.ravel(), gy.ravel())
sd = np.where(inside, -near, near)
RANGE = 32
img = np.stack([np.clip(sd / RANGE * 127 + 128, 0, 255), when[idx] * 255, owner[idx] * 25 + 12], -1).round().astype("uint8").reshape(TH, TW, 3)
Image.fromarray(img).save(SITE / "img/letters.webp", lossless=True, quality=100, method=6)
centres = [[round(float(c), 1) for c in p.envelope.centroid.coords[0]] for _, p in shapes]
json.dump({"w": round(width, 1), "h": round(height, 1), "range": RANGE, "ends": [round(float(e), 4) for e in ends], "centres": centres, "heads": heads, "rules": [round(float(v), 1) for v in (M, M + H, M + H + LEAD, M + H + LEAD + H * k)], "gear": [round(float(v), 2) for v in gear]}, open(SITE / "js/letters.json", "w"), separators=(",", ":"))
print(TW, TH, width, height, ends)
