// Scenes 1 to 3: the crew around the gear, the fall into one thread, the two clients.
import { $, clamp, mix, ease, calm, small, root } from './tools.js';
import { canvas, gl, has, lend } from './metal.js';
import { forge, mount } from './gear.js';
import * as crew from './crew.js';
import { pane, pauseWhile, spend, touch } from './panes.js';
import * as clients from './clients.js';
import { patience, press } from './hand.js';

const { ORDER } = crew, TOOTH = Math.PI / 4, TAU = Math.PI * 2;
const scene1 = $('.crew'), stage = $('.crew .stage'), world = $('.world'), say = $('.say'), slot = $('.crew .slot');
const both = $('.both'), lens = $('.lens'), told = $('.told', both), win = $('.window'), tel = $('.phone'), one = $('.told .one'), two = $('.told .two');
const story = $('.story'), use = $('.use'), again = $('.both .again');

/* ---- The wheel ---- */
let chosen = 0, turn = 0, spin = calm.matches ? 0 : 1.1, aim = 0, touched = 0, pulse = 0, starTurn = 0, starAim = 0, grip = null;
let lean = [0, 0], tilt = [0, 0];
const G = { x: 0, y: 0, u: 1 };
const nearest = (a) => { const d = ((a - aim) % TAU + TAU * 1.5) % TAU - Math.PI; return aim + d; };
export const chosenId = () => ORDER[chosen];

export function choose(i, byHand) {
  if (byHand) touched = performance.now();
  if (i === chosen) return;
  const old = pane(ORDER[chosen]); old.classList.remove('chosen'); old.style.opacity = '';
  chosen = i; pane(ORDER[i]).classList.add('chosen');
  aim = nearest(i * TOOTH); touch(ORDER[i]); wake();
  clearTimeout(opening); opening = setTimeout(() => clients.visit(chosenId()), 120);
}
let opening = 0;
// The gear turns to a thread that needs you, unless you just turned it yourself.
setInterval(() => {
  if (p > 0.05 || document.hidden || performance.now() - touched < 6000 || crew.waits(ORDER[chosen])) return;
  const order = ORDER.filter((id) => id !== 'name' && crew.waits(id)).sort((a, b) => crew.asked(a).created_at - crew.asked(b).created_at);
  if (order.length) choose(ORDER.indexOf(order[0]));
}, 700);
crew.listen((id, what) => {
  if (what === 'request_closed') { touched = performance.now() - 4200; pulse = 1; starAim += Math.PI / 2; wake(); }
  if (id === gate?.id) tellStory();
});

world.addEventListener('click', (e) => {
  const el = e.target.closest('.pane'); if (!el) return;
  const id = el.dataset.id, i = ORDER.indexOf(id), yes = e.target.closest('.yes');
  if (yes || e.target.closest('.no')) { spend(id); crew.answer(id, !!yes); }
  else if (i !== chosen) choose(i, true);
  else if (e.target.closest('.go')) { if (small.matches) clients.drawer(id); else goIn(e); }
});
/** Down to the two clients. Who came by the keyboard finds it there. */
function goIn(e) { byKey = !e.detail; glide(scene1.offsetTop + run() * 1.04); }
let byKey = false;
// The page itself is the demo where both clients fit in it; elsewhere the link leads to the page of the demo.
$('.try').addEventListener('click', (e) => { if (small.matches || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return; e.preventDefault(); goIn(e); });
world.addEventListener('keydown', (e) => {
  const d = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key]; if (!d) return;
  e.preventDefault(); choose((chosen + d + 8) % 8, true); $('.pick', pane(ORDER[chosen])).focus({ preventScroll: true });
});
// The metal itself can be turned by hand.
const angle = (e) => Math.atan2(e.clientY - stage.getBoundingClientRect().top - G.y, e.clientX - G.x);
const onMetal = (e) => { const r = Math.hypot(e.clientX - G.x, e.clientY - stage.getBoundingClientRect().top - G.y) / G.u; return r < 128 && r > (e.pointerType === 'touch' ? 59 : 40); };
stage.addEventListener('pointerdown', (e) => {
  if (e.button || p > 0.02 || e.target.closest('.pane,a,button') || !onMetal(e)) return;
  grip = { last: angle(e) }; stage.setPointerCapture(e.pointerId); stage.style.cursor = 'grabbing'; e.preventDefault();
});
stage.addEventListener('pointermove', (e) => {
  if (e.pointerType === 'mouse' && !calm.matches && p < 0.8) { lean = [(e.clientY / innerHeight - 0.5) * 0.16, (e.clientX / innerWidth - 0.5) * -0.2]; wake(); }
  if (!grip) { if (p < 0.02 && e.pointerType === 'mouse') stage.style.cursor = !e.target.closest('.pane,a,button') && onMetal(e) ? 'grab' : ''; return; }
  const a = angle(e); aim += ((a - grip.last) % TAU + TAU * 1.5) % TAU - Math.PI; grip.last = a; wake();
});
// A finger that turns the gear does not scroll the page.
stage.addEventListener('touchmove', (e) => { if (grip) e.preventDefault(); }, { passive: false });
const drop = () => {
  if (!grip) return; grip = null; stage.style.cursor = '';
  const k = Math.round(aim / TOOTH); choose(((k % 8) + 8) % 8, true); aim = k * TOOTH; wake();
};
stage.addEventListener('pointerup', drop); stage.addEventListener('pointercancel', drop);

/* ---- Where everything stands ---- */
// p: the fall, 0 to 1. push: the camera going in on the clients, 0 to 1.
let p = 0, push = 0, side = 1, box = null, moved = -1e4, rest = 0, held = false, arrived = false;
export const fallen = () => p;
export const busy = () => performance.now() - moved < 250;
const run = () => stage.clientHeight * (small.matches ? 1.1 : 1.35);
pauseWhile(() => p > 0 && p < 1 && busy());

function measure() {
  const W = stage.clientWidth, H = stage.clientHeight, tiny = small.matches, edge = clamp(W * 0.034, 20, 64);
  const u = tiny ? Math.min(W * 0.0045, H * 0.0021) : Math.min(W * 0.0025, H * 0.004);
  Object.assign(G, tiny ? (W < 640 ? { cx: W * 0.36, cy: H * (H <= 700 ? 0.84 : 0.77) } : { cx: W * 0.5, cy: H * 0.68 }) : { cx: W * 0.674, cy: H * 0.526 }, { u0: u, W, H, edge });
  let w, t, top;
  if (tiny) { top = told.offsetHeight + 14; const ww = Math.min(W - 2 * edge, 620); w = { x: (W - ww) / 2, y: top, w: ww, h: Math.min(H - top - 20, ww * 1.24) }; t = null; }
  else if (held) {
    const y = 64, h = H - y - 16, tw = Math.min(390, W * 0.32);
    t = { x: W - tw - 28, y: y + 10, w: tw, h: h - 20, iw: Math.max(tw, 375) }; const ww = t.x - 28 - 16; w = { x: 16, y, w: ww, h, iw: Math.max(ww, 1000) };
  } else {
    const y = Math.max(W < 1240 ? 196 : 168, H * 0.215), h = H - y - Math.max(30, H * 0.045), tw = clamp(h * 0.47, 250, 350), gap = 34;
    const ww = Math.min(W - 2 * edge - 10 - tw - gap, h * 1.6), left = (W - ww - gap - tw - 10) / 2;
    w = { x: left, y, w: ww, h, iw: clamp(ww * 1.3, 1240, 1300) }; t = { x: left + ww + gap, y: y + 10, w: tw, h: h - 10, iw: 390 };
  }
  box = { w, t, pane: tiny ? [Math.min(W * 0.66, 280) / u, 70] : [Math.max(96, 296 / u), 75] }; // as in home.css
  told.style.height = tiny ? '' : `${w.y - 8}px`;
  for (const [e, b] of [[win, w], [tel, t]]) if (b) { Object.assign(e.style, { width: `${b.w}px`, height: `${b.h}px` }); clients.fit(e, b); }
}

function scene() {
  const { w, t, pane: [pw, far] } = box, a = chosen * TOOTH, tiny = small.matches;
  const q = calm.matches ? (p < 0.5 ? 0 : 1) : p;
  const e = clamp(q / 0.8), Z = w.w / (pw * G.u0), s = Z ** ease(e), k = Math.abs(Z - 1) < 0.01 ? e : (s - 1) / (Z - 1);
  let fx = G.cx + Math.cos(a) * far * G.u0, fy = G.cy + Math.sin(a) * far * G.u0;
  if (tiny) { const half = Math.min(G.W * 0.33, 140); fx = clamp(fx, 20 + half, G.W - 12 - half); fy = Math.min(fy, G.H - 96); }
  const c = [mix(fx, w.x + w.w / 2, k), mix(fy, w.y + w.h / 2, k)];
  world.style.transform = q ? `translate(${c[0] - fx * s}px,${c[1] - fy * s}px) scale(${s})` : '';
  G.x = c[0] + (G.cx - fx) * s; G.y = c[1] + (G.cy - fy) * s; G.u = G.u0 * s;
  say.style.transform = q ? `translate(${-e * e * G.W * 0.5}px,0)` : ''; say.style.opacity = 1 - clamp(e * 3); say.style.visibility = e > 0.4 ? 'hidden' : '';
  if (q >= 0.5 && !gate_) { gate_ = true; prepare(); } else if (q < 0.5) gate_ = false;
  // The client takes the place of the pane, but not before it shows the same thread.
  const there = q < 0.004 || rightThread();
  world.style.opacity = e >= 0.75 && there ? 0 : '';
  pane(ORDER[chosen]).style.opacity = there && e > 0.4 ? 1 - clamp((e - 0.4) / 0.08) : '';

  const gone = away();
  const on = !gone && (q > 0.004 || clients.warm()); both.classList.toggle('on', on);
  if (on) {
    const g = s / Z, v = clamp((q - 0.78) / 0.16);
    win.style.transform = `translate(${c[0] - (w.w * g) / 2}px,${c[1] - (w.h * g) / 2}px) scale(${g})`; win.style.opacity = there ? Math.max(0.004, clamp((e - 0.22) / 0.2)) : 0.004;
    if (t) tel.style.transform = `translate(${t.x}px,${mix(G.H + 40, t.y, ease(clamp((q - 0.72) / 0.28)))}px)`;
    told.style.opacity = v; told.style.transform = v < 1 ? `translateY(${(1 - ease(v)) * -26}px)` : '';
    both.inert = q < 0.95;
    look(t && !held ? ease(push) : 0);
  }
  settleLayers(q);
  if (q < 0.5 && arrived) { arrived = false; both.classList.remove('asks'); clients.reach(false); callOff(); }
}
let gate_ = false, late = 0, waited = null;
/** Whether the desktop shows the chosen thread. After a while it is shown as it is. */
function rightThread() {
  const id = small.matches ? ORDER[0] : chosenId();
  if (small.matches || clients.shows(id)) { late = 0; waited = null; return true; }
  if (waited !== id) { waited = id; late = performance.now() + 2500; clients.boot(); clients.visit(id); }
  if (performance.now() > late) return true;
  clearTimeout(looking); looking = setTimeout(scene, 60); return false;
}
let looking = 0;
/** The camera on the two clients: to the diff once answered, to the question while it is open. */
function look(k) {
  const { w, t } = box, s = 1 + 0.35 * k * side; // an open question is looked at from where both can be seen
  if (!k) lens.style.transform = '';
  else {
    const right = G.W - G.edge, diff = [right - s * (w.x + w.w), w.y - s * w.y];
    if (k > 0.3) hurry();
    lens.style.transform = `translate(${diff[0] * k * side}px,${diff[1] * k * side}px) scale(${s})`;
  }
  const a = 1 - clamp(k / 0.35), b = clamp((k - 0.5) / 0.35);
  one.style.opacity = a; two.style.opacity = b; one.style.visibility = a ? '' : 'hidden'; two.style.visibility = b ? 'visible' : 'hidden';
}
/** What makes the browser draw again waits until nothing moves. */
function settleLayers(q) {
  clearTimeout(rest);
  const between = (q > 0 && q < 1) || (push > 0 && push < 1);
  if (between) { stage.classList.add('moving'); both.classList.remove('there'); if (q < 1) world.style.visibility = ''; }
  rest = setTimeout(() => {
    if (q > 0 && q < 1) return;
    stage.classList.remove('moving'); both.classList.toggle('there', q === 1); world.style.visibility = q === 1 && world.style.opacity === '0' ? 'hidden' : '';
    if (q === 1 && !arrived) arrive();
  }, calm.matches ? 0 : 220);
}
const away = () => scene1.getBoundingClientRect().bottom < 0;

export function glide(y) {
  if (calm.matches) return scrollTo(0, y);
  const from = scrollY, t0 = performance.now(), ms = 1500; let on = true; const stop = () => { on = false; };
  for (const kind of ['wheel', 'touchstart', 'keydown']) addEventListener(kind, stop, { once: true, passive: true });
  (function step(t) { if (!on) return; const k = clamp((t - t0) / ms); scrollTo({ top: mix(from, y, k < 0.5 ? 4 * k ** 3 : 1 - (-2 * k + 2) ** 3 / 2), behavior: 'instant' }); if (k < 1) requestAnimationFrame(step); })(t0);
}

/* ---- What the words say about the two clients ---- */
let gate = null;
/** On the way down, before the words can be read: they are about the thread that was chosen. */
function prepare() {
  const id = small.matches ? ORDER[0] : chosenId();
  if (gate?.id !== id || !crew.waits(id)) gate = { id, step: 0 };
  if (!small.matches) { clients.boot(); if (!clients.shows(id)) clients.visit(id); }
  if (!crew.waits(id)) crew.cue(id);
  tellStory();
}
function arrive() {
  arrived = true; clients.reach(true); tellStory();
  both.classList.add('resting');
  if (byKey) { byKey = false; $('h2', one).focus({ preventScroll: true }); }
}

/* ---- Nobody presses: the page does, once, and says so ---- */
let calledOff = () => {};
const wait = patience(6000, () => pressIt(true));
const mayPress = () => gate && !gate.own && arrived && !held && crew.waits(gate.id);
function pressIt(seen) {
  if (!mayPress() || away() || $('.drawer').open) return; const g = gate; g.own = true;
  const then = () => { if (!crew.waits(g.id)) return; g.byPage = true; crew.answer(g.id, true); };
  if (!seen || calm.matches) then(); else calledOff = press(both, small.matches ? onNotice : clients.approveOnPhone, then);
}
const onNotice = () => { const r = $('.notice .yes').getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; };
/** The scroll goes on to what comes of it. */
const hurry = () => { if (mayPress()) { wait.stop(); pressIt(false); } };
/** The visitor is at it: the page keeps its hands off this question. */
function callOff() { wait.stop(); calledOff(); }
function visitorActs() { callOff(); if (gate && arrived && crew.waits(gate.id)) gate.own = true; }
clients.onTouch(visitorActs);
for (const kind of ['pointermove', 'pointerdown']) addEventListener(kind, (e) => { if (kind === 'pointerdown' || Math.abs(e.movementX) + Math.abs(e.movementY) > 1) both.classList.remove('resting'); }, { passive: true });
both.addEventListener('click', visitorActs); both.addEventListener('keydown', visitorActs);
again.addEventListener('click', () => { if (!gate) return; gate.byPage = false; gate.own = true; gate.step = 0; clearTimeout(gate.timer); crew.cue(gate.id); tellStory(); });
const LINES = [
  'This agent is at work. In a moment it asks before it runs a command.',
  'The agent asks before it goes on. Press <b>Approve</b> on the phone, and watch the desktop go on.',
  'Both went on at once. The diff on the desktop is what the agent changed so far, and the tests run below it.',
  'Both know it at once. The agent leaves the files alone and goes on without the command.',
  'These are two real clients of one made-up server, all in this tab. Take over: write a message, open a file, go to another thread.',
];
const SMALL = [
  'Below is the desktop of this demo. In a moment its agent asks before it runs a command.',
  'Below is the desktop of this demo. Its agent asks before it runs a command: answer it from the phone in your hand.',
  'The desktop went on at once. This is what the agent changed.',
  'The desktop knows it at once. The agent goes on without the command.',
];
const NOBODY = 'Nobody answered, so this page pressed <b>Approve</b> for you. ';
function tellStory() {
  if (!gate) return; const g = gate, open = crew.waits(g.id);
  if (open) { g.item = crew.asked(g.id).item_id; if (g.step !== 1) { g.step = 1; clearTimeout(g.timer); } }
  else if (g.step === 1) {
    wait.stop();
    const no = crew.outcome(g.id, g.item) === 'cancelled'; g.step = no ? 3 : 2; g.no = no;
    if (!no && arrived && !small.matches) setTimeout(() => crew.review(g.id), 1500);
    g.timer = setTimeout(() => { if (gate === g && !small.matches) { g.step = 4; tellStory(); } }, 14000);
  }
  const text = (g.byPage && g.step === 2 ? NOBODY : '') + (small.matches ? SMALL[g.step === 4 ? 2 : g.step] : LINES[g.step]);
  if (open && arrived && !g.own) { if (!calm.matches) wait.start(); }
  again.hidden = g.step < 2;
  if (story.innerHTML !== text) story.innerHTML = text;
  both.dataset.answer = g.step < 2 ? 'open' : g.no ? 'no' : 'yes'; both.classList.toggle('asks', arrived && open);
  wake();
}
$('.notice').addEventListener('click', (e) => { const b = e.target.closest('button'); if (b && gate && crew.waits(gate.id)) crew.answer(gate.id, b.classList.contains('yes')); });

/* ---- The visitor takes the clients ---- */
function take(on) {
  if (small.matches) return clients.drawer('migrations');
  if (held === on) return; held = on;
  root.classList.toggle('held', on); $('.wide', use).textContent = on ? 'Back to the page' : 'Use the app';
  scrollTo({ top: scene1.offsetTop + run() * 1.1, behavior: 'instant' });
  clients.free(on); measure(); scrolled(); scene();
  if (on) { callOff(); clients.focus(); } else use.focus({ preventScroll: true });
}
use.addEventListener('click', () => take(!held));
addEventListener('keydown', (e) => { if (e.key === 'Escape' && held) take(false); });
clients.onEscape(() => (held ? take(false) : use.focus({ preventScroll: true })));
clients.onWarm(() => scene());

/* ---- Drawing ---- */
const metal = gl && forge(canvas, gl);
let awake = false, before = 0, empty = false;
function wake() { if (!awake) { awake = true; before = performance.now(); requestAnimationFrame(tick); } }
function tick(t) {
  const dt = Math.min(0.032, (t - before) / 1000 || 0.016); before = t;
  const to = both.dataset.answer === 'open' ? 0 : 1;
  if (calm.matches) { turn = aim; spin = 0; starTurn = starAim; pulse = 0; tilt = [0, 0]; side = to; }
  else {
    for (let i = 0; i < 2; i++) { spin += ((aim - turn) * (grip ? 240 : 90) - spin * (grip ? 26 : 13)) * dt / 2; turn += spin * dt / 2; }
    starTurn += (starAim - starTurn) * (1 - Math.exp(-dt * 7)); pulse *= Math.exp(-dt * 2.6);
    tilt = tilt.map((x, i) => x + (lean[i] - x) * (1 - Math.exp(-dt * 6)));
  }
  if (side !== to) { side = push ? side + (to - side) * (1 - Math.exp(-dt * 5)) : to; if (Math.abs(side - to) < 0.002) side = to; if (push && !held && box.t) look(ease(push)); }
  draw();
  const still = Math.abs(aim - turn) < 4e-4 && Math.abs(spin) < 4e-4 && pulse < 0.004 && Math.abs(starAim - starTurn) < 0.001 && side === to && tilt.every((x, i) => Math.abs(x - lean[i]) < 6e-4);
  if (still && !grip) awake = false; else requestAnimationFrame(tick);
}
function draw() {
  if (!metal || !box || !has(slot)) return;
  const out = p > 0.8; if (out && empty) return; metal.clear(); empty = out; if (out) return;
  mount(metal, { x: G.x, y: G.y, u: G.u, rot: turn, tilt, far: 900 }, starTurn, pulse);
}

export { metal };
export function scrolled() {
  const H = stage.clientHeight, y = -scene1.getBoundingClientRect().top;
  const q = clamp(y / run()), far = small.matches ? 0 : clamp((y - run() - 0.3 * H) / (0.8 * H)), z = calm.matches ? Math.round(far) : far;
  if (metal && q < 0.8 && lend(slot)) { metal.size(); empty = false; }
  if (q !== p || z !== push) {
    if (small.matches && q > 0.01 && p <= 0.01) choose(0);
    p = q; push = z; moved = performance.now(); scene(); draw();
  } else if (away() === both.classList.contains('on')) scene();
}
export function resized() { measure(); if (has(slot)) metal.size(); scene(); draw(); }
if (metal) root.classList.add('lit');
wake();
