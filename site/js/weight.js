// The stacks of the scene that compares sizes: each gear drops on the one below when they come into
// view. Until this runs, and with reduced motion, they stand there complete.
import { $, $$, calm } from './tools.js';

const stacks = $('.stacks');
if (!calm.matches && stacks.getBoundingClientRect().top > innerHeight) {
  for (const gear of $$('.stack img', stacks)) gear.style.setProperty('--wait', `${Math.round(gear.style.getPropertyValue('--k') * 38)}ms`);
  stacks.classList.add('waits');
  new IntersectionObserver(([e], me) => { if (e.isIntersecting) { me.disconnect(); stacks.classList.replace('waits', 'drops'); } }, { threshold: 0.35 }).observe(stacks);
}
