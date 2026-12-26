// Copy buttons beside commands.
for (const box of document.querySelectorAll('.code')) {
  const code = box.querySelector('code'), b = document.createElement('button');
  b.type = 'button'; b.className = 'copy'; b.textContent = 'Copy'; box.append(b);
  b.addEventListener('click', async () => {
    try { await navigator.clipboard.writeText(code.innerText.trimEnd()); b.textContent = 'Copied'; }
    catch { getSelection().selectAllChildren(code); b.textContent = 'Press Ctrl+C'; }
    setTimeout(() => { b.textContent = 'Copy'; }, 2000);
  });
}
