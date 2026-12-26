// Scene 5: the name, only marked out on the plate until somebody approves.
import { $, calm, root } from './tools.js';
import { canvas, gl, has, lend } from './metal.js';
import { makePlate } from './plate.js';
import * as crew from './crew.js';

const section = $('.name'), slot = $('.name .slot'), place = $('.letters'), title = $('.letters h2'), verdict = $('.verdict'), again = $('.again');
const TEXT = {
  marked: 'The name is only marked out on the plate. The agent asks before it changes index.html.',
  cut: 'You approved, and one word changed in index.html. Four heads cut the nine letters and the star.',
  no: 'The name stays marked.',
};
let plate = null, item = null, wanted = 'marked', shown = false, near = false;

async function forge() {
  const [meta, picture] = await Promise.all([
    fetch(new URL('letters.json', import.meta.url)).then((r) => r.json()),
    fetch(new URL('../img/letters.webp', import.meta.url)).then((r) => r.blob()).then((b) => createImageBitmap(b, { colorSpaceConversion: 'none', premultiplyAlpha: 'none' })),
  ]);
  plate = makePlate(canvas, gl, $('.sparks'), place, meta, picture, () => has(slot));
  if (wanted === 'cut' && shown) plate.cut(true);
  scrolled();
}
export function scrolled() {
  const r = section.getBoundingClientRect(), H = innerHeight;
  if (!near && gl && r.top < H * 3) { near = true; forge().catch((e) => console.warn('The plate stays a drawing:', e.message)); }
  if (!plate || r.top > H || r.bottom < 0) return;
  if (lend(slot)) { plate.resize(); if (calm.matches) plate.calm(); root.classList.add('plated'); }
}
export const resized = () => { if (has(slot)) plate?.resize(); };

function write() {
  if (verdict.textContent !== TEXT[wanted]) verdict.textContent = TEXT[wanted];
  again.hidden = wanted !== 'no' || crew.waits('name'); title.className = wanted === 'cut' ? 'cut' : 'marked';
}
/** The cut is played when it can be seen. */
function show() {
  if (!shown) return;
  if (wanted === 'cut') plate?.cut(calm.matches); else plate?.mark();
  write();
}
crew.listen((id, what) => {
  if (id !== 'name') return;
  if (what === 'request') { item = crew.asked('name').item_id; if (shown) write(); return; }
  if (!item || what === 'append' || crew.waits('name') || crew.asked('name')) return;
  const s = crew.outcome('name', item); if (s !== 'completed' && s !== 'cancelled') return;
  item = null; wanted = s === 'completed' ? 'cut' : 'no'; show();
});
again.addEventListener('click', () => { again.hidden = true; crew.cue('name'); });
section.addEventListener('click', (e) => {
  const b = e.target.closest('.card button'); if (!b) return;
  for (const x of section.querySelectorAll('.card button')) x.disabled = true;
  crew.answer('name', b.classList.contains('yes'));
});
section.addEventListener('pointermove', (e) => {
  if (!plate || calm.matches || e.pointerType === 'touch') return;
  const r = section.getBoundingClientRect(); plate.light(e.clientX / r.width, (e.clientY - r.top) / r.height);
}, { passive: true });
new IntersectionObserver(([e], me) => {
  if (!e.isIntersecting) return; me.disconnect(); shown = true;
  if (wanted === 'marked') crew.cue('name');
  show();
}, { threshold: 0.4 }).observe(place);
write();
