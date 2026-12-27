//! Ultracode in a real browser: turned on from the composer, kept, turned off, and only
//! where the model has it.

use crate::harness::*;
use rustycrew_proto::{rpc::*, *};
use serde_json::json;

const MESSAGE: &str = ".composer [contenteditable=true]";
const SWITCH: &str = ".ultra-row input";
/// The teeth on the field, the word beside the model, what bursts.
const SHOWN: &str = "[!!document.querySelector('.ultra-teeth'), \
    !!document.querySelector('.control-ultra'), !!document.querySelector('.ultra-burst')]";

/// How long each frame of the next moments took, in milliseconds: `[middle, worst, frames]`.
const FRAMES: &str = "new Promise((done) => {
  const times = [];
  let last;
  const look = (now) => {
    if (last !== undefined) times.push(now - last);
    last = now;
    if (times.length < 90) return requestAnimationFrame(look);
    times.sort((a, b) => a - b);
    done([times[45], times[89], times.length]);
  };
  requestAnimationFrame(look);
})";

async fn until_shown(page: &mut Page, what: &str, teeth: bool) {
    let script = format!(
        "(() => {{ const [teeth, word] = {SHOWN}; return teeth === {teeth} && word === {teeth} }})()"
    );
    page.until(what, &script).await;
}

/// Clicks what a selector finds, once it is there.
async fn click(page: &mut Page, selector: &str) {
    let script = format!(
        "(() => {{ const e = document.querySelector({}); if (!e || e.disabled) return false; e.click(); return true }})()",
        json!(selector)
    );
    page.until(selector, &script).await;
}

async fn until_config(client: &Client, thread: &ThreadId, is_on: bool) {
    client
        .until("the choice of the thread", |state| {
            let options = &state.thread(thread)?.config.options;
            (options.contains_key(ModelOption::ULTRACODE) == is_on).then_some(())
        })
        .await;
}

async fn thread_with(client: &Client, project: &Project, model: &str, on: bool) -> Thread {
    let mut new = thread_in(project, CLAUDE, PermissionMode::FullAccess);
    new.config.model = Some(model.to_owned());
    if on {
        let on = ModelOption::ON.to_owned();
        new.config
            .options
            .insert(ModelOption::ULTRACODE.to_owned(), on);
    }
    new.message = Some(message("hello"));
    let thread = client.call(ThreadCreate { ..new }).await;
    client.follow(&thread.id).await;
    client.turn_end(&thread.id, 1).await;
    thread
}

#[tokio::test]
async fn ultracode_is_turned_on_for_a_thread_and_off_again() {
    let Some(chrome) = Chrome::start().await else {
        return;
    };
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    client
        .until("the models of the agent", |state| {
            let agents = &state.hello.agents;
            let agent = agents.iter().find(|agent| agent.id.as_str() == CLAUDE)?;
            (!agent.models.is_empty()).then_some(())
        })
        .await;
    let large = thread_with(&client, &project, "claude-fake-deep", false).await;
    let small = thread_with(&client, &project, "claude-fake-small", true).await;

    let code = server.code(&world, false).await;
    let address = format!("http://{}", server.address);
    let mut page = chrome.open(&format!("{address}/#pair={code}")).await;
    page.sees("shop").await;
    page.go(&format!("{address}/t/{}", large.id)).await;
    page.sees("You said: hello").await;
    until_shown(&mut page, "nothing of it yet", false).await;

    click(&mut page, ".control-model").await;
    page.until(
        "the switch",
        &format!("!!document.querySelector('{SWITCH}')"),
    )
    .await;
    page.picture_everywhere("ultracode-switch").await;
    click(&mut page, ".control-model").await;
    page.until(
        "the panel is closed",
        "!document.querySelector('.model-picker')",
    )
    .await;
    click(&mut page, ".control-model").await;
    click(&mut page, SWITCH).await;
    let frames = page.eval(FRAMES).await;
    println!("frames while it is turned on [middle, worst, count]: {frames}");
    until_shown(&mut page, "the mark", true).await;
    until_config(&client, &large.id, true).await;
    page.until(
        "the burst is over",
        "!document.querySelector('.ultra-burst')",
    )
    .await;
    page.until("nothing moves", "document.getAnimations().length === 0")
        .await;
    page.picture("ultracode-on").await;

    // Again, for pictures of the burst itself.
    for (at, name) in [(200, "gear"), (500, "teeth"), (800, "crew")] {
        // A panel on its way out is still in the page: its switch is not the one to press.
        page.until(
            "the panel is gone",
            "!document.querySelector('.model-picker')",
        )
        .await;
        click(&mut page, ".control-model").await;
        click(&mut page, SWITCH).await;
        until_shown(&mut page, "off", false).await;
        click(&mut page, SWITCH).await;
        page.eval(&format!(
            "new Promise((done) => requestAnimationFrame(() => {{ \
             for (const one of document.getAnimations()) {{ one.pause(); one.currentTime = {at} }} done() }}))"
        ))
        .await;
        page.picture(&format!("ultracode-burst-{name}")).await;
        page.eval("document.getAnimations().forEach((one) => one.finish())")
            .await;
        page.until(
            "the burst is over",
            "!document.querySelector('.ultra-burst')",
        )
        .await;
    }

    page.type_in(MESSAGE, "a note").await;
    let typing = page
        .eval(&format!(
            "(() => {{ const field = document.querySelector('{MESSAGE}'); \
             const frames = {FRAMES}; let at = 0; const type = () => {{ \
             document.execCommand('insertText', false, 'é'); if (++at < 80) requestAnimationFrame(type) }}; \
             field.focus(); requestAnimationFrame(type); return frames }})()"
        ))
        .await;
    println!("frames while typing with it on [middle, worst, count]: {typing}");

    // After a reload it is there, and nothing moves.
    page.go(&format!("{address}/t/{}", large.id)).await;
    page.sees("You said: hello").await;
    until_shown(&mut page, "the mark after a reload", true).await;
    let burst = page.eval("!!document.querySelector('.ultra-burst')").await;
    assert_eq!(burst, false, "only when it is turned on");
    page.picture_everywhere("ultracode-reloaded").await;

    // Not carried into the next thread of the project.
    page.go(&format!("{address}/")).await;
    page.until(
        "the first screen",
        &format!("!!document.querySelector('{MESSAGE}')"),
    )
    .await;
    until_shown(&mut page, "a new thread without it", false).await;

    // Off, and still off after a reload.
    page.go(&format!("{address}/t/{}", large.id)).await;
    until_shown(&mut page, "back in the thread", true).await;
    click(&mut page, ".control-model").await;
    click(&mut page, SWITCH).await;
    until_shown(&mut page, "off", false).await;
    until_config(&client, &large.id, false).await;
    page.go(&format!("{address}/t/{}", large.id)).await;
    page.sees("You said: hello").await;
    until_shown(&mut page, "off after a reload", false).await;

    // Less movement: no burst, the mark at once.
    page.eval("document.documentElement.dataset.motion = 'reduced'")
        .await;
    click(&mut page, ".control-model").await;
    click(&mut page, SWITCH).await;
    let shown = page
        .eval(&format!(
            "new Promise((done) => requestAnimationFrame(() => done({SHOWN})))"
        ))
        .await;
    assert_eq!(shown, json!([true, true, false]));

    // A model without it: no switch and no mark, whatever the thread asked for.
    page.go(&format!("{address}/t/{}", small.id)).await;
    page.sees("You said: hello").await;
    until_shown(&mut page, "no mark for this model", false).await;
    click(&mut page, ".control-model").await;
    page.until("the panel", "!!document.querySelector('.model-picker')")
        .await;
    let row = page.eval("!!document.querySelector('.ultra-row')").await;
    assert_eq!(row, false);
    page.check();
}
