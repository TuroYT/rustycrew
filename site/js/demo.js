// The whole client in a frame. The address of this page follows the screen of the client, so that
// a reload, a bookmark and the back button do what they should.
const main = document.querySelector('.client'), wide = matchMedia('(min-width: 761px)').matches;
// It opens on a thread that waits for an answer; on a phone, on the list of threads.
const at = new URLSearchParams(location.search).get('at') ?? (wide ? '/t/approve' : null);
const f = document.createElement('iframe'); f.title = 'RustyCrew with a made-up server';
f.src = `../app/${at ? `?at=${encodeURIComponent(at)}` : ''}`;
f.addEventListener('load', () => {
  const w = f.contentWindow, mirror = () => {
    const now = new URLSearchParams(w.location.search).get('at');
    history.replaceState(null, '', now && now !== '/' ? `?at=${encodeURIComponent(now).replaceAll('%2F', '/')}` : './');
  };
  for (const name of ['pushState', 'replaceState']) { const as = w.history[name]; w.history[name] = function (...a) { as.apply(this, a); mirror(); }; }
  w.addEventListener('popstate', mirror);
  let tries = 0;
  const t = setInterval(() => {
    if (w.document.querySelector('main')) { clearInterval(t); f.classList.add('live'); f.focus(); }
    else if (++tries === 200) main.querySelector('.wait').textContent = 'The app takes long to load. Your browser may be too old for it: it needs WebAssembly.';
  }, 100);
});
main.append(f);
