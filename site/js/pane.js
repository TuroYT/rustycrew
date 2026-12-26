// Draws the conversation of one thread. `pane` in build.py writes the same into the page for the
// first paint: change both together.
const esc = (s) => String(s).replace(/[&<>]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' })[c]);
const ico = (n) => `<svg class="ico" viewBox="0 0 24 24" aria-hidden="true"><use href="#i-${n}"/></svg>`;
const VERB = { command: ['Ran', 'Running'], read: ['Read', 'Reading'], search: ['Searched', 'Searching'], edit: ['Edited', 'Editing'] };
export const STATE = { running: 'Working', starting: 'Starting', needs_approval: 'Approval', needs_answer: 'Input', idle: 'Done', failed: 'Failed' };

const lines = (patch) => (patch || '').split('\n').slice(1);
function counts(changes) {
  const l = lines(changes[0].patch), n = (c) => l.filter((x) => x[0] === c).length;
  return `<ins>+${n('+')}</ins> <del>-${n('-')}</del>`;
}
function row(item, near) {
  const b = item.body;
  if (b.type === 'user') return `<p class="mine">${esc(b.text)}</p>`;
  if (b.type === 'assistant') return b.text ? `<p>${esc(b.text.replace(/`/g, ''))}</p>` : '';
  if (b.type !== 'tool') return '';
  const stopped = b.status === 'cancelled' ? 'Declined' : '';
  const verb = stopped || (VERB[b.kind] || ['Used', 'Using'])[b.status === 'running' ? 1 : 0];
  const more = b.changes?.length ? counts(b.changes) : '';
  const out = b.kind === 'command' && b.output && !stopped ? `<pre>${esc(b.output.trimEnd().split('\n').slice(-3).join('\n'))}</pre>` : '';
  return `<div class="tool">${ico(b.kind)}<span>${verb}</span><em>${esc(b.title)}</em>${more}</div>${out}${near && b.changes?.length ? patch(b.changes[0]) : ''}`;
}

const patch = (change) => `<kbd class="patch">${lines(change.patch).filter((l) => /^[+-]/.test(l)).map((l) => `<span class="${l[0] === '+' ? 'in' : 'out'}">${esc(l)}</span>`).join('')}</kbd>`;
function card(request) {
  const b = request.body, file = b.changes?.length > 0;
  const what = file ? patch(b.changes[0]) : `<kbd>${esc(b.title || '')}</kbd>`;
  return `<div class="card"><h3>${ico(file ? 'edit' : 'shield')}${file ? `File change <em>${esc(b.title)}</em>` : 'Command approval'}</h3>${what}<div><span>${esc(b.reason || '')}</span><button type="button" class="no">Decline</button><button type="button" class="yes">Approve</button></div></div>`;
}

/** `near`: with the changes below each edit. */
export function feed(view, near) {
  const ask = view.requests?.[0];
  return view.items.slice(-5).filter((i) => !(ask && i.id === ask.item_id)).map((i) => row(i, near)).join('') + (ask ? card(ask) : '');
}
export const age = (ms) => { const s = Math.max(0, Math.round(ms / 1000)); return s < 60 ? `${s}s` : `${Math.floor(s / 60)}m ${s % 60}s`; };
