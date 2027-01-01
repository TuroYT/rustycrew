#!/usr/bin/env python3
"""Draws the icon of RustyCrew and writes every file made from it.

usage: scripts/icons.py        (needs rsvg-convert)

The letters R and C: the C is an open gear, with a star inside. One drawing, three tiles:
orange for the application, dark and light for pages in these colours.
"""

import math
import pathlib
import struct
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
SIZE = 512
TILES = {
    # name: (tile from, to, letters from, to, star)
    "icon": ("#ff7a3c", "#c2320c", "#ffffff", "#ffffff", "#ffffff"),
    "icon-dark": ("#2a1a14", "#120b08", "#ff8a4a", "#d63a0c", "#ffe2cf"),
    "icon-light": ("#ffffff", "#ece7e4", "#ff8a4a", "#d63a0c", "#1b1210"),
}
R = (
    "M44 140H140A72 72 0 0 1 172 276.5L220 372H150L112 291H106V372H44z"
    "M106 192V239H136A23.5 23.5 0 0 0 136 192z"
)


def number(value):
    return f"{value:.1f}".rstrip("0").rstrip(".")


def point(x, y):
    return f"{number(x)} {number(y)}"


def squircle(radius, steps=96, power=2 / 5):
    """A superellipse in the middle of the tile."""
    points = []
    for step in range(steps):
        angle = 2 * math.pi * step / steps
        x, y = math.cos(angle), math.sin(angle)
        points.append(
            point(
                SIZE / 2 + radius * math.copysign(abs(x) ** power, x),
                SIZE / 2 + radius * math.copysign(abs(y) ** power, y),
            )
        )
    return "M" + "L".join(points) + "z"


def gear(cx=354, cy=256, tip=124, base=101, hole=59, teeth=7, opening=0.66):
    """The C: a ring open on the right, with a tooth at both ends."""

    def at(radius, angle):
        return point(cx + radius * math.cos(angle), cy + radius * math.sin(angle))

    width = (2 * math.pi - 2 * opening) / (teeth * 2 - 1)
    angle = opening
    path = f"M{at(hole, angle)}L{at(base, angle)}"
    for tooth in range(teeth):
        last = tooth == teeth - 1
        start = angle + (0 if tooth == 0 else 0.16 * width)
        end = angle + width - (0 if last else 0.16 * width)
        path += f"L{at(tip, start)}A{tip} {tip} 0 0 1 {at(tip, end)}L{at(base, angle + width)}"
        angle += width
        if not last:
            path += f"A{base} {base} 0 0 1 {at(base, angle + width)}"
            angle += width
    return path + f"L{at(hole, angle)}A{hole} {hole} 0 1 0 {at(hole, opening)}z"


def star(cx=364, cy=256, radius=42, waist=0.21):
    near = radius * waist
    top, right = point(cx, cy - radius), point(cx + radius, cy)
    bottom, left = point(cx, cy + radius), point(cx - radius, cy)
    return (
        f"M{top}Q{point(cx + near, cy - near)} {right}Q{point(cx + near, cy + near)} {bottom}"
        f"Q{point(cx - near, cy + near)} {left}Q{point(cx - near, cy - near)} {top}z"
    )


def gradient(name, top, bottom):
    # In the space of the drawing: the letters and the gear share one.
    y1, y2 = (0, SIZE) if name == "tile" else (132, 380)
    return (
        f'<linearGradient id="{name}" x1="0" y1="{y1}" x2="0" y2="{y2}" gradientUnits="userSpaceOnUse">'
        f'<stop stop-color="{top}"/><stop offset="1" stop-color="{bottom}"/></linearGradient>'
    )


def svg(tile, scale=1.0, full=False):
    """`full` fills the square, for systems that cut the shape themselves."""
    top, bottom, high, low, spark = TILES[tile]
    letters = high if high == low else "url(#letters)"
    shape = f"M0 0H{SIZE}V{SIZE}H0z" if full else squircle(SIZE / 2)
    shift = number(SIZE / 2 * (1 - scale))
    place = "" if scale == 1 else f' transform="translate({shift} {shift}) scale({scale})"'
    edge = (
        ""
        if full
        else '<linearGradient id="edge" x1="0" y1="0" x2="0" y2="1"><stop stop-color="#fff" stop-opacity=".55"/>'
        '<stop offset=".5" stop-color="#fff" stop-opacity="0"/></linearGradient>'
    )
    return (
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {SIZE} {SIZE}"><defs>{gradient("tile", top, bottom)}'
        + ("" if high == low else gradient("letters", high, low))
        + f'{edge}</defs>\n<path d="{shape}" fill="url(#tile)"/>\n'
        + ("" if full else f'<path d="{squircle(SIZE / 2 - 4)}" fill="none" stroke="url(#edge)" stroke-width="6"/>\n')
        + f'<g{place} fill-rule="evenodd" fill="{letters}" stroke="{letters}" stroke-width="6" stroke-linejoin="round">'
        f'<path d="{R}"/><path d="{gear()}"/></g>\n'
        f'<path{place} d="{star()}" fill="{spark}"/></svg>\n'
    )


def render(drawing, size):
    command = ["rsvg-convert", "-w", str(size), "-h", str(size)]
    return subprocess.run(command, input=drawing.encode(), stdout=subprocess.PIPE, check=True).stdout


def png(drawing, size, target):
    (ROOT / target).write_bytes(render(drawing, size))


def ico(drawing, target, sizes=(16, 20, 24, 32, 40, 48, 64, 128, 256)):
    """Every size that Windows shows somewhere, each drawn from the vectors."""
    pictures = [render(drawing, size) for size in sizes]
    start = 6 + 16 * len(sizes)
    head = struct.pack("<HHH", 0, 1, len(sizes))
    for size, picture in zip(sizes, pictures):
        # A side of 256 is written 0.
        head += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(picture), start)
        start += len(picture)
    (ROOT / target).write_bytes(head + b"".join(pictures))


ANDROID = ROOT / "android/app/src/main/res"


def android():
    """The launcher cuts its own shape and guarantees a circle of 66 out of 108."""
    view = 800
    shift = (view - SIZE) // 2
    head = '<?xml version="1.0" encoding="utf-8"?>\n<!-- Written by scripts/icons.py. -->\n'
    top, bottom, *_ = TILES["icon"]

    def path(data, stroke):
        line = (
            '\n            android:strokeWidth="6"\n            android:strokeColor="#FFFFFF"'
            '\n            android:strokeLineJoin="round"'
            if stroke
            else ""
        )
        return (
            f'        <path\n            android:fillColor="#FFFFFF"\n            android:fillType="evenOdd"{line}'
            f'\n            android:pathData="{data}" />\n'
        )

    mark = (
        head
        + '<vector xmlns:android="http://schemas.android.com/apk/res/android"\n    android:width="108dp"\n'
        f'    android:height="108dp"\n    android:viewportWidth="{view}"\n    android:viewportHeight="{view}">\n'
        f'    <group\n        android:translateX="{shift}"\n        android:translateY="{shift}">\n'
        + path(R, True)
        + path(gear(), True)
        + path(star(), False)
        + "    </group>\n</vector>\n"
    )
    (ANDROID / "drawable/ic_launcher_foreground.xml").write_text(mark)
    (ANDROID / "drawable/ic_launcher_background.xml").write_text(
        head
        + '<shape xmlns:android="http://schemas.android.com/apk/res/android">\n    <gradient\n'
        f'        android:angle="270"\n        android:startColor="{top.upper()}"\n'
        f'        android:endColor="{bottom.upper()}" />\n</shape>\n'
    )


def main():
    for tile in TILES:
        (ROOT / f"assets/{tile}.svg").write_text(svg(tile))
    public = "crates/web/public"
    (ROOT / f"{public}/icon.svg").write_text(svg("icon"))
    for size in (192, 512):
        png(svg("icon"), size, f"{public}/icon-{size}.png")
    # Shapes cut by the system: the mark stays inside the circle of 80 % that is always shown.
    png(svg("icon", scale=0.8, full=True), 512, f"{public}/icon-maskable-512.png")
    png(svg("icon", scale=0.9, full=True), 180, f"{public}/apple-touch-icon.png")
    png(svg("icon"), 256, "crates/desktop/icons/rustycrew.png")
    ico(svg("icon"), "crates/desktop/windows/rustycrew.ico")
    png(svg("icon", scale=0.9, full=True), 1024, "ios/App/Assets.xcassets/AppIcon.appiconset/AppIcon.png")
    if ANDROID.is_dir():
        android()


if __name__ == "__main__":
    main()
