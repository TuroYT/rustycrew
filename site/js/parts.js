// Scene 4: the program taken apart. Six gears on one axis, one for each crate.
import { $, $$, clamp, mix, calm, small } from './tools.js';
import { tower } from './gear.js';
import { has, lend } from './metal.js';
import { metal } from './stage.js';

const parts = $('.parts'), stage = $('.parts .stage'), slot = $('.parts .slot'), items = $$('.list li'), leads = $('.leads');
let apart = -1;

/** Moves the labels apart until each has its own height, and keeps them inside the stage. */
function spread(at, high, top, bottom) {
  const y = [...at];
  for (let n = 0; n < 40; n++) for (let i = 0; i < y.length; i++) {
    y[i] = clamp(y[i], top + high[i] / 2, bottom - high[i] / 2);
    if (i) { const lack = (high[i] + high[i - 1]) / 2 - (y[i] - y[i - 1]); if (lack > 0) { y[i] += lack / 2; y[i - 1] -= lack / 2; } }
  }
  return y;
}
export function scrolled(force) {
  if (!metal || small.matches) return;
  const r = parts.getBoundingClientRect(), H = stage.clientHeight, W = stage.clientWidth;
  // From below, the canvas is made ready while only text is in view.
  if (r.top > H * 0.98 || r.bottom < -0.5 * H) return;
  if (lend(slot)) { metal.size(); force = true; }
  const q = calm.matches ? 1 : clamp(-r.top / (r.height - H) / 0.72 + 0.04); if (q === apart && !force) return; apart = q;
  const u = Math.min(W * 0.00118, H * 0.00178), x = W * 0.535, y = H * 0.54, at = [];
  metal.clear(); tower(metal, { x, y, u, q }, (i, cy) => { at[i] = cy; });
  const high = items.map((e) => Math.max(76, e.offsetHeight + 14)), to = spread(at, high, H * 0.03, H * 0.985), left = x + 114 * u;
  leads.innerHTML = items.map((e, i) => {
    const show = calm.matches ? 1 : clamp((q - 0.7) / 0.1 - (5 - i) * 0.36), far = e.offsetLeft - 18, end = mix(left, far, show), mid = mix(left, far, 0.45);
    e.style.top = `${to[i]}px`; e.style.opacity = show;
    return `<path d="M${left} ${at[i]}H${Math.min(end, mid)}${end > mid ? `L${end} ${mix(at[i], to[i], (end - mid) / (far - mid))}` : ''}"/><circle cx="${left}" cy="${at[i]}" r="${3 * show}"/>`;
  }).join('');
}
export const resized = () => { if (has(slot)) metal.size(); apart = -1; scrolled(true); };
