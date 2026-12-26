// The two real clients of the made-up server, in frames of their own.
import { $, small } from './tools.js';
import * as crew from './crew.js';
import { busy, chosenId } from './stage.js';

const room = Math.random().toString(36).slice(2), win = $('.window'), tel = $('.phone'), frames = {}, warmers = [], escapes = [];
let booted = false, ready = 0, isWarm = false, free_ = false;
export const onWarm = (f) => warmers.push(f);
export const onEscape = (f) => escapes.push(f);
export const warm = () => isWarm;
export const fit = (host, b) => { const f = $('iframe', host); if (f && b.iw) { const s = b.w / b.iw; Object.assign(f.style, { width: `${b.iw}px`, height: `${b.h / s}px`, transform: s === 1 ? '' : `scale(${s})` }); host.box = b; } else host.box = b; };
/** Whether the wheel and the keys belong to the clients. */
export const free = (on) => { free_ = on; };
export const focus = () => frames.desk?.contentWindow.focus();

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
  const w = f.contentWindow; let inside = false, open = false;
  // A client scrolls its own conversation, never the page around it.
  const grab = w.HTMLElement.prototype.focus;
  w.Element.prototype.scrollIntoView = function (o) {
    let box = this.parentElement;
    while (box && !(box.scrollHeight > box.clientHeight && /auto|scroll/.test(w.getComputedStyle(box).overflowY))) box = box.parentElement;
    if (!box) return;
    const r = this.getBoundingClientRect(), R = box.getBoundingClientRect(), up = r.top - R.top, down = r.bottom - R.bottom, where = o === false ? 'end' : o?.block ?? 'start';
    const top = where === 'start' ? up : where === 'end' ? down : where === 'center' ? (up + down) / 2 : up < 0 ? up : down > 0 ? down : 0;
    box.scrollBy({ top, behavior: o?.behavior ?? 'auto' });
  };
  w.HTMLElement.prototype.focus = function (o) { grab.call(this, { ...o, preventScroll: true }); };
  // Until you press something in it, the wheel moves the page and not the client.
  w.addEventListener('wheel', (e) => { if (inside || free_) return; e.preventDefault(); e.stopImmediatePropagation(); scrollBy({ top: e.deltaY * (e.deltaMode ? 30 : 1), behavior: 'instant' }); }, { passive: false, capture: true });
  w.addEventListener('pointerdown', () => { inside = true; f.tabIndex = 0; }, true);
  host.addEventListener('pointerleave', () => { inside = false; });
  w.addEventListener('keydown', (e) => { if (e.key === 'Escape') open = !!w.document.querySelector('[role=dialog],[role=menu],[role=listbox],[popover]:popover-open'); }, true);
  w.addEventListener('keydown', (e) => { if (e.key === 'Escape' && !open && !e.defaultPrevented) for (const x of escapes) x(); });
  const t = setInterval(() => {
    if (!w.document.querySelector('main')) return; clearInterval(t);
    setTimeout(() => host.classList.add('live'), 250);
    // Both are there: have them drawn once, unseen, so that the first fall has nothing left to draw.
    if (++ready === 2) setTimeout(() => whenCalm(() => { isWarm = true; $('.both').classList.add('warm'); for (const x of warmers) x(); }), 900);
  }, 120);
}
export function visit(id) { if (crew.isLive()) crew.go(id); else setTimeout(visit, 300, id); }

/* On a phone: one client, in a drawer, loaded when it is asked for. */
const box = $('.drawer');
export function drawer(id) {
  if (!frames.one) { crew.connect(room); frames.one = add($('.full', box), 'The app, with a made-up server', address(id, '&lead=1')); }
  else visit(id);
  box.showModal();
}
$('.shut', box).addEventListener('click', () => box.close());
