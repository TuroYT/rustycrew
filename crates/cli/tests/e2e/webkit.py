#!/usr/bin/env python3
"""The message field in WebKitGTK, typed in with real keys on a French keyboard.

Run by `field.rs` under Xvfb: `webkit.py <pairing link>`. Needs PyGObject, WebKit2 4.1,
xdotool and setxkbmap. Prints one line per case and fails when one of them fails.
"""

import json
import subprocess
import sys
import threading
import time

import gi

gi.require_version("Gtk", "3.0")
gi.require_version("WebKit2", "4.1")
from gi.repository import GLib, Gtk, WebKit2  # noqa: E402

FIELD = "document.querySelector('.composer [contenteditable]')"
# A browser leaves a `br` under the last line: only the lines of the field count.
TEXT = f"[...{FIELD}.children].map((line) => line.textContent).join('\\n')"

view = WebKit2.WebView()
window = Gtk.Window()
window.set_default_size(1100, 800)
window.add(view)
failed = []


def run(script):
    """The value of an expression in the page, asked from the thread of the keys."""
    done, out = threading.Event(), []

    def ask():
        def answered(source, result):
            try:
                value = source.evaluate_javascript_finish(result)
                out.append(json.loads(value.to_json(0) or "null"))
            except Exception as error:  # noqa: BLE001
                out.append(None)
                print("script:", error, file=sys.stderr)
            done.set()

        view.evaluate_javascript(script, -1, None, None, None, answered)
        return False

    GLib.idle_add(ask)
    done.wait(30)
    return out[0] if out else None


def until(script, what):
    for _ in range(600):
        if run(script):
            return
        time.sleep(0.05)
    raise RuntimeError(f"never came: {what}")


def xdo(*words):
    subprocess.run(["xdotool", *words], check=True)
    time.sleep(0.15)


def write(text):
    xdo("type", "--delay", "40", "--", text)


def press(*keys):
    for key in keys:
        xdo("key", key)


def click(x, y):
    xdo("mousemove", str(int(x)), str(int(y)), "click", "1")


def box():
    return run(f"(({FIELD}).getBoundingClientRect().toJSON())")


def click_in_field(right=False):
    place = box()
    x = place["right"] - 4 if right else place["left"] + 8
    click(x, place["top"] + 8)


def empty():
    click_in_field()
    press("ctrl+a", "Delete")
    until(f"{TEXT} === ''", "an empty field")


def check(name, expected):
    time.sleep(0.3)
    found = run(TEXT)
    ok = found == expected
    print(f"{'ok  ' if ok else 'FAIL'} {name}: {found!r}" + ("" if ok else f" not {expected!r}"))
    if not ok:
        failed.append(name)


def cases():
    until(f"!!{FIELD}", "the field")
    time.sleep(1)

    click_in_field()
    write("ffa")
    check("plain letters", "ffa")

    empty()
    write("été où ça ? 😀")
    check("accents and an emoji", "été où ça ? 😀")

    empty()
    press("dead_circumflex", "e", "dead_diaeresis", "i")
    write("x")
    check("dead keys", "êïx")

    empty()
    write("abc")
    press("ctrl+a")
    write("ffa")
    check("typing over everything", "ffa")

    # What a click between or under the lines gives: the caret in the field itself.
    empty()
    write("a")
    run(f"getSelection().collapse({FIELD}, {FIELD}.childNodes.length)")
    write("ffa")
    check("the caret between the lines, at the end", "affa")

    empty()
    write("a")
    run(f"getSelection().collapse({FIELD}, 0)")
    write("ff")
    check("the caret between the lines, at the start", "ffa")

    # A browser that writes next to the lines on its own makes no line of it.
    empty()
    write("ab")
    run(f"{FIELD}.append(document.createTextNode('c'))")
    time.sleep(0.3)
    write("d")
    # The caret stayed after the "b".
    check("a text left next to the lines", "abdc")

    empty()
    place = box()
    click(place["left"] + 100, place["bottom"] - 4)
    write("ffa")
    check("after a click under the text", "ffa")

    empty()
    write("1. un")
    press("shift+Return")
    write("deux")
    press("shift+Return", "shift+Return")
    write("fin")
    check("a numbered list", "1. un\n2. deux\nfin")

    empty()
    write("- a")
    press("shift+Return")
    write("b")
    press("Tab")
    write("c")
    check("a list in a list", "- a\n  - bc")
    press("ctrl+z")
    check("undo takes the last letters", "- a\n  - b")

    empty()
    write("**gras** et `code`")
    check("marks stay as typed", "**gras** et `code`")

    empty()
    write("mot " * 60)
    check("a text that wraps", "mot " * 60)
    press("Home")
    write("Le ")
    press("End")
    write("x")
    time.sleep(0.3)
    found = run(TEXT)
    ok = "\n" not in found and found.count("Le ") == 1 and found.count("x") == 1
    print(f"{'ok  ' if ok else 'FAIL'} typing in the middle of a wrapped text")
    if not ok:
        failed.append(f"wrapped: {found!r}")


def drive():
    try:
        cases()
    except Exception as error:  # noqa: BLE001
        failed.append(str(error))
        print("FAIL", error)
    finally:
        GLib.idle_add(Gtk.main_quit)


subprocess.run(["setxkbmap", "fr"], check=True)
view.load_uri(sys.argv[1])
window.show_all()
window.move(0, 0)
view.grab_focus()
threading.Thread(target=drive, daemon=True).start()
Gtk.main()
sys.exit(1 if failed else 0)
