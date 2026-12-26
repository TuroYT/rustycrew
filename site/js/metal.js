// One canvas and one WebGL context for the whole page. The gear, the parts and the plate borrow
// it in turn; whoever has it not shows nothing or a still picture.
export const canvas = Object.assign(document.createElement('canvas'), { className: 'metal' });
canvas.setAttribute('aria-hidden', 'true');
export const gl = canvas.getContext('webgl2', { antialias: true, alpha: true, premultipliedAlpha: true, powerPreference: 'high-performance' });
let owner = null;
export const has = (host) => owner === host;
export function lend(host) {
  if (owner === host) return false;
  owner = host; host.append(canvas); return true;
}
canvas.addEventListener('webglcontextlost', () => { owner = null; canvas.remove(); document.documentElement.classList.remove('lit', 'plated'); });
