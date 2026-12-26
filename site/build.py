#!/usr/bin/env python3
"""Builds the site into one folder that GitHub Pages can serve. See README.md.

build.py [--app DIR --licenses FILE] [--out DIR]
--app  the web client built with its feature `demo` (see README.md). Without it the pages are
       built all the same, and the demo says that it is missing.
--licenses  the licences of the crates in the client, from scripts/third-party-licenses.sh.
"""
import argparse
import gzip
import html
import json
import math
import os
import pathlib
import re
import shutil
import sys
from urllib.parse import unquote, urlsplit

from markdown_it import MarkdownIt

SITE = pathlib.Path(__file__).resolve().parent
ROOT = SITE.parent
GUIDE = ROOT / "docs/guide"
HOME = "https://turoyt.github.io/rustycrew/"
REPO = "https://github.com/TuroYT/rustycrew"
GROUPS = ["Start", "Work", "Set up", "Reference", "Help"]
CUT = {chr(c) for c in range(32, 127)} | set("‘’“”")  # what a title may be written with

args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
args.add_argument("--app", type=pathlib.Path)
args.add_argument("--licenses", type=pathlib.Path)
args.add_argument("--out", type=pathlib.Path, default=ROOT / "target/site")
args = args.parse_args()
OUT = args.out.resolve()
problems = []
esc = html.escape


def read(name):
    return (SITE / name).read_text(encoding="utf-8")


def write(path, text):
    file = OUT / path
    file.parent.mkdir(parents=True, exist_ok=True)
    file.write_text(text, encoding="utf-8")


# ---- What every page has ----------------------------------------------------------------------

def head(root, path, title, about, image="img/share.png"):
    """`root` leads from the page to the home page, `path` is the address of the page."""
    robots = '<meta name="robots" content="noindex">' if path is None else f'<link rel="canonical" href="{HOME}{path}">'
    return f"""<meta name="theme-color" content="#ffffff" media="(prefers-color-scheme: light)">
<meta name="theme-color" content="#181b1f" media="(prefers-color-scheme: dark)">
{robots}
<link rel="icon" href="{root}img/icon.svg" type="image/svg+xml">
<meta property="og:type" content="website">
<meta property="og:site_name" content="RustyCrew">
<meta property="og:title" content="{esc(title)}">
<meta property="og:description" content="{esc(about)}">
<meta property="og:url" content="{HOME}{path or ''}">
<meta property="og:image" content="{HOME}{image}">
<meta property="og:image:width" content="1200">
<meta property="og:image:height" content="630">
<meta property="og:image:alt" content="An unofficial, lighter T3 Code in Rust, without telemetry. Beside the words, the gear of RustyCrew and its desktop app">
<meta name="twitter:card" content="summary_large_image">"""


def nav(root, here=""):
    link = lambda to, text: f'<a href="{root}{to}"{" aria-current=page" if here == to else ""}>{text}</a>'
    return f"""<header class="nav">
  <a class="mark" href="{root or './'}" aria-label="RustyCrew, the home page"><img src="{root}img/icon.svg" alt="" width="34" height="34"><span>RustyCrew</span></a>
  <nav aria-label="Main">{link('guide/', 'Docs')}{link('demo/', 'Demo')}<a href="{REPO}">Source</a></nav>
</header>"""


def foot(root):
    return f"""<footer class="foot">
  <img src="{root}img/icon-dark.svg" alt="" width="72" height="72" loading="lazy">
  <p>RustyCrew is an unofficial port of <a href="https://github.com/pingdotgg/t3code">T3 Code</a> to Rust. It is not affiliated with T3 Tools and not endorsed by them. MIT licence.</p>
  <p class="links"><a href="{REPO}">Source</a><a href="{root}guide/">Docs</a><a href="{REPO}/issues">Issues</a><a href="{root}licences/">Licences</a></p>
</footer>"""


def page(root, path, title, about, body, styles=(), scripts=(), here="", classes=""):
    links = "".join(f'<link rel="stylesheet" href="{root}css/{s}.css">\n' for s in ("site", *styles))
    code = "".join(f'<script type="module" src="{root}js/{s}.js"></script>\n' for s in scripts)
    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">
<title>{esc(title)}</title>
<meta name="description" content="{esc(about)}">
{head(root, path, title, about)}
<link rel="preload" href="{root}fonts/rc-cut.woff2" as="font" type="font/woff2" crossorigin>
<link rel="preload" href="{root}fonts/atkinson-next.woff2" as="font" type="font/woff2" crossorigin>
{links}<script>document.documentElement.classList.add('js')</script>
{code}</head>
<body{f' class="{classes}"' if classes else ''}>
{body}
</body>
</html>
"""


# ---- The crew, drawn for the first paint. js/pane.js draws the same afterwards ----------------

VERB = {"command": "Ran", "read": "Read", "search": "Searched", "edit": "Edited"}
MARK = {"ledger": "LR", "atlas": "AS", "homepage": "HE"}


def icon(name):
    return f'<svg class="ico" viewBox="0 0 24 24" aria-hidden="true"><use href="#i-{name}"/></svg>'


def tool(kind, title, more="", output=""):
    out = "\n".join(output.rstrip().split("\n")[-3:])
    out = f"<pre>{esc(out, quote=False)}</pre>" if kind == "command" and output else ""
    return f'<div class="tool">{icon(kind)}<span>{VERB[kind]}</span><em>{esc(title, quote=False)}</em>{more}</div>{out}'


def row(beat):
    (kind, v), = beat.items()
    if kind == "user":
        return f'<p class="mine">{esc(v, quote=False)}</p>'
    if kind == "say":
        return f"<p>{esc(v.replace('`', ''), quote=False)}</p>"
    if kind == "look":
        return tool("search", v[0])
    if kind == "read":
        return tool("read", v)
    if kind == "edit":
        lines = v[1].split("\n")[1:]
        count = lambda sign: sum(line.startswith(sign) for line in lines)
        return tool("edit", v[0], f"<ins>+{count('+')}</ins> <del>-{count('-')}</del>")
    if kind == "run":
        return tool("command", v[0], output="".join(v[1]))
    raise SystemExit(f"crew.json: nothing draws {kind}")


def pane(part, i, classes):
    beats, asks = part["beats"][: part["done"]], part["beats"][part["done"]]
    asks = asks.get("ask") if isinstance(asks, dict) else None
    feed = "".join(row(b) for b in beats[-(4 if asks else 5):])
    if asks:
        feed += f'<div class="card"><h3>Command approval</h3><p>{esc(asks[1])}</p><kbd>{esc(asks[0])}</kbd><div><button type="button" class="yes">Approve</button><button type="button" class="no">Decline</button></div></div>'
    brand = {"claude": ("claude", "0 0 256 257"), "codex": ("openai", "100 100 411 411")}.get(part["agent"])
    logo = f'<svg class="logo {brand[0]}" viewBox="{brand[1]}" aria-hidden="true"><use href="#i-{brand[0]}"/></svg>' if brand else icon("bot")
    lone = "lone" in classes or "near" in classes
    title = f'<b>{esc(part["title"])}</b>' if lone else f'<b><button type="button" class="pick">{esc(part["title"])}</button></b>'
    go = "" if lone else '<button type="button" class="go">Open thread</button>'
    return f"""<article class="pane{classes}" data-id="{part['id']}" data-state="{'needs_approval' if asks else 'running'}" style="--i:{i}">
<header><span class="tile {part['project']}" aria-hidden="true">{MARK[part['project']]}</span>{title}{logo}</header>
<div class="feed">{feed}</div>
<footer><svg class="cog" viewBox="230 132 248 248" aria-hidden="true"><use href="#i-cog"/></svg><span class="state">{'Approval' if asks else 'Working'}</span><time></time>{go}</footer></article>"""


# ---- What it weighs ---------------------------------------------------------------------------

# A gear in the pictures img/cog-*.webp: `cog` in js/gear.js draws it on 256 units, seen from above
# at an angle of 1.02. STEP is its thickness as seen, FOOT the empty rim under it.
WIDE, THICK, LEAN = 256, 26, 1.02
STEP = THICK * math.sin(LEAN)
FOOT, HIGH = 14.5, 170


def cogs(parts, unit, under=0.0):
    """A stack as high as its parts together, one gear for each `unit`. A gear that is only part of
    one is sunk into the gear below, so the height is exact."""
    out, done = "", under
    for coat, size in parts:
        n = size / unit
        for i in range(math.ceil(n - 0.02)):
            k = done + min(i, max(n - 1, 0))
            top = coat == "rust" and i + 1 >= n - 0.02
            name = "mark-a" if top else f"{coat}-{'ab'[(i + (coat != 'steel')) % 2]}"
            out += f'<img src="img/cog-{name}.webp" alt="" width="512" height="340" loading="lazy" style="--k:{k:.3f}">'
        done += n
    return out, done


def ghosts(size, unit):
    """What is not ours but needed: gears in outline, under ours."""
    n, w, c = size / unit, (2 * math.pi - 1.32) / 13, math.cos(LEAN)
    edge, a = [(101, .66)], .66
    for t in range(7):
        s, e = a + (0.16 * w if t else 0), a + w - (0.16 * w if t < 6 else 0)
        edge += [(124, s + (e - s) * i / 5) for i in range(6)] + [(101, a + w)]
        a += w
        if t < 6:
            edge += [(101, a + w * i / 5) for i in range(1, 6)]
            a += w
    edge += [(59, a - (a - .66) * i / 40) for i in range(41)]
    high = n * STEP + HIGH - STEP

    def face(at, turn, more=""):
        points = " ".join(f"{128 + r * math.cos(b + turn):.1f},{high - FOOT - 124 * c - 1 - at * STEP + r * math.sin(b + turn) * c:.1f}" for r, b in edge)
        return f'<polygon points="{points}"{more}/>'

    out = ""
    for i in range(math.ceil(n - 0.02)):
        k, turn = min(i, n - 1), 0.19 if i % 2 else -0.19
        out += face(k, turn) + "".join(face(k + j / 8, turn, ' class="in"') for j in range(1, 8)) + face(k + 1, turn)
    return f'<svg class="ghosts" viewBox="0 0 {WIDE} {high:.0f}" aria-hidden="true">{out}</svg>', n


def weights():
    """The stacks of the home page and the figures in its text, all from weight.json."""
    w = json.loads(read("weight.json"))
    ours, theirs, unit = w["rustycrew"], w["t3code"], w["rustycrew"]["disk"]
    mb = lambda n: f"{n / 1e6:.0f} MB"

    def stack(parts, extra=0, more=""):
        below, high = ghosts(extra, unit) if extra else ("", 0.0)
        inside, high = cogs(parts, unit, high)
        return f'<div class="stack" style="--n:{high:.3f}">{below}{inside}{more}</div>'

    pairs, tall = [], 0.0  # of the highest stack, in gears
    for key, title in (("disk", "On disk"), ("memory", "In memory, idle"), ("download", "To download")):
        if not (ours[key] and theirs[key]):
            continue
        steel, borrowed, names = [("steel", theirs[key])], "", ""
        tall = max(tall, theirs[key] / unit, ours[key] / unit)
        if key == "disk":
            app = theirs["disk"] - theirs["electron"]
            steel = [("iron", app), ("steel", theirs["electron"])]
            borrowed = f'<span>and {mb(w["webview"])} it borrows, in outline</span>'
            for text, size, at in (("Electron, which is a browser and Node", theirs["electron"], app + theirs["electron"] / 2), ("T3 Code itself", app, app - unit)):
                names += f'<p class="part" style="--at:{at / unit:.2f}"><b>{mb(size)}</b> {text}</p>'
        pairs.append(f"""<div class="pair {key}">
{stack(steel)}{stack([("rust", ours[key])], w["webview"] if borrowed else 0, names)}
<h3>{title}</h3>
<p>T3 Code<b>{mb(theirs[key])}</b></p><p>RustyCrew<b>{mb(ours[key])}</b>{borrowed}</p>
</div>""")
    return {"stacks": f'<div class="stacks" data-n="{len(pairs)}" style="--tall:{tall * STEP / WIDE + 0.52:.3f}">' + "\n".join(pairs) + "</div>", "ours": mb(unit), "total": f'{theirs["disk"] / 1e6:.0f}', "webview": mb(w["webview"]), "version": theirs["version"], "day": w["day"]}


# ---- The client -------------------------------------------------------------------------------

def app():
    """Copies the client, and returns what it weighs on the way, in words."""
    if not args.app:
        write("app/index.html", "<!doctype html><title>RustyCrew</title><p>The site was built without the web client. See site/README.md.</p>")
        return "missing"
    shutil.copytree(args.app, OUT / "app", ignore=shutil.ignore_patterns(".trunk-lock"))
    # Whoever hands out the client hands out its licences.
    if not args.licenses:
        raise SystemExit("--app needs --licenses FILE: write it with scripts/third-party-licenses.sh")
    write("licences/THIRD_PARTY_LICENSES.txt", args.licenses.read_text(encoding="utf-8"))
    file = OUT / "app/index.html"
    text = file.read_text(encoding="utf-8")
    # This client keeps its settings in memory, and takes its look from the address.
    for old, new in [
        ('href="/icon.svg"', 'href="./icon.svg"'),
        ('href="/fonts/atkinson-next.woff2"', 'href="./fonts/atkinson-next.woff2"'),
        ('href="/fonts/rc-cut.woff2"', 'href="./fonts/rc-cut.woff2"'),
        ('JSON.parse(localStorage.getItem("rustycrew.prefs")) ?? {}', '{ theme: new URLSearchParams(location.search).get("theme") }'),
        # Beside the home page the client may take the keyboard only when js/clients.js lets it.
        ("<title>RustyCrew</title>", '<title>RustyCrew, a demo with made-up data</title>\n    <meta name="robots" content="noindex" />\n    <script>if (/[?&]crew=1/.test(location.search)) { const focus = HTMLElement.prototype.focus; HTMLElement.prototype.focus = function (o) { if (window.mayFocus?.()) focus.call(this, { ...o, preventScroll: true }); }; }</script>'),
    ]:
        if old not in text:
            raise SystemExit(f"{file}: {old} is not there any more")
        text = text.replace(old, new)
    file.write_text(text, encoding="utf-8")
    loaded = [f for f in (OUT / "app").rglob("*") if f.suffix in (".wasm", ".js", ".css", ".html")]
    size = sum(len(gzip.compress(f.read_bytes(), 6)) for f in loaded) + sum(f.stat().st_size for f in (OUT / "app/fonts").glob("*.woff2") if re.search(r"^rc-cut|^atkinson-(next|mono)\.", f.name))
    return f"{size / 1e6:.1f} MB"


FONTS = {"rc-cut-OFL.txt": "RC Cut", "atkinson-next-OFL.txt": "Atkinson Hyperlegible Next", "atkinson-mono-OFL.txt": "Atkinson Hyperlegible Mono"}


def licences():
    """The licence of RustyCrew, those of what it is ported from and of what the client is made of."""
    third = OUT / "licences/THIRD_PARTY_LICENSES.txt"
    more = '<li><a href="THIRD_PARTY_LICENSES.txt">The Rust crates</a><span>The libraries compiled into the program and into the demo of this site.</span></li>' if third.exists() else ""
    text = "\n".join(f'<section><h2 id="{name.lower()}">{title}</h2><pre class="legal">{esc((ROOT / name).read_text(encoding="utf-8").strip())}</pre></section>' for name, title in (("LICENSE", "RustyCrew"), ("NOTICE", "What it is ported from")))
    fonts = "".join(f'<li><a href="../fonts/{file.name}">{FONTS[file.name]}</a><span>The font, under the SIL Open Font License.</span></li>' for file in sorted((SITE / "fonts").glob("*.txt")))
    write("licences/index.html", page("../", "licences/", "Licences: RustyCrew", "The licences of RustyCrew and of what it is made of.", f"""<a class="skip" href="#text">Skip the menu</a>
{nav('../')}
<main id="text" class="shelf"><div class="top"><h1>Licences</h1></div>
<section><h2>In files</h2><ul>{more}{fonts}</ul></section>
{text}
</main>
{foot('../')}""", ["guide"]))


# ---- The guide --------------------------------------------------------------------------------

def slug(text, used):
    """The anchor GitHub gives a heading."""
    base = re.sub(r"[^\w\- ]", "", text.lower()).replace(" ", "-")
    name, n = base, 0
    while name in used:
        n += 1
        name = f"{base}-{n}"
    used.add(name)
    return name


def front(file):
    text = file.read_text(encoding="utf-8")
    m = re.match(r"---\n(.*?)\n---\n", text, re.S)
    if not m:
        raise SystemExit(f"{file}: no front matter")
    meta = dict(line.split(": ", 1) for line in m[1].splitlines())
    for key in ("title", "description", "group", "order"):
        if key not in meta:
            raise SystemExit(f"{file}: no {key}")
    if meta["group"] not in GROUPS:
        raise SystemExit(f"{file}: the group {meta['group']} is not known")
    if odd := set(meta["title"]) - CUT:
        raise SystemExit(f"{file}: the font of the titles has no {' '.join(odd)}")
    return meta | {"slug": file.stem, "order": int(meta["order"]), "text": text[m.end():], "file": file}


def plain(tokens):
    return "".join(" " if t.type in ("softbreak", "hardbreak") else t.content for t in tokens if t.type in ("text", "code_inline", "softbreak", "hardbreak"))


def rewrite(address, source):
    """A link of the Markdown, as the site has it."""
    if re.match(r"[a-z]+:|#|//", address):
        return address
    path, _, anchor = address.partition("#")
    target = (source.parent / path).resolve()
    anchor = f"#{anchor}" if anchor else ""
    if not target.exists():
        problems.append(f"{source.relative_to(ROOT)}: {address} leads nowhere")
    elif target.parent == GUIDE and target.suffix == ".md":
        return f"../{target.stem}/{anchor}"
    elif target.parent == GUIDE / "images":
        return f"../images/{target.name}"
    return f"{REPO}/blob/main/{os.path.relpath(target, ROOT)}{anchor}"


def render(p, md, index):
    """The HTML of a page and its table of contents. Fills the index of the search."""
    tokens, used, contents = md.parse(p["text"]), set(), []
    section = {"p": p["slug"], "t": p["title"], "h": "", "a": "", "x": p["description"]}
    index.append(section)
    skip = 0
    for i, t in enumerate(tokens):
        if t.type == "heading_open":
            line = tokens[i + 1]
            name = plain(line.children)
            anchor = slug("".join(c.content for c in line.children), used)
            if t.tag == "h1":
                skip = i + 3
                continue
            t.attrSet("id", anchor)
            if t.tag == "h2":
                contents.append((anchor, name))
            section = {"p": p["slug"], "t": p["title"], "h": name, "a": anchor, "x": ""}
            index.append(section)
        elif t.type == "inline":
            if tokens[i - 1].type != "heading_open":
                section["x"] += " " + plain(t.children)
            for c in t.children:
                for key in ("href", "src"):
                    if value := c.attrGet(key):
                        c.attrSet(key, rewrite(value, p["file"]))
        elif t.type == "fence":
            section["x"] += " " + t.content
        if t.type in ("html_block", "inline") and "<" in t.content:
            fix = lambda m: f'{m[1]}="{rewrite(m[2], p["file"])}"'
            for c in [t, *(t.children or [])]:
                if c.type in ("html_block", "html_inline"):
                    c.content = re.sub(r'(src|srcset|href)="([^"]+)"', fix, c.content)
    body = md.renderer.render(tokens[skip:], md.options, {})
    body = re.sub(r'<(h[2-4]) id="([^"]+)">(.*?)</\1>', r'<\1 id="\2">\3 <a class="anchor" href="#\2" aria-label="Link to this part">#</a></\1>', body)
    body = body.replace("<table>", '<div class="wide"><table>').replace("</table>", "</table></div>")
    body = re.sub(r"<pre><code[^>]*>", '<div class="code"><pre tabindex="0"><code>', body).replace("</code></pre>", "</code></pre></div>")
    body = body.replace("<img ", '<img loading="lazy" ')
    return body, contents


def guide():
    pages = sorted((front(f) for f in GUIDE.glob("*.md")), key=lambda p: (GROUPS.index(p["group"]), p["order"]))
    if (GUIDE / "images").is_dir():
        shutil.copytree(GUIDE / "images", OUT / "guide/images")
    md = MarkdownIt("commonmark", {"html": True}).enable(["table", "strikethrough"])
    index = []

    def menu(root, here=None):
        out = ""
        for group in GROUPS:
            items = "".join(
                f'<li><a href="{root}{p["slug"]}/"{" aria-current=page" if p is here else ""}>{esc(p["title"])}</a></li>'
                for p in pages if p["group"] == group)
            out += f"<li><b>{group}</b><ul>{items}</ul></li>" if items else ""
        return f'<ul class="menu">{out}</ul>'

    find = '<search class="find"><label for="q">Search the guide</label><input id="q" type="search" autocomplete="off" placeholder="approval, --host, worktree" aria-controls="found"><div id="found" aria-live="polite"></div></search>'
    for i, p in enumerate(pages):
        body, contents = render(p, md, index)
        toc = "".join(f'<li><a href="#{a}">{esc(t)}</a></li>' for a, t in contents)
        toc = f'<nav class="toc" aria-label="On this page"><b>On this page</b><ul>{toc}</ul></nav>' if len(contents) > 1 else ""
        around = ""
        if i:
            around += f'<a rel="prev" href="../{pages[i - 1]["slug"]}/"><span>Before</span>{esc(pages[i - 1]["title"])}</a>'
        if i + 1 < len(pages):
            around += f'<a rel="next" href="../{pages[i + 1]["slug"]}/"><span>Next</span>{esc(pages[i + 1]["title"])}</a>'
        source = p["file"].relative_to(ROOT)
        write(f"guide/{p['slug']}/index.html", page(
            "../../", f"guide/{p['slug']}/", f"{p['title']}: RustyCrew guide", p["description"],
            f"""<a class="skip" href="#text">Skip the menu</a>
{nav('../../', '')}
<div class="guide">
<div class="side"><details class="pages"><summary>All pages</summary><div>{find}<nav aria-label="Guide">{menu('../', p)}</nav></div></details></div>
<main id="text"><h1>{esc(p['title'])}</h1>
<p class="about">{esc(p['description'])}</p>
<article>
{body}</article>
<p class="edit"><a href="{REPO}/edit/main/{source}">Edit this page on GitHub</a></p>
<nav class="around" aria-label="Pages before and after">{around}</nav></main>
{toc}
</div>
{foot('../../')}""", ["guide"], ["copy", "guide"]))
    lists = ""
    for group in GROUPS:
        items = "".join(f'<li><a href="{p["slug"]}/">{esc(p["title"])}</a><span>{esc(p["description"])}</span></li>' for p in pages if p["group"] == group)
        lists += f"<section><h2>{group}</h2><ul>{items}</ul></section>" if items else ""
    about = "How to build, use and keep RustyCrew."
    write("guide/index.html", page("../", "guide/", "RustyCrew guide", about, f"""<a class="skip" href="#text">Skip the menu</a>
{nav('../', 'guide/')}
<main id="text" class="shelf"><div class="top"><h1>Guide</h1>{find}</div>
{lists}
<section><h2>Inside</h2><ul><li><a href="{REPO}/blob/main/docs/ARCHITECTURE.md">Architecture</a><span>The crates, and the path of a message. For people who want to change the code.</span></li><li><a href="{REPO}/blob/main/CONTRIBUTING.md">Contributing</a><span>How to build, test and send a change.</span></li></ul></section>
</main>
{foot('../')}""", ["guide"], ["guide"], here="guide/"))
    for s in index:
        s["x"] = re.sub(r"\s+", " ", s["x"]).strip()
    write("guide/search.json", json.dumps(index, ensure_ascii=False, separators=(",", ":")))
    return pages


# ---- Links ------------------------------------------------------------------------------------

def check():
    """Every address inside the site must lead somewhere."""
    ids, texts = {}, {}
    for file in OUT.rglob("*.html"):
        if (OUT / "app") in file.parents:
            continue
        texts[file] = text = file.read_text(encoding="utf-8")
        names = re.findall(r'\sid="([^"]+)"', text)
        ids[file] = set(names)
        for name in {n for n in names if names.count(n) > 1}:
            problems.append(f"{file.relative_to(OUT)}: two things are called {name}")
    for file, text in texts.items():
        for address in re.findall(r'\s(?:href|src|srcset|poster)="([^"]+)"', text):
            address = html.unescape(address)
            if address.startswith(HOME):
                target = OUT / address[len(HOME):]
            elif address.startswith("/rustycrew/"):
                target = OUT / unquote(urlsplit(address).path)[len("/rustycrew/"):]
            elif re.match(r"[a-z]+:", address):
                continue
            else:
                path = unquote(urlsplit(address).path)
                target = (file.parent / path) if path else file
            if target.is_dir():
                target /= "index.html"
            anchor = urlsplit(address).fragment
            if not target.exists():
                problems.append(f"{file.relative_to(OUT)}: {address} leads nowhere")
            elif anchor and target.resolve() in ids and anchor not in ids[target.resolve()]:
                problems.append(f"{file.relative_to(OUT)}: {address} has no such part")


def main():
    if OUT.exists():
        if any(OUT.iterdir()) and not (OUT / "js/home.js").exists():
            raise SystemExit(f"{OUT} is not a site that this script built. Empty it first.")
        shutil.rmtree(OUT)
    for folder in ("css", "js", "fonts", "img"):
        shutil.copytree(SITE / folder, OUT / folder)
    for name in ("icon.svg", "icon-dark.svg"):
        shutil.copy(ROOT / "assets" / name, OUT / "img" / name)
    story = ROOT / "crates/web/src/demo/crew.json"
    crew = json.loads(story.read_text(encoding="utf-8"))
    write("js/crew.json", json.dumps(crew, ensure_ascii=False, separators=(",", ":")))
    size = app()

    home = read("index.html")
    title, about = (html.unescape(re.search(p, home)[1]) for p in (r"<title>(.*?)</title>", r'name="description" content="(.*?)"'))
    for mark, text in {
        "head": head("", "", title, about), "sprite": read("parts/sprite.svg"), "nav": nav(""), "footer": foot(""), "size": size, **weights(),
        "letters": read("parts/letters.svg"),
        "panes": "\n".join(pane(p, i, " chosen" if i == 0 else "") for i, p in enumerate(crew)),
        "lone": "".join(pane(p, 0, " lone") for p in crew if p["id"] == "name"),
        "near": pane(crew[0], 0, " near"),
    }.items():
        if f"<!--{mark}-->" not in home:
            raise SystemExit(f"index.html has no place for {mark}")
        home = home.replace(f"<!--{mark}-->", text)
    write("index.html", home)

    about = "The web client of RustyCrew with a made-up server inside. It runs in this tab and sends nothing anywhere."
    write("demo/index.html", page("../", "demo/", "RustyCrew demo", about, read("demo.html").replace("<!--size-->", size), ["demo"], ["demo"], here="demo/", classes="demo"))
    write("404.html", page("/rustycrew/", None, "Page not found: RustyCrew", "This address leads nowhere.", f"""{nav('/rustycrew/')}
<main class="lost"><h1>Nothing is mounted here.</h1><p>This address leads nowhere. The page may have moved.</p>
<p><a class="press" href="/rustycrew/">Go to the home page</a> <a href="/rustycrew/guide/">Search the guide</a></p></main>
{foot('/rustycrew/')}""", ["guide"]))
    licences()
    pages = guide()
    urls = ["", "demo/", "guide/", *(f"guide/{p['slug']}/" for p in pages)]
    write("sitemap.xml", '<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n' + "".join(f"<url><loc>{HOME}{u}</loc></url>\n" for u in urls) + "</urlset>\n")
    write(".nojekyll", "")
    check()
    if problems:
        sys.exit("\n".join(sorted(set(problems))))
    print(f"{len(pages)} pages of the guide, the client weighs {size}, all in {OUT}")


main()
