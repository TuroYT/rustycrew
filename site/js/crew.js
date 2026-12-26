// What the page knows about the eight threads, and how it answers them. Two servers can be behind
// it: the understudy at first, then the one that the real client holds. The page changes over
// when both have the same questions open, so that no question comes or goes by the change.
import { understudy } from './understudy.js';

export const ORDER = ['migrations', 'contours', 'name', 'reports', 'camt', 'tiles', 'frame', 'pairing'];
export const views = {};
const ears = [], me = `page-${Math.random()}`, waiting = new Map(), owed = new Map(), real = {};
let script = null, line = null, live = false, count = 0, giveUp = 0;

export const listen = (ear) => ears.push(ear);
export const isLive = () => live;
export const waits = (id) => (views[id]?.requests.length ?? 0) > 0;
export const asked = (id) => views[id]?.requests[0];
/** What became of the last question: 'completed', 'cancelled', or nothing yet. */
export const outcome = (id, item) => views[id]?.items.find((i) => i.id === item)?.body.status;

export function start(parts) {
  script = understudy(parts, (frame) => {
    if (frame.type === 'start') Object.assign(views, frame.views);
    else if (!live) hear(views, frame, true);
  });
}

function hear(store, f, shown) {
  if (f.type === 'shell' && f.change.type === 'thread') {
    const v = store[f.change.thread.id]; if (!v) return;
    v.thread = f.change.thread; if (shown) tell(v.thread.id, 'thread');
    return;
  }
  const v = f.type === 'thread' && store[f.thread_id], c = f.change; if (!v) return;
  if (c.type === 'item') { const i = v.items.findIndex((x) => x.id === c.item.id); i < 0 ? v.items.push(structuredClone(c.item)) : (v.items[i] = structuredClone(c.item)); }
  else if (c.type === 'append') { const b = v.items.find((x) => x.id === c.item_id)?.body; if (b) b.type === 'tool' ? (b.output += c.text) : (b.text += c.text); }
  else if (c.type === 'request') v.requests.push(c.request);
  else if (c.type === 'request_closed') v.requests = v.requests.filter((r) => r.id !== c.id);
  if (v.items.length > 40) v.items.splice(0, 20);
  if (shown) tell(f.thread_id, c.type);
}
const tell = (id, what) => { for (const ear of ears) ear(id, what); };

/* ---- The real server ---- */
const say = (note) => line?.postMessage(JSON.stringify(note));
const call = (method, params) => new Promise((done) => { waiting.set(++count, done); say({ t: 'call', from: me, id: count, call: { method, params } }); });
const respond = (id, ok) => { const r = (live ? views : real)[id]?.requests[0]; if (r) call('request_respond', { thread_id: id, request_id: r.id, answer: ok ? { type: 'allow', scope: 'once' } : { type: 'deny', feedback: null } }); return !!r; };

export function connect(room) {
  if (line || !('BroadcastChannel' in window)) return;
  line = new BroadcastChannel(`rustycrew-demo-${room}`);
  line.onmessage = async ({ data }) => {
    const n = JSON.parse(data);
    if (n.t === 'lead') say({ t: 'join' });
    else if (n.t === 'answer' && n.to === me) { waiting.get(n.id)?.(n.outcome.ok); waiting.delete(n.id); }
    else if (n.t === 'frame') { hear(live ? views : real, n.frame, live); if (!live) changeOver(); }
    else if (n.t === 'welcome' && !live && !giveUp) {
      giveUp = setTimeout(() => changeOver(true), 12000);
      await Promise.all(ORDER.map(async (id) => { const v = await call('thread_subscribe', { id }); if (v) real[id] = v; }));
      for (const id of ORDER) if (real[id] && waits(id) && !real[id].requests.length) say({ t: 'cue', thread: id });
      if (owed.has('name')) say({ t: 'cue', thread: 'name' });
      changeOver();
    }
  };
}
function changeOver(now) {
  if (live || !ORDER.every((id) => real[id])) return;
  for (const [id, ok] of owed) if (respond(id, ok)) owed.delete(id);
  if (!now && (owed.size || !ORDER.every((id) => waits(id) === real[id].requests.length > 0))) return;
  live = true; clearTimeout(giveUp); script?.stop(); Object.assign(views, real);
  for (const id of ORDER) tell(id, 'thread');
}

export function answer(id, ok) {
  if (live) return respond(id, ok);
  if (id === 'migrations' || id === 'name') owed.set(id, ok);
  script?.answer(id, ok); if (line) changeOver();
}
export function cue(id) { if (live) say({ t: 'cue', thread: id }); else if (!line || !real[id]) script?.cue(id); else { script?.cue(id); say({ t: 'cue', thread: id }); } }
export const go = (id) => say({ t: 'go', thread: id });
export const review = (id) => say({ t: 'review', thread: id });
