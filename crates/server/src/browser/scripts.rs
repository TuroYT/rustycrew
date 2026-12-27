//! The few scripts of ours that run in pages, in a world that the scripts of the page cannot
//! see. Numbers are the only things put into them.

/// The element at a place, through shadow roots and frames of the same site. `ox` and `oy` are
/// where its frame begins.
const AT: &str = "
const at = (x, y) => {
  let root = document, ox = 0, oy = 0, element = null;
  for (let depth = 0; depth < 20; depth++) {
    element = root.elementFromPoint(x - ox, y - oy);
    if (!element) return null;
    if (element.shadowRoot && element.shadowRoot.elementFromPoint(x - ox, y - oy) !== element
        && element.shadowRoot.elementFromPoint(x - ox, y - oy)) { root = element.shadowRoot; continue; }
    let inside = null;
    try { inside = element.contentDocument; } catch {}
    if (!inside) break;
    const box = element.getBoundingClientRect();
    ox += box.left + element.clientLeft; oy += box.top + element.clientTop;
    root = inside;
  }
  return { element, ox, oy };
};
const area = ({ element, ox, oy }) => {
  const box = element.getBoundingClientRect();
  return { x: box.left + ox, y: box.top + oy, width: box.width, height: box.height };
};";

/// The choices of a closed list at a place. It is remembered for [`pick`].
pub fn menu_at(x: f64, y: f64) -> String {
    format!(
        "(() => {{ {AT}
  const found = at({x}, {y});
  const list = found && found.element.closest('select');
  if (!list || list.multiple || list.size > 1 || list.matches(':disabled')
      || list.options.length > 1000) return null;
  globalThis.openList = list;
  list.focus();
  return {{
    options: [...list.options].map(one => ({{
      label: one.label.slice(0, 200).toWellFormed(), disabled: one.matches(':disabled') }})),
    chosen: list.selectedIndex < 0 ? null : list.selectedIndex,
    area: area({{ ...found, element: list }}),
  }};
}})()"
    )
}

/// Takes a choice of the list that was opened last.
pub fn pick(index: usize) -> String {
    format!(
        "(() => {{
  const list = globalThis.openList;
  const option = list && list.isConnected && list.options[{index}];
  if (!option || option.matches(':disabled') || list.selectedIndex === {index}) return;
  list.selectedIndex = {index};
  list.dispatchEvent(new Event('input', {{ bubbles: true, composed: true }}));
  list.dispatchEvent(new Event('change', {{ bubbles: true }}));
}})()"
    )
}

/// Chooses in the list `this`: by the value or the text of a choice.
pub const SELECT: &str = "function (wanted) {
  if (!(this instanceof HTMLSelectElement)) return 'it is not a list of choices';
  const same = (one) => one.value === wanted || one.label.trim() === wanted.trim();
  const option = [...this.options].find(same);
  if (!option) return 'it has no such choice. It has: '
    + [...this.options].slice(0, 50).map(one => JSON.stringify(one.label.trim().slice(0, 200).toWellFormed())).join(', ');
  if (option.matches(':disabled')) return 'this choice is disabled';
  option.selected = true;
  this.dispatchEvent(new Event('input', { bubbles: true, composed: true }));
  this.dispatchEvent(new Event('change', { bubbles: true }));
  return null;
}";

pub const IS_LIST: &str = "function () { return this instanceof HTMLSelectElement; }";

/// The selected text, also of a field.
pub const SELECTION: &str = "(() => {
  let field = document.activeElement;
  while (field) {
    let inner = field.shadowRoot && field.shadowRoot.activeElement;
    try { inner = inner || (field.contentDocument && field.contentDocument.activeElement); } catch {}
    if (!inner) break;
    field = inner;
  }
  const isField = field && 'value' in field && typeof field.selectionStart === 'number';
  if (isField && field.type === 'password') return '';
  const text = isField ? field.value.slice(field.selectionStart, field.selectionEnd)
    : String((field ? field.ownerDocument : document).getSelection() || '');
  return text.slice(0, 1000000).toWellFormed();
})()";

/// What stands at a place, for a person who points at it.
pub fn element_at(x: f64, y: f64) -> String {
    format!(
        "(() => {{ {AT}
  const found = at({x}, {y});
  if (!found) return null;
  const {{ element }} = found;
  const name = (one) => {{
    if (one.id && one.ownerDocument.querySelectorAll('#' + CSS.escape(one.id)).length === 1)
      return '#' + CSS.escape(one.id);
    const kind = one.localName;
    const mark = one.getAttribute('data-testid');
    if (mark) return kind + '[data-testid=' + JSON.stringify(mark) + ']';
    const same = one.parentElement
      ? [...one.parentElement.children].filter(other => other.localName === kind) : [];
    return same.length > 1 ? kind + ':nth-of-type(' + (same.indexOf(one) + 1) + ')' : kind;
  }};
  const path = [];
  for (let one = element; one && path.length < 8; one = one.parentElement) {{
    path.unshift(name(one));
    if (path[0][0] === '#') break;
  }}
  const secret = element.type === 'password';
  const copy = element.cloneNode(false);
  if (secret) copy.removeAttribute('value');
  return {{
    selector: path.join(' > ').toWellFormed(),
    text: (secret ? '' : element.innerText || element.value || '').trim().slice(0, 500).toWellFormed(),
    html: copy.outerHTML.slice(0, 500).toWellFormed(),
    area: area(found),
  }};
}})()"
    )
}

/// What an agent waits for: all of it at once.
pub fn has(text: Option<&str>, selector: Option<&str>) -> String {
    let quoted = |text: Option<&str>| serde_json::Value::from(text).to_string();
    format!(
        "(() => {{
  const text = {}, selector = {};
  if (text !== null && !(document.body && document.body.innerText.includes(text))) return false;
  if (selector === null) return true;
  const found = document.querySelector(selector);
  return !!found && found.checkVisibility({{ visibilityProperty: true }});
}})()",
        quoted(text),
        quoted(selector)
    )
}

/// Makes a JPEG in base64 smaller.
pub fn shrink(picture: &str, width: u32, height: u32) -> String {
    format!(
        "(async () => {{
  const bytes = Uint8Array.from(atob('{picture}'), one => one.charCodeAt(0));
  const image = await createImageBitmap(new Blob([bytes], {{ type: 'image/jpeg' }}));
  const canvas = new OffscreenCanvas({width}, {height});
  const pen = canvas.getContext('2d');
  pen.imageSmoothingQuality = 'high';
  pen.drawImage(image, 0, 0, {width}, {height});
  const small = await canvas.convertToBlob({{ type: 'image/jpeg', quality: 0.7 }});
  const parts = new Uint8Array(await small.arrayBuffer());
  let text = '';
  for (let at = 0; at < parts.length; at += 32768)
    text += String.fromCharCode(...parts.subarray(at, at + 32768));
  return btoa(text);
}})()"
    )
}
