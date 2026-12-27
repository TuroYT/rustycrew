//! The message field: typed in with real keys, in Chrome and in WebKitGTK, the browser of the
//! desktop window on Linux.

use crate::harness::*;
use rustycrew_proto::{rpc::*, *};
use serde_json::{Value, json};
use std::process::Command;

const FIELD: &str = "document.querySelector('.composer [contenteditable]')";

/// The message as the lines of the field show it.
async fn text(page: &mut Page) -> String {
    let script = format!("[...{FIELD}.children].map((line) => line.textContent).join('\\n')");
    page.eval(&script).await.as_str().unwrap().to_owned()
}

async fn expect(page: &mut Page, wanted: &str) {
    let script = format!(
        "[...{FIELD}.children].map((line) => line.textContent).join('\\n') === {}",
        json!(wanted)
    );
    page.until(&format!("the message {wanted:?}"), &script)
        .await;
}

async fn empty(page: &mut Page) {
    page.eval(&format!(
        "{FIELD}.focus(); getSelection().selectAllChildren({FIELD}); document.execCommand('delete')"
    ))
    .await;
    expect(page, "").await;
}

/// How far the caret that is drawn stands from the one of the browser, or nothing while the
/// browser shows its own.
const DRIFT: &str = r#"(async () => {
  await new Promise((done) => requestAnimationFrame(() => setTimeout(done, 120)));
  const drawn = document.querySelector('.composer .field-caret');
  if (drawn.hidden) return null;
  const field = document.querySelector('.composer [contenteditable]');
  const range = getSelection().getRangeAt(0);
  let own = range.getBoundingClientRect();
  if (!own.height) {
    const node = range.startContainer;
    const next = node.childNodes?.[range.startOffset] ?? node.nextSibling;
    own = next.getBoundingClientRect();
  }
  const shown = drawn.getBoundingClientRect();
  return [shown.left + 1 - own.left, shown.top - own.top, getComputedStyle(field).caretColor];
})()"#;

async fn caret_is_on_the_spot(page: &mut Page, what: &str) {
    let found = page.eval(DRIFT).await;
    let Value::Array(found) = found else {
        panic!("{what}: no caret is drawn");
    };
    let drift = |at: usize| found[at].as_f64().unwrap().abs();
    assert!(drift(0) <= 1.5 && drift(1) <= 1.5, "{what}: {found:?}");
    assert_eq!(found[2], "rgba(0, 0, 0, 0)", "{what}: one caret only");
}

#[tokio::test]
async fn markdown_is_written_as_it_is_typed_and_the_caret_keeps_up() {
    // A browser without a window finds no mouse on a machine without one, and the caret is
    // only drawn for a mouse.
    let mouse = "--blink-settings=primaryPointerType=4,availablePointerTypes=4".to_owned();
    let Some(chrome) = Chrome::start_with(&[mouse]).await else {
        return;
    };
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let thread = client
        .call(ThreadCreate {
            message: Some(message("hello")),
            ..thread_in(&project, ACP, PermissionMode::FullAccess)
        })
        .await;
    client.follow(&thread.id).await;
    client.turn_end(&thread.id, 1).await;
    let code = server.code(&world, false).await;
    let address = format!("http://{}", server.address);
    let mut page = chrome.open(&format!("{address}/#pair={code}")).await;
    page.sees("shop").await;
    page.go(&format!("{address}/t/{}", thread.id)).await;
    page.until("the field", &format!("!!{FIELD}")).await;
    page.eval(&format!("{FIELD}.focus()")).await;

    page.keys("ffa été 🦀").await;
    expect(&mut page, "ffa été 🦀").await;
    caret_is_on_the_spot(&mut page, "after letters").await;

    // What a browser does by itself makes no line: the caret or a text next to the lines.
    empty(&mut page).await;
    page.keys("a").await;
    page.eval(&format!(
        "getSelection().collapse({FIELD}, {FIELD}.childNodes.length)"
    ))
    .await;
    page.keys("ffa").await;
    expect(&mut page, "affa").await;
    page.eval(&format!("{FIELD}.append(document.createTextNode('z'))"))
        .await;
    expect(&mut page, "affaz").await;

    empty(&mut page).await;
    page.keys("1. un").await;
    page.shift_enter().await;
    page.keys("deux").await;
    expect(&mut page, "1. un\n2. deux").await;
    page.shift_enter().await;
    caret_is_on_the_spot(&mut page, "after a new mark").await;
    page.shift_enter().await;
    page.keys("fin").await;
    expect(&mut page, "1. un\n2. deux\nfin").await;
    page.key("z", "KeyZ", 90, true, false).await;
    expect(&mut page, "1. un\n2. deux\n").await;

    empty(&mut page).await;
    page.keys("- a").await;
    page.shift_enter().await;
    page.keys("b").await;
    page.key("Tab", "Tab", 9, false, false).await;
    expect(&mut page, "- a\n  - b").await;

    empty(&mut page).await;
    page.keys("# Titre").await;
    page.shift_enter().await;
    page.keys("**gras** *penché* `code` ~~non~~").await;
    page.shift_enter().await;
    page.keys("> cité").await;
    page.shift_enter().await;
    page.shift_enter().await;
    page.keys("- [ ] à faire").await;
    let styled = format!(
        "['.md-heading', '.md-strong', '.md-emphasis', '.md-code', '.md-struck', '.md-quote', '.md-item'].every((one) => {FIELD}.querySelector(one))"
    );
    page.until("the styles", &styled).await;
    page.picture_everywhere("markdown").await;

    // An input method writes, and the composition is one step.
    empty(&mut page).await;
    page.keys("x ").await;
    page.compose(&["n", "に", "にほん"], "日本").await;
    expect(&mut page, "x 日本").await;
    page.keys(" ok").await;
    expect(&mut page, "x 日本 ok").await;
    caret_is_on_the_spot(&mut page, "after a composition").await;

    empty(&mut page).await;
    page.keys("שלום עולם").await;
    caret_is_on_the_spot(&mut page, "from right to left").await;

    empty(&mut page).await;
    page.keys(&"mot ".repeat(50)).await;
    caret_is_on_the_spot(&mut page, "on a wrapped line").await;

    // A long message: each key is taken in within two frames, even on a busy machine.
    empty(&mut page).await;
    let long = "- une ligne avec **du gras** et `du code`\n".repeat(300);
    page.eval(&format!(
        "document.execCommand('insertText', false, {})",
        json!(long)
    ))
    .await;
    assert!(text(&mut page).await.lines().count() >= 300);
    page.eval(
        "window.frames_ = []; let last = performance.now(); const tick = (now) => { if (!window.frames_) return; window.frames_.push(now - last); last = now; requestAnimationFrame(tick) }; requestAnimationFrame(tick)",
    )
    .await;
    let before = page.metric("TaskDuration").await;
    let typed = "des mots de plus ".repeat(4);
    page.keys(&typed).await;
    let spent = (page.metric("TaskDuration").await - before) * 1000.0;
    let frames = page
        .eval("(() => { const all = window.frames_.slice(1).sort((a, b) => a - b); window.frames_ = null; return [all.length, all[all.length >> 1], all[Math.floor(all.length * 0.95)], all[all.length - 1]] })()")
        .await;
    let each = spent / typed.chars().count() as f64;
    println!(
        "a key in a message of 300 lines: {each:.1} ms, frames [count, median, 95%, worst] {frames}"
    );
    assert!(each < 33.4, "{each} ms a key");

    empty(&mut page).await;
    page.keys("Regarde ceci :").await;
    page.shift_enter().await;
    page.keys("```rust").await;
    page.shift_enter().await;
    page.keys("fn main() { println!(\"une ligne assez longue pour défiler dans la bulle\"); }")
        .await;
    page.picture("composing").await;
    // Out of the code, then sent.
    page.key("ArrowDown", "ArrowDown", 40, false, false).await;
    page.press("Submit message").await;
    client.turn_end(&thread.id, 2).await;
    let bubble = r#"(() => {
      const all = document.querySelectorAll('.said-words');
      const one = all[all.length - 1];
      const lane = one.closest('.said').getBoundingClientRect();
      const box = one.getBoundingClientRect();
      return Math.abs(box.right - lane.right) < 1 && box.left > lane.left + 1;
    })()"#;
    page.until("the message on the right", bubble).await;
    page.picture_everywhere("bubble").await;
    page.check();
}

/// Set where this test is to run: it needs WebKitGTK, PyGObject, xdotool and Xvfb.
const ASKED: &str = "RUSTYCREW_WEBKIT_TESTS";

fn software_egl() -> Option<(&'static str, &'static str)> {
    let mesa = "/usr/share/glvnd/egl_vendor.d/50_mesa.json";
    std::path::Path::new(mesa)
        .exists()
        .then_some(("__EGL_VENDOR_LIBRARY_FILENAMES", mesa))
}

#[tokio::test]
async fn every_letter_typed_in_webkit_stays_on_its_line() {
    if std::env::var_os(ASKED).is_none() {
        eprintln!("skipped, {ASKED} is not set");
        return;
    }
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let thread = client
        .call(ThreadCreate {
            message: Some(message("hello")),
            ..thread_in(&project, ACP, PermissionMode::FullAccess)
        })
        .await;
    client.follow(&thread.id).await;
    client.turn_end(&thread.id, 1).await;
    let code = server.code(&world, false).await;
    let link = format!("http://{}/t/{}#pair={code}", server.address, thread.id);
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/e2e/webkit.py");
    let done = tokio::task::spawn_blocking(move || {
        Command::new("xvfb-run")
            .args([
                "-a",
                "-s",
                "-screen 0 1280x900x24",
                "python3",
                script,
                &link,
            ])
            .env("GDK_BACKEND", "x11")
            // The virtual screen has no graphics card: a driver of one would crash it.
            .envs(software_egl())
            .env("WEBKIT_DISABLE_COMPOSITING_MODE", "1")
            .output()
            .unwrap()
    });
    let done = done.await.unwrap();
    let said = String::from_utf8_lossy(&done.stdout);
    println!("{said}");
    assert!(
        done.status.success(),
        "{said}\n{}",
        String::from_utf8_lossy(&done.stderr)
    );
}
