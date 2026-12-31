// Runs before the page's own scripts. Sends the messages of `message.rs`.
(() => {
  const mac = navigator.platform.startsWith("Mac");
  const send = (message) => window.ipc.postMessage(JSON.stringify(message));

  // Shortcuts of the window, for the keys that the page left alone. Asked once everybody has
  // seen the event, whatever they did with it, so the page's own shortcuts always win.
  const shortcut = (event) => {
    if (event.key === "F11") return { type: "fullscreen" };
    const main = mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
    if (!main || event.altKey) return null;
    switch (event.code) {
      case "NumpadAdd":
        return { type: "zoom", to: "in" };
      case "NumpadSubtract":
        return { type: "zoom", to: "out" };
      case "Numpad0":
        return { type: "zoom", to: "reset" };
    }
    switch (event.key) {
      case "=":
      case "+":
        return { type: "zoom", to: "in" };
      case "-":
        return { type: "zoom", to: "out" };
      case "0":
        return { type: "zoom", to: "reset" };
      case "r":
      case "R":
        return { type: "reload" };
      case "q":
        return mac ? null : { type: "close" };
    }
    return null;
  };
  let altAlone = false;
  addEventListener(
    "keydown",
    (event) => {
      altAlone = event.key === "Alt" && !event.repeat && !event.ctrlKey && !event.shiftKey;
      if (event.repeat || event.isComposing) return;
      const message = shortcut(event);
      if (message) setTimeout(() => event.defaultPrevented || send(message));
    },
    true,
  );
  addEventListener("pointerdown", () => (altAlone = false), true);
  addEventListener("blur", () => (altAlone = false));
  addEventListener(
    "keyup",
    (event) => {
      if (event.key === "Alt" && altAlone && !mac) send({ type: "menu" });
      altAlone = false;
    },
    true,
  );

  // Last to hear the wheel, so the page can keep it. Not passive: a zoom must not also scroll.
  let turned = 0;
  addEventListener(
    "wheel",
    (event) => {
      if (!event.ctrlKey || event.defaultPrevented) return;
      event.preventDefault();
      turned += event.deltaMode === 0 ? event.deltaY : event.deltaY * 40;
      if (Math.abs(turned) < 40) return;
      send({ type: "zoom", to: turned < 0 ? "in" : "out" });
      turned = 0;
    },
    { passive: false },
  );

  // `drop.rs` repeats what is dragged over the window, for a web view that hides the files.
  Object.defineProperty(window, "rustycrewDrag", {
    value: (type, dropped) => {
      const dataTransfer = new DataTransfer();
      if (type !== "dragleave") {
        const bytes = Uint8Array.from(atob(dropped?.data ?? ""), (c) => c.charCodeAt(0));
        const file = new File([bytes], dropped?.name ?? "file", { type: dropped?.kind });
        // One too large to be read here keeps its size, which the page checks.
        if (dropped?.data === null) Object.defineProperty(file, "size", { value: dropped.size });
        dataTransfer.items.add(file);
      }
      const event = new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer });
      document.body.dispatchEvent(event);
    },
  });

  // The page asks for the focus when a notification is clicked.
  const focus = window.focus.bind(window);
  window.focus = () => {
    focus();
    send({ type: "raise" });
  };

  // The title bar follows the page.
  let last = "";
  const look = () => {
    let prefs = null;
    try {
      prefs = JSON.parse(localStorage.getItem("rustycrew.prefs"));
    } catch {}
    let choice = prefs?.theme;
    if (choice !== "light" && choice !== "dark") choice = "system";
    let language = prefs?.language;
    if (language !== "english" && language !== "french") language = "system";
    const message = {
      type: "look",
      choice,
      language,
      background: getComputedStyle(document.documentElement).backgroundColor,
    };
    const text = JSON.stringify(message);
    if (text !== last) window.ipc.postMessage((last = text));
  };
  addEventListener("DOMContentLoaded", () => {
    if (location.protocol !== "http:" || !document.querySelector("meta[name=theme-color]")) return;
    look();
    new MutationObserver(() => requestAnimationFrame(look)).observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme", "data-palette", "data-switching"],
    });
  });
})();
