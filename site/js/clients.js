// The two real clients of the made-up server, in frames of their own.
import { $, small } from './tools.js';
import * as crew from './crew.js';
import { busy, chosenId } from './stage.js';

const room = Math.random().toString(36).slice(2), win = $('.window'), tel = $('.phone'), frames = {}, warmers = [], escapes = [], touchers = [];
let booted = false, ready = 0, isWarm = false, free_ = false;
export const onWarm = (f) => warmers.push(f);
export const onEscape = (f) => escapes.push(f);
/** The visitor did something in one of the clients. */
export const onTouch = (f) => touchers.push(f);
export const warm = () => isWarm;
export const fit = (host, b) => { const f = $('iframe', host); if (f && b.iw) { const s = b.w / b.iw; Object.assign(f.style, { width: `${b.iw}px`, height: `${b.h / s}px`, transform: s === 1 ? '' : `scale(${s})` }); host.box = b; } else host.box = b; };
/** Whether the wheel and the keys belong to the clients. */
export const free = (on) => { free_ = on; };
/** Gives the keyboard to the desktop client, in the field for messages. */
export function focus() { const w = frames.desk?.contentWindow; if (w) { w.focus(); w.document.querySelector('.conversation [contenteditable=true]')?.focus(); } }
/** Lets the Tab key into the two clients, or keeps it out. */
export const reach = (on) => { for (const f of [frames.desk, frames.phone]) if (f) f.tabIndex = on ? 0 : -1; };
/** Whether the desktop shows the conversation of this thread. Its picture shows the first one. */
export function shows(id) {
  if (!win.classList.contains('live')) return id === crew.ORDER[0];
  const w = frames.desk.contentWindow;
  return new URLSearchParams(w.location.search).get('at') === `/t/${id}` && !w.document.querySelector('.timeline-loading') && w.document.querySelector('.timeline-column')?.childElementCount > 1;
}
/** Where the phone has its button to approve, in the window. On its picture: where it was photographed. */
export function approveOnPhone() {
  const R = tel.getBoundingClientRect(), f = tel.classList.contains('live') && frames.phone;
  const b = f && [...f.contentDocument.querySelectorAll('button')].find((e) => e.textContent.trim() === 'Approve');
  if (!b) return [R.x + R.width * 0.8, R.y + R.height * 0.66];
  const r = b.getBoundingClientRect(), F = f.getBoundingClientRect(), k = F.width / f.offsetWidth;
  return [F.x + (r.x + r.width / 2) * k, F.y + (r.y + r.height / 2) * k];
}

const address = (id, more = '') => `app/?crew=1&theme=dark&room=${room}${more}&at=${encodeURIComponent(`/t/${id}`)}`;
function add(host, title, src) {
  const f = document.createElement('iframe'); f.title = title; f.src = src; f.tabIndex = -1;
  f.addEventListener('load', () => guest(f, host)); host.append(f); if (host.box) fit(host, host.box);
  return f;
}
/** Loads the desktop, then the phone, each at a moment when nothing moves. */
export function boot() {
  if (booted || small.matches) return; booted = true;
  crew.connect(room);
  whenCalm(() => { frames.desk = add(win, 'The desktop client of the demo', address(chosenId(), '&lead=1')); });
  setTimeout(() => whenCalm(() => { frames.phone = add(tel, 'The client of the demo on a phone', address(chosenId())); }), 1100);
}
const whenCalm = (then) => (busy() ? setTimeout(whenCalm, 150, then) : then());

function guest(f, host) {
  const w = f.contentWindow, own = f === frames.one; let inside = false, open = false;
  // A client scrolls its own conversation, never the page around it.
  w.Element.prototype.scrollIntoView = function (o) {
    let box = this.parentElement;
    while (box && !(box.scrollHeight > box.clientHeight && /auto|scroll/.test(w.getComputedStyle(box).overflowY))) box = box.parentElement;
    if (!box) return;
    const r = this.getBoundingClientRect(), R = box.getBoundingClientRect(), up = r.top - R.top, down = r.bottom - R.bottom, where = o === false ? 'end' : o?.block ?? 'start';
    const top = where === 'start' ? up : where === 'end' ? down : where === 'center' ? (up + down) / 2 : up < 0 ? up : down > 0 ? down : 0;
    box.scrollBy({ top, behavior: o?.behavior ?? 'auto' });
  };
  // It may take the keyboard only once you gave it: build.py writes the other half into the client.
  w.mayFocus = () => own || free_ || w.document.hasFocus();
  // Until you press something in it, the wheel moves the page and not the client.
  w.addEventListener('wheel', (e) => { if (inside || free_) return; e.preventDefault(); e.stopImmediatePropagation(); scrollBy({ top: e.deltaY * (e.deltaMode ? 30 : 1), behavior: 'instant' }); }, { passive: false, capture: true });
  w.addEventListener('pointerdown', () => { inside = true; for (const x of touchers) x(); }, true);
  w.addEventListener('keydown', () => { for (const x of touchers) x(); }, true);
  host.addEventListener('pointerleave', () => { inside = false; });
  w.addEventListener('keydown', (e) => { if (e.key === 'Escape') open = !!w.document.querySelector('[role=dialog],[role=menu],[role=listbox],[popover]:popover-open:not(.toasts,[role=tooltip],[role=status])'); }, true);
  w.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !open && !e.defaultPrevented) for (const x of escapes) x(); });
  const t = setInterval(() => {
    if (!w.document.querySelector('main')) return; clearInterval(t);
    setTimeout(() => host.classList.add('live'), 250);
    // Both are there: have them drawn once, unseen, so that the first fall has nothing left to draw.
    if (++ready === 2) setTimeout(() => whenCalm(() => { isWarm = true; $('.both').classList.add('warm'); for (const x of warmers) x(); }), 900);
  }, 120);
}
let wish = null;
/** Opens a thread in both clients, once they are there. The last wish counts. */
export function visit(id) { if (!booted) return; if (crew.isLive()) { wish = null; crew.go(id); } else { if (!wish) setTimeout(function again() { if (wish) crew.isLive() ? visit(wish) : setTimeout(again, 200); }, 200); wish = id; } }

/* On a phone: one client, in a drawer, loaded when it is asked for. */
const box = $('.drawer');
export function drawer(id) {
  if (!frames.one) { crew.connect(room); frames.one = add($('.full', box), 'The app, with a made-up server', address(id, '&lead=1')); }
  else crew.go(id);
  box.showModal();
}
$('.shut', box).addEventListener('click', () => box.close());
