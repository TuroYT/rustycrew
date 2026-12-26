// Plays the crew of crates/web/src/demo/crew.json until the real client is there, and for good
// where it is not loaded (on a phone). It sends the frames the server would send, as far as the
// panes read them. The pace and the order of the questions are those of crew.rs.
const NOMINATE = 4500, NEXT = 2500, LOOK = 60000, ALL_BUSY = 5000;
const VERBS = { look: ['Grep', 'search'], read: ['Read', 'read'], run: ['Bash', 'command'], search: ['Bash', 'command'], ask: ['Bash', 'command'] };
const REFUSED = 'Understood, I leave it as it is and go on with the rest.';

export function understudy(parts, tell) {
  const now = () => Date.now();
  let count = 0, stopped = false, lastAnswer = 0;
  const cued = new Set(), leftAt = new Map(), answered = new Set(), turn = {}, views = {};
  const by = Object.fromEntries(parts.map((p) => [p.id, p]));
  const kind = (beat) => (typeof beat === 'string' ? beat : Object.keys(beat)[0]);
  const question = (p) => p.beats.findIndex((b) => ['ask', 'change'].includes(kind(b)));
  const forPage = (p) => p.beats.at(-1) === 'stop';
  const after = (ms, then) => setTimeout(() => stopped || then(), ms);

  const send = (id, change) => tell({ type: 'thread', thread_id: id, change });
  const status = (id, s, extra) => tell({ type: 'shell', change: { type: 'thread', thread: { ...(views[id].thread = { ...views[id].thread, status: s, ...extra }) } } });
  const row = (id, body) => { const item = { id: `u${++count}`, body }; send(id, { type: 'item', item }); return item; };
  const tool = (k, title, rest) => ({ type: 'tool', name: VERBS[k]?.[0] ?? 'Edit', kind: VERBS[k]?.[1] ?? 'edit', title, status: 'completed', output: '', changes: [], ...rest });
  const patch = ([path, text]) => tool('edit', path, { changes: [{ path, patch: text }] });

  function atOnce(id, beat) {
    const k = kind(beat), v = beat[k];
    if (k === 'user') row(id, { type: 'user', text: v });
    else if (k === 'say') row(id, { type: 'assistant', text: v });
    else if (k === 'look') row(id, tool(k, v[0], { output: v[1] }));
    else if (k === 'read') row(id, tool(k, v));
    else if (k === 'edit') row(id, patch(v));
    else if (k === 'run') row(id, tool(k, v[0], { output: v[1].join('') }));
  }

  const later = (p, at, ms) => { const t = turn[p.id]; after(ms, () => (at === 0 || (turn[p.id] === t && t)) && play(p, at)); };
  const goesOn = (id, t) => turn[id] === t && t;

  function play(p, at) {
    const id = p.id;
    if (at === 0) { open(id, p.beats[0].user); return later(p, 1, 900); }
    const t = turn[id]; if (!t) return;
    if (cued.has(id) && at !== question(p)) { leftAt.set(id, at); at = question(p); }
    const beat = p.beats[at], k = kind(beat), v = beat[k], next = (ms) => later(p, at + 1, ms);
    if (k === 'look' || k === 'read') { atOnce(id, beat); next(1100); }
    else if (k === 'edit') { atOnce(id, beat); next(2200); }
    else if (k === 'say') utter(id, t, v, () => next(1300));
    else if (k === 'run') { const item = row(id, tool(k, v[0], { status: 'running' })); print(p, at, t, item, v[1], v[2]); }
    else if (k === 'search') { const item = row(id, tool(k, v, { status: 'running' })); seek(p, at, t, item, 1); }
    else if (k === 'ask' || k === 'change') { if (cued.has(id)) ask(id, k, v); else next(0); }
    else if (k === 'end') {
      if (shouldGoOn()) return later(p, at, 900);
      end(id); later(p, 0, answered.delete(id) ? LOOK : NEXT);
    } else if (k === 'stop') end(id);
  }
  const open = (id, text) => { turn[id] = ++count; status(id, 'running', { turn_started_at: now() }); row(id, { type: 'user', text }); };
  const end = (id) => { turn[id] = 0; status(id, 'idle'); };
  const shouldGoOn = () => parts.some((p) => !forPage(p) && views[p.id].thread.status === 'idle') || now() - lastAnswer < ALL_BUSY;

  function ask(id, k, v) {
    cued.delete(id);
    const body = k === 'ask' ? { ...tool(k, v[0]), status: 'running' } : { ...patch(v), status: 'running' };
    const item = row(id, body), [title, reason] = k === 'ask' ? v : [v[0], v[2]];
    const request = { id: `r${++count}`, item_id: item.id, created_at: now(), body: { type: 'approval', kind: body.kind, title, reason, changes: body.changes } };
    views[id].asked = { request, item };
    send(id, { type: 'request', request }); status(id, 'needs_approval');
  }
  function utter(id, t, text, then) {
    const item = row(id, { type: 'assistant', text: '' }), words = text.split(/(?<= )/);
    (function word() {
      if (!goesOn(id, t)) return;
      if (!words.length) return then();
      send(id, { type: 'append', item_id: item.id, text: words.shift() }); after(70, word);
    })();
  }
  const close = (id, item, s) => { item.body = { ...item.body, status: s }; send(id, { type: 'item', item }); };
  function print(p, at, t, item, lines, pace) {
    let n = 0;
    (function line() {
      if (!goesOn(p.id, t)) return;
      if (n === lines.length) { item.body.output = lines.join(''); close(p.id, item, 'completed'); return later(p, at + 1, 900); }
      send(p.id, { type: 'append', item_id: item.id, text: lines[n++] }); after(cued.has(p.id) ? pace / 4 : pace, line);
    })();
  }
  function seek(p, at, t, item, pass) {
    if (!goesOn(p.id, t)) return;
    if (cued.has(p.id)) { close(p.id, item, 'completed'); return play(p, at + 1); }
    if (pass % 8 === 1) { const text = `pass ${String(pass).padStart(4)}   ${(3.7 + 1.9 * 0.97 ** pass).toFixed(2)} s\n`; item.body.output += text; send(p.id, { type: 'append', item_id: item.id, text }); }
    after(400, () => seek(p, at, t, item, pass + 1));
  }
  function nominate(p) {
    after(NOMINATE, () => {
      const crew = parts.filter((x) => !forPage(x)), i = parts.indexOf(p);
      if (crew.some((x) => cued.has(x.id) || views[x.id].thread.status === 'needs_approval')) return;
      const next = parts.map((_, n) => parts[(i + 1 + n) % parts.length]).find((x) => x !== p && !forPage(x) && views[x.id].thread.status === 'running');
      if (next) cued.add(next.id);
    });
  }

  // The crew as it stands when the page opens: the same as the panes written into the page.
  const start = Object.fromEntries(parts.map((p, n) => {
    const view = { thread: { id: p.id, title: p.title, status: 'running', turn_started_at: now() - (20 + 23 * n) * 1000 }, items: [], requests: [] };
    return [p.id, (views[p.id] = view)];
  }));
  tell({ type: 'start', views: start });
  for (const p of parts) {
    turn[p.id] = ++count;
    for (const b of p.beats.slice(0, p.done)) atOnce(p.id, b);
    if (question(p) === p.done) { cued.add(p.id); play(p, p.done); } else later(p, p.done, 900);
  }

  return {
    answer(id, ok) {
      const { asked } = views[id], p = by[id]; if (!asked) return;
      views[id].asked = null; lastAnswer = now(); answered.add(id);
      close(id, asked.item, ok ? 'completed' : 'cancelled');
      send(id, { type: 'request_closed', id: asked.request.id }); status(id, 'running');
      const next = Math.max(leftAt.get(id) ?? 0, question(p) + 1); leftAt.delete(id);
      if (!forPage(p)) nominate(p);
      if (ok) later(p, next, 700);
      else utter(id, turn[id], forPage(p) ? 'The name stays marked.' : REFUSED, () => later(p, p.beats.length - 1, 700));
    },
    cue(id) {
      if (views[id].thread.status === 'needs_approval') return;
      cued.add(id);
      if (!turn[id]) { const p = by[id]; open(id, forPage(p) ? 'Ask me again.' : p.beats[0].user); later(p, question(p), 600); }
    },
    stop() { stopped = true; },
  };
}
