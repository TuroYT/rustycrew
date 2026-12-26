import { calm, small } from './tools.js';
import * as crew from './crew.js';
import * as stage from './stage.js';
import * as parts from './parts.js';
import * as name from './name.js';
import * as clients from './clients.js';
import './weight.js';
import './copy.js';

crew.start(await fetch(new URL('crew.json', import.meta.url)).then((r) => r.json()));

let asked = false;
function scrolled() { asked = false; stage.scrolled(); parts.scrolled(); name.scrolled(); }
function resized() { stage.resized(); parts.resized(); name.resized(); scrolled(); }
addEventListener('scroll', () => { if (!asked) { asked = true; requestAnimationFrame(scrolled); } }, { passive: true });
addEventListener('resize', resized);
for (const query of [calm, small]) query.addEventListener('change', resized);
resized();
document.fonts?.ready.then(resized);

// The clients come after the text, and by themselves only where the visitor does not save data.
const later = window.requestIdleCallback ?? setTimeout, load = () => later(() => setTimeout(clients.boot, 500));
if (!navigator.connection?.saveData) document.readyState === 'complete' ? load() : addEventListener('load', load);
