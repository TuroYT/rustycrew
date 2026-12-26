// The hand of the page: a drawn pointer that presses one button when the visitor lets it wait.
const SHAPE = '<svg viewBox="0 0 24 24" width="38" height="38"><path d="M5 2.5v16.6l4.3-3.9 2.9 6.3 3.1-1.4-2.9-6.2 5.9-.5z" fill="#fff" stroke="#111" stroke-width="1.5" stroke-linejoin="round"/></svg>';

/** Moves the hand inside `host` to where `spot` points in the window, then calls `then`. Returns how to call it off. */
export function press(host, spot, then) {
  const at = spot(); if (!at) { then(); return () => {}; }
  const box = host.getBoundingClientRect(), x = at[0] - box.x - 8, y = at[1] - box.y - 4, to = `translate(${x}px,${y}px)`;
  const hand = Object.assign(document.createElement('i'), { className: 'hand', innerHTML: SHAPE }); hand.setAttribute('aria-hidden', 'true');
  host.append(hand);
  let on = true; const off = () => { on = false; hand.remove(); };
  (async () => {
    await hand.animate([{ transform: `translate(${x + 130}px,${y + 150}px)`, opacity: 0 }, { opacity: 1, offset: 0.25 }, { transform: to, opacity: 1 }], { duration: 1200, easing: 'cubic-bezier(.3,0,.1,1)', fill: 'forwards' }).finished;
    await hand.animate([{ transform: to }, { transform: `${to} scale(.82)` }, { transform: to }], { duration: 260, delay: 160, fill: 'forwards' }).finished;
    if (!on) return; then();
    await hand.animate([{ opacity: 1 }, { opacity: 0 }], { duration: 400, delay: 500, fill: 'forwards' }).finished; off();
  })().catch(off);
  return off;
}
/** Calls `then` once, `ms` after `start`, unless `stop` came first. */
export function patience(ms, then) {
  let t = 0; return { start() { if (!t) t = setTimeout(() => { t = 0; if (document.hidden) this.start(); else then(); }, ms); }, stop() { clearTimeout(t); t = 0; } };
}
