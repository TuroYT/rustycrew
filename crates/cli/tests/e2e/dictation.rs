//! Dictation in a real browser, with a microphone that plays a tone and a stand-in for
//! OpenRouter. Nothing here reaches the internet.

use crate::harness::*;
use rustycrew_proto::{rpc::*, *};
use rustycrew_server::dictation::fake::FakeOpenRouter;
use serde_json::json;
use std::path::Path;

const MESSAGE: &str = ".composer [contenteditable=true]";
/// Line by line: `innerText` leaves out the lines of a tab that is not being drawn.
const WRITTEN: &str = "[...document.querySelector('.composer [contenteditable=true]').children]\
     .map((line) => line.textContent).join('\\n')";
const MIC: &str = "document.querySelector('.composer-mic button')";
const LISTENS: &str = "!!document.querySelector('.dictation-level')";

/// Two seconds of a tone and one and a half of silence, which the browser plays again and again.
fn speech(file: &Path) {
    const RATE: u32 = 48_000;
    let samples: Vec<u8> = (0..RATE * 7 / 2)
        .flat_map(|at| {
            let loud = if at < RATE * 2 { 9000.0 } else { 0.0 };
            let value = (f64::from(at) * 440.0 * std::f64::consts::TAU / f64::from(RATE)).sin();
            ((value * loud) as i16).to_le_bytes()
        })
        .collect();
    let bytes = samples.len() as u32;
    let mut wav = b"RIFF".to_vec();
    wav.extend((36 + bytes).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1u16, 1].iter().flat_map(|n| n.to_le_bytes()));
    wav.extend([RATE, RATE * 2].iter().flat_map(|n| n.to_le_bytes()));
    wav.extend([2u16, 16].iter().flat_map(|n| n.to_le_bytes()));
    wav.extend(b"data");
    wav.extend(bytes.to_le_bytes());
    wav.extend(samples);
    std::fs::write(file, wav).unwrap();
}

/// A browser whose microphone is that file, and is given when `allowed`.
async fn browser(file: &Path, allowed: bool) -> Option<Chrome> {
    speech(file);
    let mut switches = vec![
        "--use-fake-device-for-media-stream".to_owned(),
        format!("--use-file-for-fake-audio-capture={}", file.display()),
        "--host-resolver-rules=MAP insecure.test 127.0.0.1".to_owned(),
    ];
    if allowed {
        switches.push("--use-fake-ui-for-media-stream".to_owned());
    }
    Chrome::start_with(&switches).await
}

struct Scene {
    world: World,
    fake: FakeOpenRouter,
    server: Server,
    client: Client,
    chrome: Chrome,
    thread: Thread,
}

/// A server that dictates through the fake, with `key` saved unless it is empty, and a thread.
async fn scene(key: &str, allowed: bool) -> Option<Scene> {
    let sound = tempfile::tempdir().unwrap();
    let chrome = browser(&sound.path().join("speech.wav"), allowed).await?;
    // The browser reads the file when the page asks for the microphone.
    let _ = sound.keep();
    let world = World::new();
    let fake = FakeOpenRouter::start().await.unwrap();
    let port = fake.port.to_string();
    let options = ["--test-openrouter", &port, "--allow-host", "insecure.test"];
    let (server, client) = world.start_with(&options).await;
    let project = world.add_project(&client).await;
    if !key.is_empty() {
        client.call(DictationKeySave { key: key.into() }).await;
    }
    let thread = client
        .call(ThreadCreate {
            message: Some(message("hello")),
            ..thread_in(&project, ACP, PermissionMode::FullAccess)
        })
        .await;
    client.follow(&thread.id).await;
    client.turn_end(&thread.id, 1).await;
    Some(Scene {
        world,
        fake,
        server,
        client,
        chrome,
        thread,
    })
}

/// A page of a newly paired device, on the thread.
async fn open(scene: &Scene) -> Page {
    let pairing = run(&scene.world, &["pair"]).await;
    let link = pairing.stdout.lines().next().unwrap().to_owned();
    let mut page = scene.chrome.open(&link).await;
    page.sees("shop").await;
    page.press("hello").await;
    page.sees("You said: hello").await;
    page.until("the microphone button", &format!("!!{MIC}"))
        .await;
    page
}

async fn dictate(page: &mut Page) {
    page.eval(&format!("{MIC}.click()")).await;
}

async fn holds(page: &mut Page, words: &str) {
    let script = format!("{WRITTEN}.includes({})", json!(words));
    page.until(&format!("{words:?} in the field"), &script)
        .await;
}

async fn written(page: &mut Page) -> String {
    let text = page.eval(WRITTEN).await;
    text.as_str().unwrap_or_default().trim().to_owned()
}

async fn closed(fake: &FakeOpenRouter) {
    eventually("the live session to close", || {
        (fake.seen().open == 0).then_some(())
    })
    .await;
}

/// The times between frames while the page listens and a person types.
async fn frames(page: &mut Page) -> String {
    let script = "new Promise((done) => {
        const field = document.querySelector('.composer [contenteditable=true]');
        const times = [];
        let last = performance.now();
        const start = last;
        field.focus();
        const frame = (now) => {
            times.push(now - last);
            last = now;
            if (times.length % 6 === 0) document.execCommand('insertText', false, 'a ');
            if (now - start < 4000) return requestAnimationFrame(frame);
            times.sort((a, b) => a - b);
            const at = (share) => times[Math.floor((times.length - 1) * share)].toFixed(1);
            done(`${times.length} frames, median ${at(0.5)} ms, 95% ${at(0.95)} ms, worst ${at(1)} ms`);
        };
        requestAnimationFrame(frame);
    })";
    page.eval(script)
        .await
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[tokio::test]
async fn a_key_is_saved_and_a_message_is_spoken() {
    let Some(scene) = scene("", true).await else {
        return;
    };
    let mut page = open(&scene).await;
    dictate(&mut page).await;
    page.sees("Dictation needs a key of OpenRouter.").await;
    page.picture_everywhere("dictation-no-key").await;
    assert!(scene.fake.seen().paths.is_empty());

    page.press("Add a key").await;
    page.type_in("input[type=password]", "good-secret-word")
        .await;
    page.press("Save key").await;
    page.sees("A key is saved.").await;
    let source = "document.documentElement.outerHTML + [...document.querySelectorAll('input')].map((i) => i.value).join()";
    let source = page.eval(source).await;
    assert!(!source.as_str().unwrap().contains("good-secret-word"));
    assert!(scene.fake.seen().paths.is_empty(), "nothing is sent yet");
    page.press("Get the list").await;
    eventually("both lists", || {
        (scene.fake.seen().paths.len() == 2).then_some(())
    })
    .await;
    page.eval("document.getElementById('dictation-key').scrollIntoView()")
        .await;
    page.picture_everywhere("dictation-settings").await;

    let mut page = open(&scene).await;
    page.type_in(MESSAGE, "Please").await;
    dictate(&mut page).await;
    page.until("it listens", LISTENS).await;
    page.until(
        "the words as they come",
        "document.querySelector('.dictation-heard')?.innerText === 'hearing'",
    )
    .await;
    page.picture_everywhere("dictation-listening").await;
    holds(&mut page, "Please live 1.").await;
    eprintln!("while dictating and typing: {}", frames(&mut page).await);
    page.press("Done").await;
    page.until("the end", &format!("!{LISTENS}")).await;
    closed(&scene.fake).await;

    // Cancel takes back what was dictated, and Escape does the same.
    let before = written(&mut page).await;
    dictate(&mut page).await;
    holds(&mut page, "live 1. ").await;
    page.until(
        "more words",
        &format!("{WRITTEN}.trim().length > {}", before.chars().count()),
    )
    .await;
    page.eval(&format!(
        "document.querySelector({}).focus()",
        json!(MESSAGE)
    ))
    .await;
    page.key("Escape", "Escape", 27, false, false).await;
    page.until("the end", &format!("!{LISTENS}")).await;
    assert_eq!(written(&mut page).await, before);
    closed(&scene.fake).await;

    // Enter waits for the last words, then sends them with the message.
    dictate(&mut page).await;
    page.until(
        "the words as they come",
        "document.querySelector('.dictation-heard')?.innerText === 'hearing'",
    )
    .await;
    page.enter().await;
    page.until("the end", &format!("!{LISTENS}")).await;
    let turn = scene.client.turn_end(&scene.thread.id, 2).await;
    assert_eq!(turn.status, TurnStatus::Completed, "{turn:?}");
    page.until("an empty field", &format!("{WRITTEN}.trim() === ''"))
        .await;
    closed(&scene.fake).await;
    page.check();
}

#[tokio::test]
async fn without_a_live_model_the_words_come_after_pauses_and_only_one_dictates() {
    let Some(scene) = scene("no-live", true).await else {
        return;
    };
    let mut page = open(&scene).await;
    dictate(&mut page).await;
    page.sees("The live model does not answer. The words come after each pause.")
        .await;

    let mut other = open(&scene).await;
    dictate(&mut other).await;
    other
        .sees("is dictating. One dictation runs at a time.")
        .await;
    other.picture_everywhere("dictation-taken").await;

    holds(&mut page, "piece 1.").await;
    page.picture("dictation-pieces").await;
    // The connection goes, and the words stay.
    drop(scene.server);
    page.sees("The connection to the server was lost, so dictation stopped.")
        .await;
    assert!(written(&mut page).await.starts_with("piece 1."));
    let tracks = page.eval(LISTENS).await;
    assert_eq!(tracks, json!(false));
    page.check();
}

#[tokio::test]
async fn an_account_without_credit_is_told_so() {
    let Some(scene) = scene("no-credit", true).await else {
        return;
    };
    let mut page = open(&scene).await;
    dictate(&mut page).await;
    page.sees("The OpenRouter account has no credit left.")
        .await;
    page.picture_everywhere("dictation-no-credit").await;
    page.check();
}

#[tokio::test]
async fn a_refused_microphone_and_a_page_without_https_are_told_apart() {
    let Some(scene) = scene("good", false).await else {
        return;
    };
    let mut page = open(&scene).await;
    dictate(&mut page).await;
    page.sees("The microphone was refused.").await;
    page.picture_everywhere("dictation-refused").await;

    let pairing = run(&scene.world, &["pair"]).await;
    let link = pairing.stdout.lines().next().unwrap();
    let link = link.replace("127.0.0.1", "insecure.test");
    let mut page = scene.chrome.open(&link).await;
    page.sees("shop").await;
    page.press("hello").await;
    page.until("the microphone button", &format!("!!{MIC}"))
        .await;
    dictate(&mut page).await;
    page.sees("Browsers only give the microphone to a page on HTTPS")
        .await;
    assert!(scene.fake.seen().paths.is_empty());
    page.check();
}
