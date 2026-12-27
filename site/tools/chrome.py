"""Drives a headless Chrome over its own protocol. Needs google-chrome or chromium, and `websockets`."""
import asyncio
import base64
import contextlib
import gzip
import http.server
import json
import pathlib
import shutil
import tempfile
import threading
import urllib.request

import websockets


class Pages(http.server.SimpleHTTPRequestHandler):
    """Serves a folder as GitHub Pages does: under a path, gzipped, with 404.html."""
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, ".js": "text/javascript", ".wasm": "application/wasm", ".woff2": "font/woff2", ".webp": "image/webp"}
    root, under, cache = None, "/rustycrew/", {}

    def do_GET(self):
        path = self.path.split("?")[0].split("#")[0]
        file = self.root / path[len(self.under):] if path.startswith(self.under) else None
        if file and file.is_dir():
            if not path.endswith("/"):
                self.send_response(301)
                self.send_header("Location", path + "/")
                self.end_headers()
                return
            file /= "index.html"
        found = bool(file and file.is_file())
        if not found:
            file = self.root / "404.html"
        if not file.is_file():
            return self.send_error(404)
        body, kind = file.read_bytes(), self.guess_type(str(file))
        packed = kind.split("/")[0] == "text" or file.suffix in (".wasm", ".js", ".json", ".svg", ".xml")
        if packed:
            key = (file, file.stat().st_mtime)
            body = self.cache.setdefault(key, gzip.compress(body, 6))
        self.send_response(200 if found else 404)
        self.send_header("Content-Type", kind + ("; charset=utf-8" if kind.startswith("text") else ""))
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "max-age=600")
        if packed:
            self.send_header("Content-Encoding", "gzip")
        self.end_headers()
        try:
            self.wfile.write(body)
        except BrokenPipeError:
            pass

    def log_message(self, *_):
        pass


def serve(folder, port=0, under="/rustycrew/"):
    kind = type("Site", (Pages,), {"root": pathlib.Path(folder), "under": under})
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), kind)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{server.server_port}{under}"


class Chrome:
    def __init__(self, size=(1440, 900), theme="light", mobile=False, calm=False, dpr=1, scripts=True, flags=()):
        self.size, self.theme, self.mobile, self.calm, self.dpr, self.scripts, self.flags = size, theme, mobile, calm, dpr, scripts, flags
        # What only a photographer hears.
        self.noise = ("software WebGL", "GPU stall due to ReadPixels", "favicon.ico")
        self.problems, self.asked, self.waiting, self.count, self.heard = [], [], {}, 0, []

    async def __aenter__(self):
        self.home = tempfile.mkdtemp(prefix="site-chrome-")
        program = next(filter(None, map(shutil.which, ("google-chrome-stable", "google-chrome", "chromium"))))
        self.process = await asyncio.create_subprocess_exec(program, "--headless=new", "--remote-debugging-port=0", "--no-first-run", "--disable-extensions", f"--user-data-dir={self.home}", *self.flags, "about:blank", stdout=asyncio.subprocess.DEVNULL, stderr=asyncio.subprocess.DEVNULL)
        mark = pathlib.Path(self.home) / "DevToolsActivePort"
        while not (mark.exists() and mark.read_text().strip()):
            await asyncio.sleep(0.1)
        port = mark.read_text().split()[0]
        tabs = json.load(urllib.request.urlopen(f"http://127.0.0.1:{port}/json"))
        page = next(t for t in tabs if t["type"] == "page")
        self.socket = await websockets.connect(page["webSocketDebuggerUrl"], max_size=None)
        self.pump = asyncio.create_task(self._listen())
        for name in ("Page", "Runtime", "Network", "Log"):
            await self.cdp(f"{name}.enable")
        await self.resize(*self.size)
        if self.mobile:
            await self.cdp("Emulation.setTouchEmulationEnabled", enabled=True)
        await self.media()
        if not self.scripts:
            await self.cdp("Emulation.setScriptExecutionDisabled", value=True)
        return self

    async def __aexit__(self, *_):
        self.pump.cancel()
        # A Chrome that already died must not hide why.
        with contextlib.suppress(ProcessLookupError):
            self.process.terminate()
        await self.process.wait()
        shutil.rmtree(self.home, ignore_errors=True)

    async def _listen(self):
        async for raw in self.socket:
            m = json.loads(raw)
            if "id" in m:
                self.waiting.pop(m["id"]).set_result(m)
                continue
            p, kind = m["params"], m["method"]
            if kind == "Runtime.exceptionThrown":
                d = p["exceptionDetails"]
                self.problems.append(d.get("exception", {}).get("description") or d["text"])
            elif kind == "Runtime.consoleAPICalled" and p["type"] in ("error", "warning"):
                self.problems.append(" ".join(str(x.get("value", x.get("description", ""))) for x in p["args"]))
            elif kind == "Log.entryAdded" and p["entry"]["level"] in ("error", "warning"):
                text = p["entry"]["text"] + " " + p["entry"].get("url", "")
                if not any(n in text for n in self.noise):
                    self.problems.append(text)
            elif kind == "Network.requestWillBeSent":
                self.asked.append(p["request"]["url"])
            elif kind.startswith("Tracing."):
                self.heard.append(m)

    async def cdp(self, method, **params):
        self.count += 1
        done = self.waiting[self.count] = asyncio.get_running_loop().create_future()
        await self.socket.send(json.dumps({"id": self.count, "method": method, "params": params}))
        m = await asyncio.wait_for(done, 120)
        if "error" in m:
            raise RuntimeError(f"{method}: {m['error']['message']}")
        return m["result"]

    async def resize(self, w, h):
        self.size = (w, h)
        await self.cdp("Emulation.setDeviceMetricsOverride", width=w, height=h, deviceScaleFactor=self.dpr, mobile=self.mobile)

    async def media(self):
        await self.cdp("Emulation.setEmulatedMedia", features=[{"name": "prefers-color-scheme", "value": self.theme}, {"name": "prefers-reduced-motion", "value": "reduce" if self.calm else "no-preference"}])

    async def open(self, url, wait=1.5):
        await self.cdp("Page.navigate", url=url)
        for _ in range(100):
            await asyncio.sleep(0.1)
            if not self.scripts or await self.js("document.readyState === 'complete'"):
                break
        await asyncio.sleep(wait)

    async def js(self, code):
        r = await self.cdp("Runtime.evaluate", expression=code, returnByValue=True, awaitPromise=True, userGesture=True)
        if "exceptionDetails" in r:
            raise RuntimeError(r["exceptionDetails"].get("exception", {}).get("description") or str(r))
        return r["result"].get("value")

    async def shot(self, path, clip=None, clear=False):
        if clear:
            await self.cdp("Emulation.setDefaultBackgroundColorOverride", color={"r": 0, "g": 0, "b": 0, "a": 0})
        more = {"clip": {"x": clip[0], "y": clip[1], "width": clip[2], "height": clip[3], "scale": 1}} if clip else {}
        r = await self.cdp("Page.captureScreenshot", format="png", **more)
        pathlib.Path(path).write_bytes(base64.b64decode(r["data"]))

    async def spot(self, selector, frame=None):
        """The middle of a thing on the screen, in the page or in one of its frames."""
        find = f"document.querySelector({json.dumps(selector)})"
        if frame:
            q = f"(()=>{{const f=document.querySelector({json.dumps(frame)}),R=f.getBoundingClientRect(),k=R.width/f.offsetWidth,e={find.replace('document', 'f.contentDocument')};if(!e)return null;const r=e.getBoundingClientRect();return[R.x+(r.x+r.width/2)*k,R.y+(r.y+r.height/2)*k]}})()"
        else:
            q = f"(()=>{{const e={find};if(!e)return null;const r=e.getBoundingClientRect();return[r.x+r.width/2,r.y+r.height/2]}})()"
        at = await self.js(q)
        if not at:
            raise RuntimeError(f"nothing matches {selector}")
        return at

    async def click(self, selector, frame=None):
        x, y = await self.spot(selector, frame)
        await self.cdp("Input.dispatchMouseEvent", type="mouseMoved", x=x, y=y)
        for kind in ("mousePressed", "mouseReleased"):
            await self.cdp("Input.dispatchMouseEvent", type=kind, x=x, y=y, button="left", clickCount=1)
        await asyncio.sleep(0.1)

    async def key(self, key, code=0, mods=0):
        text = {"text": "\r"} if key == "Enter" else {"text": key} if len(key) == 1 else {}
        for kind in ("keyDown", "keyUp"):
            await self.cdp("Input.dispatchKeyEvent", type=kind, key=key, code=key, windowsVirtualKeyCode=code or {"Escape": 27, "Tab": 9, "Enter": 13, "ArrowRight": 39, "ArrowDown": 40, "ArrowLeft": 37}.get(key, 0), modifiers=mods, **(text if kind == "keyDown" else {}))
        await asyncio.sleep(0.1)

    async def wheel(self, by, times=1, pause=0.016, at=None):
        x, y = at or (self.size[0] / 2, self.size[1] / 2)
        for _ in range(times):
            await self.cdp("Input.dispatchMouseEvent", type="mouseWheel", x=x, y=y, deltaX=0, deltaY=by)
            await asyncio.sleep(pause)
