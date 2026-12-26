// Keeps every pane on the page in step with its thread, and the headline with all of them.
import { $, $$, root } from './tools.js';
import * as crew from './crew.js';
import { STATE, age, feed } from './pane.js';

const panes = {}, seen = new WeakMap(), dirty = new Set();
for (const p of $$('.pane')) (panes[p.dataset.id] ??= []).push(p);
let hold = () => false;
export const pane = (id) => panes[id][0];
/** While this says so, no pane is written: the page has other things to draw. */
export const pauseWhile = (busy) => { hold = busy; };

crew.listen(touch);
export function touch(id) { if (!dirty.size) requestAnimationFrame(paint); dirty.add(id); }

function paint() {
  tally();
  if (hold()) return setTimeout(paint, 120);
  for (const id of dirty) for (const p of panes[id] ?? []) {
    const v = crew.views[id]; if (!v) continue;
    const f = $('.feed', p), html = feed(v, p.classList.contains('near'));
    // Written only when it changed: a button must not vanish between press and release.
    if (seen.get(f) !== html) {
      const had = document.activeElement?.closest?.('.card') && p.contains(document.activeElement);
      f.innerHTML = html; seen.set(f, html);
      if (had) ($('.yes', f) || $('.pick', p))?.focus({ preventScroll: true });
    }
    if (p.dataset.state !== v.thread.status) { p.dataset.state = v.thread.status; $('.state', p).textContent = STATE[v.thread.status] ?? 'Working'; }
  }
  dirty.clear();
}
/** The buttons of an answered question, until the server says what came of it. */
export const spend = (id) => { for (const p of panes[id]) for (const b of $$('.card button', p)) b.disabled = true; };

const said = $$('[data-say]'), drums = $$('.drum'), words = { needs: $('.needs'), you: $('.you') };
const title = document.title;
let last = '';
function tally() {
  let n = 0, m = 0;
  for (const id of crew.ORDER) { const s = crew.views[id].thread.status; if (s.startsWith('needs')) m++; else if (s === 'running' || s === 'starting') n++; }
  if (last === `${n}/${m}`) return; last = `${n}/${m}`;
  [n, m || ''].forEach((x, i) => { said[i].textContent = x; });
  [n, m].forEach((x, i) => { drums[i].firstElementChild.style.transform = `translateY(${-x * 0.88}em)`; });
  words.needs.textContent = m === 0 ? 'You are' : m === 1 ? 'needs' : 'need'; words.you.textContent = m === 0 ? 'free.' : 'you.';
  root.classList.toggle('free', !m);
  document.title = m ? `(${m}) ${title}` : title;
}
setInterval(() => {
  if (document.hidden || hold()) return;
  for (const id of crew.ORDER) { const t = crew.views[id]?.thread; if (t) for (const p of panes[id]) { const text = t.status === 'idle' ? '' : age(Date.now() - t.turn_started_at), e = $('time', p); if (e.textContent !== text) e.textContent = text; } }
}, 1000);
