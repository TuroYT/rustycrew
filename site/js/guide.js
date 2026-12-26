// The guide: the menu of pages, the part that is being read, and the search.
const $ = (s) => document.querySelector(s), pages = $('.pages'), wide = matchMedia('(min-width: 901px)');
if (pages) { const set = () => { pages.open = wide.matches; }; set(); wide.addEventListener('change', set); }
const side = $('.side'), current = $('.menu [aria-current]');
if (side && current && wide.matches) side.scrollTop = Math.max(0, current.offsetTop - side.clientHeight * 0.6);

const links = [...document.querySelectorAll('.toc a')];
if (links.length) {
  const parts = links.map((a) => document.getElementById(decodeURIComponent(a.hash.slice(1))));
  const mark = () => {
    let at = -1; parts.forEach((p, i) => { if (p.getBoundingClientRect().top < innerHeight * 0.3) at = i; });
    if (scrollY + innerHeight > document.documentElement.scrollHeight - 4 && scrollY > 0) at = parts.length - 1;
    links.forEach((a, i) => a.classList.toggle('at', i === at));
  };
  addEventListener('scroll', mark, { passive: true }); mark();
}

const q = $('#q'), found = $('#found'), here = new URL('../guide/', import.meta.url);
let index = null, on = -1;
const load = () => (index ??= fetch(new URL('search.json', here)).then((r) => r.json()).then((all) => all.map((s) => ({ ...s, low: [s.t, s.h, s.x].map((x) => x.toLowerCase()) }))));
q.addEventListener('focus', () => load().catch(() => {}), { once: true });
q.addEventListener('input', search);
q.addEventListener('keydown', (e) => {
  const all = [...found.querySelectorAll('a')];
  if (e.key === 'Escape') { q.value = ''; found.replaceChildren(); return; }
  if (e.key === 'Enter' && all.length) { e.preventDefault(); all[Math.max(on, 0)].click(); return; }
  const d = { ArrowDown: 1, ArrowUp: -1 }[e.key]; if (!d || !all.length) return;
  e.preventDefault(); on = (on + d + all.length) % all.length; all.forEach((a, i) => a.classList.toggle('on', i === on)); all[on].scrollIntoView({ block: 'nearest' });
});
addEventListener('keydown', (e) => { if (e.key === '/' && !/INPUT|TEXTAREA/.test(document.activeElement?.tagName)) { e.preventDefault(); if (pages) pages.open = true; q.focus(); } });

/** Every word must be there. The title counts most, then the heading, then where the text has it. */
function score(s, words) {
  let sum = 0;
  for (const w of words) {
    const [t, h, x] = s.low.map((text) => text.indexOf(w)); if (t < 0 && h < 0 && x < 0) return 0;
    sum += (h >= 0 ? 12 : 0) + (t >= 0 ? (s.h ? 3 : 14) : 0) + (x >= 0 ? 4 : 0);
  }
  return sum;
}
async function search() {
  const text = q.value.trim().toLowerCase(), words = text.split(/\s+/).filter(Boolean); on = -1;
  if (text.length < 2) return found.replaceChildren();
  let all; try { all = await load(); } catch { index = null; return say('The index of the search could not be loaded.'); }
  if (q.value.trim().toLowerCase() !== text) return;
  const hits = all.map((s) => [score(s, words), s]).filter(([n]) => n).sort((a, b) => b[0] - a[0]).slice(0, 8);
  if (!hits.length) return say(`Nothing in the guide has all of “${text}”.`);
  found.replaceChildren(...hits.map(([, s]) => {
    const a = document.createElement('a'), b = document.createElement('b'), span = document.createElement('span');
    a.href = new URL(`${s.p}/${s.a ? `#${s.a}` : ''}`, here); b.textContent = s.h ? `${s.t}: ${s.h}` : s.t; span.append(...excerpt(s.x, s.low[2], words)); a.append(b, span); return a;
  }));
}
const say = (text) => { const p = document.createElement('p'); p.textContent = text; found.replaceChildren(p); };
/** The place where the first word is, with every word marked. */
function excerpt(text, low, words) {
  const at = Math.max(0, Math.min(...words.map((w) => low.indexOf(w)).filter((i) => i >= 0), text.length)), from = at === text.length ? 0 : Math.max(0, text.lastIndexOf(' ', Math.max(0, at - 40)));
  const to = from + 130 < text.length ? text.lastIndexOf(' ', from + 130) : text.length, piece = text.slice(from, to > from ? to : from + 130), out = []; let i = 0;
  const small = piece.toLowerCase();
  while (i < piece.length) {
    const next = words.map((w) => [small.indexOf(w, i), w.length]).filter(([n]) => n >= 0).sort((a, b) => a[0] - b[0])[0];
    if (!next) break; out.push(piece.slice(i, next[0])); const m = document.createElement('mark'); m.textContent = piece.slice(next[0], next[0] + next[1]); out.push(m); i = next[0] + next[1];
  }
  out.push(piece.slice(i)); if (from) out.unshift('… '); if (to < text.length) out.push(' …'); return out;
}
