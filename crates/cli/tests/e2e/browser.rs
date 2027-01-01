//! The web client in a real browser: from its own server, and through the real Connect server.

use crate::{
    harness::*,
    pages::{Site, offer_browser},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use rustycrew_proto::{rpc::*, *};

const MESSAGE: &str = ".composer [contenteditable=true]";

/// Signs in on the page that asks for it.
async fn sign_in(page: &mut Page, name: &str) {
    page.type_in("input[autocomplete=username]", name).await;
    page.type_in("input[autocomplete=current-password]", PASSWORD)
        .await;
    page.press("Sign in").await;
}

/// Links the machine of a world from the page that its link opens, with this browser let in.
async fn add(page: &mut Page, world: &World, connect: &Connect) -> Exit {
    let linking = Linking::start(world, connect).await;
    let link = linking.link();
    page.go(&link).await;
    if page.eval("!!localStorage.getItem('signed')").await != true {
        sign_in(page, "ada").await;
        page.eval("localStorage.setItem('signed', '1')").await;
    }
    page.sees("The machine then also lets this browser in.")
        .await;
    page.picture_everywhere("add").await;
    page.press("Add machine").await;
    let question = linking.question().await;
    let asked = format!("asked by {} on", Chrome::NAME);
    assert!(question.contains(&asked), "{question}");
    let done = linking.answer("y").await;
    page.sees("this browser is approved on it").await;
    page.picture("added").await;
    page.press("See my machines").await;
    done
}

/// Nothing is wider than the phone.
async fn fits(page: &mut Page) {
    let width = page.eval("document.documentElement.scrollWidth").await;
    assert_eq!(width, 390, "{}", page.text().await);
}

#[tokio::test]
async fn a_stranger_signs_up_from_a_phone_adds_a_machine_and_leaves() {
    let (Some(at_desk), Some(phone)) = (Chrome::start().await, Chrome::start().await) else {
        return;
    };
    let world = World::new();
    let connect = Connect::start().await;
    let ada = connect.owner("ada").await;
    let (_server, client) = world.start().await;
    world.add_project(&client).await;

    // The owner says who runs the server, then opens it.
    let mut desk = at_desk.open(&connect.url()).await;
    sign_in(&mut desk, "ada").await;
    desk.loses("Sign in to reach your machines.").await;
    desk.go(&format!("{}/settings", connect.url())).await;
    desk.sees("This server sees you as 127.0.0.1").await;
    desk.press("Anyone").await;
    desk.sees("Fill in the publisher and the contact").await;
    let form = "form.legal-form label:nth-of-type";
    desk.type_in(&format!("{form}(1) textarea"), "Example Org")
        .await;
    desk.type_in(&format!("{form}(2) input"), "admin@example.com")
        .await;
    desk.type_in(&format!("{form}(4) input"), "30").await;
    desk.press("Save notice").await;
    desk.sees("Saved").await;
    desk.press("Anyone").await;
    let is_open = "fetch('/api/public').then((r) => r.json()).then((p) => p.sign_up)";
    desk.until("an open server", is_open).await;
    desk.picture_everywhere("owner").await;

    // A phone that knows nothing follows the code of a new machine.
    let mut page = phone.open("about:blank").await;
    page.as_phone(true).await;
    let linking = Linking::start(&world, &connect).await;
    page.go(&linking.link()).await;
    page.sees("Create an account to add your computer.").await;
    page.picture("phone-sign-up").await;
    fits(&mut page).await;
    page.type_in("input[autocomplete=username]", "bob").await;
    page.type_in("input[autocomplete=new-password]", PASSWORD)
        .await;
    page.press("Create account").await;
    page.sees("The machine then also lets this browser in.")
        .await;
    page.picture("phone-add").await;
    fits(&mut page).await;
    page.press("Add machine").await;
    linking.question().await;
    let _done = linking.answer("y").await;
    page.sees("this browser is approved on it").await;
    page.picture("phone-added").await;
    fits(&mut page).await;
    page.press("Open ").await;
    page.sees("shop").await;
    assert!(page.path().await.starts_with("/m/"));
    page.picture("phone-opened").await;

    // The legal pages, loaded on their own.
    for (path, shown, picture) in [
        ("mentions-legales", "Example Org", "phone-notice"),
        ("confidentialite", "Cookies", "phone-privacy"),
        ("conditions", "admin@example.com", "phone-terms"),
    ] {
        page.go(&format!("{}/{path}", connect.url())).await;
        page.sees(shown).await;
        page.picture(picture).await;
        fits(&mut page).await;
    }

    // Bob leaves, and all of it goes.
    page.go(&format!("{}/settings", connect.url())).await;
    page.press("Delete my account").await;
    let password = "dialog input[type=password]";
    page.type_in(password, "not the password").await;
    page.press("Delete account").await;
    page.sees("The password is wrong.").await;
    page.picture("phone-delete").await;
    fits(&mut page).await;
    page.eval("document.querySelector('dialog input').select()")
        .await;
    page.type_in(password, PASSWORD).await;
    page.press("Delete account").await;
    page.sees("Sign in to reach your machines.").await;
    let left: serde_json::Value = ada.send("GET /api/overview", None).await.json();
    assert_eq!(
        (&left["accounts"], &left["machines"]),
        (&1.into(), &0.into())
    );

    desk.as_phone(true).await;
    desk.go(&format!("{}/settings", connect.url())).await;
    desk.sees("This server sees you as").await;
    desk.picture("phone-owner").await;
    fits(&mut desk).await;
    desk.check();
    page.check();
}

async fn browser_rule(world: &World, rule: &str) {
    let set = run(world, &["connect", "browsers", rule]).await;
    assert!(set.status.success(), "{set:?}");
}

/// The device that the page is, as the machine lists it.
async fn this_browser(client: &Client) -> Device {
    let devices = client.call(DevicesList {}).await;
    let mut found = devices
        .into_iter()
        .filter(|device| device.client == ClientKind::ConnectBrowser);
    let device = found.next().expect("the browser is a device");
    assert!(found.next().is_none(), "it is there once");
    device
}

/// Opens the panel of terminals, which starts a shell when the thread has none, and has it count.
///
/// The page is the one that starts it. It would hear later about one started here, and start
/// another in the meantime, which then gets the keys.
async fn count_in_shell(
    page: &mut Page,
    client: &Client,
    thread: &Thread,
    line: &str,
    picture: &str,
) {
    page.eval("dispatchEvent(new KeyboardEvent('keydown', {key: 'j', code: 'KeyJ', ctrlKey: true, bubbles: true}))")
        .await;
    let id = client
        .until("the shell to start", |state| {
            let mut all = state.hello.terminals.iter();
            let own = all.find(|terminal| terminal.thread_id.as_ref() == Some(&thread.id));
            own.map(|terminal| terminal.id.clone())
        })
        .await;
    client.call(TerminalAttach { id: id.clone() }).await;
    page.type_in(".terminal-keyboard", line).await;
    page.enter().await;
    client
        .until("the shell to answer", |state| {
            let text = state.terminal_text(&id);
            text.contains("42-through").then_some(())
        })
        .await;
    page.picture(picture).await;
}

#[tokio::test]
async fn a_link_pairs_a_browser_that_talks_to_an_agent_and_to_a_shell() {
    let Some(chrome) = Chrome::start().await else {
        return;
    };
    let world = World::new();
    let (_server, client) = world.start().await;
    let project = world.add_project(&client).await;
    // The shell that a user gets who never chose one.
    let seen = client.read(|state| state.hello.settings.clone());
    let mut settings = seen.clone();
    settings.shell = String::new();
    let changes = SettingsPatch::between(&seen, &settings).unwrap();
    client.call(SettingsSave { changes }).await;

    let pairing = run(&world, &["pair"]).await;
    let link = pairing.stdout.lines().next().unwrap().to_owned();
    let mut page = chrome.open(&link).await;
    page.sees("shop").await;
    assert_eq!(page.path().await, "/", "no code stays in the address");
    page.picture("direct").await;

    let thread = client
        .call(ThreadCreate {
            message: Some(message("hello")),
            ..thread_in(&project, ACP, PermissionMode::FullAccess)
        })
        .await;
    client.follow(&thread.id).await;
    client.turn_end(&thread.id, 1).await;
    page.press("hello").await;
    page.sees("You said: hello").await;
    page.type_in(MESSAGE, "edit notes.md").await;
    page.press("Submit message").await;
    let turn = client.turn_end(&thread.id, 2).await;
    assert_eq!(turn.status, TurnStatus::Completed, "{turn:?}");
    page.press("1 file").await;
    page.press("Expand notes.md").await;
    page.sees("Écrit par the fake agent.").await;
    page.picture("direct-diff").await;

    // PowerShell counts in its own way.
    let count = match cfg!(windows) {
        true => "echo \"$(40 + 2)-through\"",
        false => "echo $((40 + 2))-through",
    };
    count_in_shell(&mut page, &client, &thread, count, "direct-terminal").await;
    page.check();
}

/// The notes are counted: nobody listens to the tests.
#[tokio::test]
async fn a_thread_that_ends_or_asks_rings() {
    let Some(chrome) = Chrome::start().await else {
        return;
    };
    let world = World::new();
    let (_server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let thread = client
        .call(ThreadCreate {
            message: Some(message("hello")),
            ..thread_in(&project, CLAUDE, PermissionMode::FullAccess)
        })
        .await;
    client.follow(&thread.id).await;
    client.turn_end(&thread.id, 1).await;
    // One more, for later, when the sounds are off.
    let other = client
        .call(thread_in(&project, CLAUDE, PermissionMode::FullAccess))
        .await;
    client.follow(&other.id).await;
    let pairing = run(&world, &["pair"]).await;
    let mut page = chrome.open(pairing.stdout.lines().next().unwrap()).await;
    page.sees("shop").await;
    page.eval(
        "window.rung = []; const make = BaseAudioContext.prototype.createOscillator; \
         BaseAudioContext.prototype.createOscillator = function () { \
         const tone = make.call(this); rung.push(tone); return tone }",
    )
    .await;
    let rung = |notes: &str| format!("rung.map((tone) => tone.type).join() === '{notes}'");

    page.press("hello").await;
    page.sees("You said: hello").await;
    page.type_in(MESSAGE, "and again").await;
    page.enter().await;
    client.turn_end(&thread.id, 2).await;
    page.until("the sound of a finished turn", &rung("sine,sine"))
        .await;
    page.type_in(MESSAGE, "ask").await;
    page.enter().await;
    let both = "sine,sine,triangle,triangle";
    page.until("the sound of a question", &rung(both)).await;

    // The settings try each sound, and turn them off.
    page.eval("history.pushState(null, '', '/settings/general'); dispatchEvent(new PopStateEvent('popstate'))")
        .await;
    page.press("Finished").await;
    let tried = format!("{both},sine,sine");
    page.until("the sound that was tried", &rung(&tried)).await;
    page.picture_everywhere("sounds").await;
    let off = "(() => { const box = document.querySelector('#notify-sound input'); box.click(); return !box.checked })()";
    assert_eq!(page.eval(off).await, true);
    // Long enough for the last sound not to be what keeps the next one quiet.
    tokio::time::sleep(std::time::Duration::from_millis(3500)).await;
    client
        .call(MessageSend {
            thread_id: other.id.clone(),
            client_key: "quiet".into(),
            message: message("hello"),
            delivery: Delivery::Queue,
        })
        .await;
    client.turn_end(&other.id, 1).await;
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert_eq!(page.eval(&rung(&tried)).await, true, "turned off");
    page.check();
}

#[tokio::test]
async fn a_machine_opens_through_connect_and_does_everything() {
    let Some(chrome) = Chrome::start().await else {
        return;
    };
    let world = World::new();
    let connect = Connect::start().await;
    let _owner = connect.owner("ada").await;
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let mut page = chrome.open("about:blank").await;
    add(&mut page, &world, &connect).await;
    assert_eq!(page.path().await, "/", "no code stays in the address");
    page.picture_everywhere("machines").await;

    // The whole app, at the address of the machine.
    page.press("Open").await;
    page.sees("shop").await;
    let base = page.path().await;
    assert!(base.starts_with("/m/"), "{base}");
    page.picture_everywhere("opened").await;

    // A conversation with a file, which goes out and comes back through the circuit.
    let thread = client
        .call(ThreadCreate {
            message: Some(message("hello")),
            ..thread_in(&project, ACP, PermissionMode::FullAccess)
        })
        .await;
    client.follow(&thread.id).await;
    client.turn_end(&thread.id, 1).await;
    page.go(&format!("{}{base}t/{}", connect.url(), thread.id))
        .await;
    page.sees("hello").await;
    let picture = chrome.folder().join("large.png");
    std::fs::write(&picture, noise(&mut page).await).unwrap();
    page.choose(".composer input[type=file]", &picture).await;
    page.type_in(MESSAGE, "edit notes.md").await;
    let waiting = "document.querySelector('.composer img')?.naturalWidth === 800";
    page.until("the picture in the message", waiting).await;
    page.press("Submit message").await;
    let turn = client.turn_end(&thread.id, 2).await;
    assert_eq!(turn.status, TurnStatus::Completed, "{turn:?}");
    let shown =
        "[...document.images].some((i) => i.src.startsWith('blob:') && i.naturalWidth === 800)";
    page.until("the picture", shown).await;
    page.picture_everywhere("conversation").await;

    // What the turn changed.
    page.press("1 file").await;
    page.press("Expand notes.md").await;
    let lines = "document.querySelector('[aria-label=\"Lines of notes.md\"]')?.innerText.includes('Écrit par the fake agent.')";
    page.until("the change", lines).await;
    page.picture("diff").await;

    // A picture of the workspace, which this way is loaded whole.
    std::fs::copy(&picture, world.project().join("large.png")).unwrap();
    page.type_in(MESSAGE, "see `large.png`").await;
    page.press("Submit message").await;
    client.turn_end(&thread.id, 3).await;
    page.press("large.png").await;
    let whole = "(() => { const i = document.querySelector('.files-media img'); \
         return !!i && i.src.startsWith('blob:') && i.naturalWidth === 800 })()";
    page.until("the picture of the workspace", whole).await;

    // A shell.
    let count = "echo $((40 + 2))-through";
    count_in_shell(&mut page, &client, &thread, count, "terminal").await;

    // The machine stops. The page says so, and goes on by itself.
    server.kill().await;
    page.sees("is offline").await;
    page.picture("offline").await;
    let server = Server::start(&world).await;
    page.loses("is offline").await;
    page.loses("Not connected").await;
    let client = server.pair(&world, false).await;
    client.follow(&thread.id).await;
    page.type_in(MESSAGE, "and again").await;
    page.press("Submit message").await;
    page.sees("You said: and again").await;
    client.turn_end(&thread.id, 4).await;
    page.check();
}

#[tokio::test]
async fn a_browser_is_revoked_kept_out_and_let_in_again() {
    let Some(chrome) = Chrome::start().await else {
        return;
    };
    let world = World::new();
    let connect = Connect::start().await;
    let ada = connect.owner("ada").await;
    let (server, client) = world.start().await;
    world.add_project(&client).await;
    let mut page = chrome.open("about:blank").await;
    add(&mut page, &world, &connect).await;
    let id = ada.machines().await[0].id.clone();
    let address = format!("{}/m/{id}/", connect.url());
    page.go(&address).await;
    page.sees("shop").await;

    // Revoked on the machine: the page closes at once, and a code opens it again.
    let device = this_browser(&client).await;
    client.call(DeviceRevoke { id: device.id }).await;
    page.sees("This browser is no longer approved on").await;
    page.loses("shop").await;
    page.picture_everywhere("revoked").await;
    page.type_in("form input", "7K2M-9QXD").await;
    page.press("Continue").await;
    page.sees("It has 12 letters and digits.").await;
    page.eval("document.querySelector('form input').select()")
        .await;
    page.type_in("form input", "7K2M-9QXD-0HTR").await;
    page.press("Continue").await;
    page.sees("The code is wrong, already used or expired.")
        .await;
    let code = server.code(&world, false).await;
    page.eval("document.querySelector('form input').select()")
        .await;
    page.type_in("form input", &code).await;
    page.press("Continue").await;
    page.sees("shop").await;

    page.go(&format!("{address}settings/access")).await;
    page.until("the rule for browsers", "(() => { const e = document.querySelector('[aria-label=\"Browsers through Connect\"]'); e?.scrollIntoView({block: 'center'}); return !!e })()").await;
    page.picture_everywhere("access").await;
    page.go(&address).await;
    page.sees("shop").await;

    // The rule of the machine for all browsers that come this way.
    browser_rule(&world, "off").await;
    page.sees("is closed to browsers through Connect").await;
    page.picture("closed").await;
    browser_rule(&world, "watch").await;
    page.press("Try again").await;
    page.sees("shop").await;
    page.until("a page that only watches", "!named('New thread')")
        .await;
    page.picture("watching").await;
    browser_rule(&world, "full").await;
    page.until("full access again", "!!named('New thread')")
        .await;

    // The link of `rustycrew pair` for this way in works in a browser that knows nothing.
    let from = ["pair", "--address", &connect.url()];
    let pairing = run(&world, &from).await;
    let link = pairing.stdout.lines().next().unwrap().to_owned();
    assert!(link.starts_with(&address), "{pairing:?}");
    let Some(other) = Chrome::start().await else {
        return;
    };
    let mut other = other.open(&link).await;
    sign_in(&mut other, "ada").await;
    other.sees("shop").await;
    assert_eq!(other.path().await, format!("/m/{id}/"));

    // Signed out on another browser: this page asks for the password, then goes on.
    let sessions: Vec<serde_json::Value> = ada.send("GET /api/sessions", None).await.json();
    for session in sessions
        .iter()
        .filter(|session| session["current"] == false)
    {
        let end = format!("DELETE /api/sessions/{}", session["id"]);
        assert_eq!(ada.send(&end, None).await.status, 204);
    }
    page.sees("Password").await;
    sign_in(&mut page, "ada").await;
    page.sees("shop").await;
    page.check();
}

#[tokio::test]
async fn the_switcher_leads_from_one_machine_to_the_other() {
    let Some(chrome) = Chrome::start().await else {
        return;
    };
    let (first, second) = (World::new(), World::new());
    let connect = Connect::start().await;
    let ada = connect.owner("ada").await;
    let ((one, old), (_two, new)) = (first.start().await, second.start().await);
    let project = first.add_project(&old).await;
    second.add_project(&new).await;
    old.call(ThreadCreate {
        message: Some(message("count the apples")),
        ..thread_in(&project, CLAUDE, PermissionMode::FullAccess)
    })
    .await;
    let mut page = chrome.open("about:blank").await;
    add(&mut page, &first, &connect).await;
    add(&mut page, &second, &connect).await;
    // Both have the name of this computer, so the second one is "(2)".
    let machines = ada.machines().await;
    let newest = machines.iter().max_by_key(|machine| machine.added_at);
    let newest = newest.unwrap().id.clone();
    let oldest = machines.iter().find(|machine| machine.id != newest);
    let oldest = oldest.unwrap().id.clone();
    page.go(&format!("{}/m/{oldest}/", connect.url())).await;
    page.press("Machine: ").await;
    page.sees("All machines").await;
    page.picture("switcher").await;
    let name = &machines[0].name;
    page.press(&format!("{name} (2)")).await;
    let there = format!("location.pathname === '/m/{newest}/'");
    page.until("the address of the other machine", &there).await;
    page.sees("shop").await;

    // A draft belongs to its machine.
    page.type_in(MESSAGE, "only here").await;
    let kept =
        "Object.keys(localStorage).some((k) => k.startsWith('machine/') && k.includes('draft'))";
    page.until("the draft to be kept", kept).await;

    // The threads of both are in one list, which a search covers too.
    let all = "(() => { const all = document.querySelectorAll('.fleet-scope input')[1]; all?.click(); return !!all })()";
    page.until("the choice of all machines", all).await;
    page.sees("count the apples").await;
    page.picture_everywhere("fleet").await;
    page.type_in("input[aria-label='Search threads']", "apples")
        .await;
    page.sees("On other machines").await;
    // What is remembered of the other machine, for when it is away.
    let kept = "Object.entries(localStorage).some(([k, v]) => k.endsWith('/fleet.threads') && v.includes('count the apples'))";
    page.until("the threads to be remembered", kept).await;

    // One that is off from the start says so before anything else.
    one.kill().await;
    ada.sees("it offline", |machines| {
        machines.iter().any(|machine| !machine.online)
    })
    .await;
    page.go(&format!("{}/m/{newest}/", connect.url())).await;
    page.sees("Offline since").await;
    page.sees("count the apples").await;
    page.picture_everywhere("fleet-off").await;
    page.go(&format!("{}/m/{oldest}/", connect.url())).await;
    page.sees("is offline").await;
    page.sees("Last seen").await;
    page.picture_everywhere("off").await;
    page.press("All machines").await;
    page.sees("Online").await;
    page.go(&format!("{}/m/nothing/", connect.url())).await;
    page.sees("That machine is not in your list").await;

    // Leaving nothing behind.
    page.go(&format!("{}/settings", connect.url())).await;
    page.picture_everywhere("account").await;
    page.press("Sign out and forget").await;
    page.sees("Each machine then has to approve it again.")
        .await;
    page.eval("[...document.querySelectorAll('dialog button')].find((b) => b.innerText === 'Sign out and forget').click()")
        .await;
    page.until(
        "the sign-in page",
        "!!document.querySelector('input[autocomplete=username]')",
    )
    .await;
    let left = "Object.keys(localStorage).filter((k) => k.startsWith('machine/')).length";
    assert_eq!(page.eval(left).await, 0);
    sign_in(&mut page, "ada").await;
    page.sees("Online").await;
    page.go(&format!("{}/m/{newest}/", connect.url())).await;
    page.sees("This browser is not approved on").await;
    page.picture_everywhere("pairing").await;
    page.check();
}

/// The agent answers this many times as fast as a real one, which has some words each fifth of a
/// second.
async fn answer_at(client: &Client, times: &str) {
    let seen = client.read(|state| state.hello.settings.clone());
    let mut settings = seen.clone();
    for agent in settings.agents.values_mut() {
        let speed = agent.env.get_mut("RUSTYCREW_FAKE_SPEED").unwrap();
        *speed = times.into();
    }
    let changes = SettingsPatch::between(&seen, &settings).unwrap();
    client.call(SettingsSave { changes }).await;
}

/// How far the message that has `PART` in it is under the top of the conversation, for each frame
/// of the next seconds, in which the answer gets a second line:
/// `[milliseconds, pixels]`.
///
/// As drawn: the client puts the message back in place after the layout of a frame, when
/// `requestAnimationFrame` has run already. An `IntersectionObserver` looks after that.
const WATCH_SENT: &str = "new Promise((done) => {
  const start = performance.now(), seen = [];
  const look = () => {
    const at = performance.now() - start;
    const view = document.querySelector('.timeline');
    const said = [...document.querySelectorAll('.timeline-column > [data-part]')]
      .find((row) => row.innerText.includes('PART'));
    if (said) {
      const drawn = new IntersectionObserver((both) => {
        drawn.disconnect();
        const top = (element) => both.find((one) => one.target === element).boundingClientRect.top;
        seen.push([Math.round(at), Math.round(top(said) - top(view))]);
      });
      drawn.observe(view);
      drawn.observe(said);
    }
    at < 4000 ? requestAnimationFrame(look) : setTimeout(done, 200, seen);
  };
  look();
})";

/// A browser busy drawing can date the start of an animation after the frame it is on. This one
/// always does, by a few frames: what flies must not show at its place meanwhile.
const LATE_START: &str = "{
  const animate = Element.prototype.animate;
  Element.prototype.animate = function (...of) {
    const animation = animate.apply(this, of);
    animation.startTime = document.timeline.currentTime + 50;
    return animation;
  };
}";

#[tokio::test]
async fn a_message_sent_in_a_long_conversation_stays_under_the_top() {
    let Some(chrome) = Chrome::start().await else {
        return;
    };
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    answer_at(&client, "1").await;
    let thread = client
        .call(ThreadCreate {
            message: Some(message("rows 60")),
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
    page.sees("Row 60").await;
    page.eval(LATE_START).await;

    // Each one leaves another conversation behind: rows, then free space, then cut answers.
    for turn in 2..=4 {
        let part = format!("part {turn}");
        page.type_in(MESSAGE, &format!("a long story, {part}"))
            .await;
        page.enter().await;
        let seen = page.eval(&WATCH_SENT.replace("PART", &part)).await;
        page.picture("sent").await;
        let seen: Vec<(i64, i64)> = serde_json::from_value(seen).unwrap();
        // It flies there. A busy browser starts that late, so what counts is that it arrives
        // and then stays.
        let there = |(_, top): &(i64, i64)| (top - 24).abs() <= 1;
        let landed = seen.iter().position(there);
        let landed = landed.unwrap_or_else(|| panic!("{part} never lands: {seen:?}"));
        let places = &seen[landed..];
        assert!(places.len() > 20, "{part}: {seen:?}");
        assert!(places.iter().all(there), "{part}: {seen:?}");
        let left = page.eval("!!named('Scroll to end')").await;
        assert_eq!(left, false, "the reader follows the answer");
        client
            .call(TurnInterrupt {
                thread_id: thread.id.clone(),
            })
            .await;
        client.turn_end(&thread.id, turn).await;
        page.until("the end of the turn", "!named('Stop generation')")
            .await;
    }
    page.check();
}

/// The start of a sound of half a second, in silence.
fn silence() -> Vec<u8> {
    let data = 4000_u32;
    let mut wav = [b"RIFF".as_slice(), &(36 + data).to_le_bytes(), b"WAVEfmt "].concat();
    // PCM, one channel, 8000 samples a second of one byte.
    for field in [16_u32, 0x0001_0001, 8000, 8000, 0x0008_0001] {
        wav.extend(field.to_le_bytes());
    }
    wav.extend(b"data");
    wav.extend(data.to_le_bytes());
    wav.resize(wav.len() + data as usize, 128);
    wav
}

const DOT: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

#[tokio::test]
async fn media_named_in_a_message_plays_in_the_panel() {
    let Some(chrome) = Chrome::start().await else {
        return;
    };
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let put = |name: &str, bytes: &[u8]| std::fs::write(world.project().join(name), bytes).unwrap();
    put("dot.png", &STANDARD.decode(DOT).unwrap());
    put("beep.wav", &silence());
    put("broken.mp4", b"\0\0\0\x18ftypisom\0\0\x02\0isommp41");
    let thread = client
        .call(ThreadCreate {
            message: Some(message("see `dot.png`, `beep.wav` and `broken.mp4`")),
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

    page.press("dot.png").await;
    let drawn = "document.querySelector('.files-image img')?.naturalWidth === 1";
    page.until("the picture", drawn).await;
    page.sees("1 × 1").await;
    page.picture_everywhere("media-picture").await;
    page.press("Enlarge image").await;
    let large = "document.querySelector('.files-enlarged')?.naturalWidth === 1";
    page.until("the picture, larger", large).await;
    escape(&mut page).await;

    page.press("beep.wav").await;
    let loaded = "document.querySelector('.files-audio')?.duration === 0.5";
    page.until("the sound", loaded).await;
    page.picture_everywhere("media-sound").await;

    page.press("broken.mp4").await;
    page.sees("may not be supported").await;
    page.picture_everywhere("media-unsupported").await;
    page.check();

    // A whole path pasted in the field, which held the home folder.
    page.go(&address).await;
    page.sees("shop").await;
    page.key("k", "KeyK", 75, true, false).await;
    // `~/` starts browsing; the rest is pasted after it.
    page.type_in(".palette-input", "~/").await;
    page.sees("..").await;
    page.type_in(".palette-input", "/srv/nowhere").await;
    let field = "document.querySelector('.palette-input').value";
    page.until("the path alone", &format!("{field} === '/srv/nowhere'"))
        .await;
}

async fn escape(page: &mut Page) {
    page.key("Escape", "Escape", 27, false, false).await;
}

/// The only page of the panel, once it is as wanted.
async fn until_page(client: &Client, what: &str, is_so: impl Fn(&BrowserTab) -> bool) {
    client
        .until(what, |state| {
            let tabs = &state.hello.browser_tabs;
            tabs.iter().any(&is_so).then_some(())
        })
        .await;
}

#[tokio::test]
async fn a_web_page_gets_its_keys_and_escape_there_leaves_the_agent_at_work() {
    let Some(chrome) = Chrome::start().await else {
        return;
    };
    let world = World::new();
    let (server, client) = world.start().await;
    if !offer_browser(&client).await {
        return;
    }
    let site = Site::start().await;
    let project = world.add_project(&client).await;
    answer_at(&client, "0.05").await;
    let thread = client
        .call(ThreadCreate {
            message: Some(message("a long story")),
            ..thread_in(&project, ACP, PermissionMode::FullAccess)
        })
        .await;
    client.follow(&thread.id).await;
    let code = server.code(&world, false).await;
    let address = format!("http://{}", server.address);
    let mut page = chrome.open(&format!("{address}/#pair={code}")).await;
    page.sees("shop").await;
    page.go(&format!("{address}/t/{}", thread.id)).await;
    page.until("the turn", "!!named('Stop generation')").await;
    page.key("b", "KeyB", 66, true, true).await;
    page.press("Add panel surface").await;
    page.press("Browser").await;
    page.type_in(".browser-address", &site.url("/keys")).await;
    page.enter().await;
    until_page(&client, "the page", |tab| tab.title == "Keys").await;
    let shown = "document.querySelector('.browser-picture img')?.naturalWidth > 0";
    page.until("its picture", shown).await;
    let focus = "(() => { const e = document.querySelector('.browser-keyboard'); e.focus(); return document.activeElement === e })()";
    page.until("the focus on the page", focus).await;

    // Ctrl+B is bold for the page, and the list of threads stays.
    page.key("b", "KeyB", 66, true, false).await;
    until_page(&client, "bold", |tab| tab.title == "bold").await;
    page.sees("shop").await;

    for (key, code, number) in [("w", "KeyW", 87), ("q", "KeyQ", 81)] {
        page.key(key, code, number, false, false).await;
        until_page(&client, "a question", |tab| tab.dialog.is_some()).await;
        page.until("it", "!!document.querySelector('.browser-question')")
            .await;
        page.picture_everywhere(&format!("question-{key}")).await;
        escape(&mut page).await;
        until_page(&client, "the answer", |tab| tab.dialog.is_none()).await;
        page.until("its end", "!document.querySelector('.browser-question')")
            .await;
    }
    until_page(&client, "no", |tab| tab.title == "no").await;

    page.press("Page options").await;
    page.press("Pick an element for the message").await;
    page.until("the picking", "!!document.querySelector('.browser-pick')")
        .await;
    page.until(
        "the end of the menu",
        "!document.querySelector('[role=menu]')",
    )
    .await;
    page.picture("picking").await;
    escape(&mut page).await;
    page.until("its end", "!document.querySelector('.browser-pick')")
        .await;

    page.until("the focus on the page", focus).await;
    escape(&mut page).await;
    until_page(&client, "the key", |tab| tab.title == "escaped").await;
    let turn = client.view(&thread.id).turns.pop().unwrap();
    assert_eq!(turn.status, TurnStatus::Running, "none was for the agent");

    // The way out, and the same key for the agent.
    page.key("i", "KeyI", 73, true, false).await;
    page.key("F6", "F6", 117, false, false).await;
    let left = "!document.activeElement.closest('.browser-picture')";
    page.until("the focus elsewhere", left).await;
    page.type_in(MESSAGE, "").await;
    escape(&mut page).await;
    let turn = client.turn_end(&thread.id, 1).await;
    assert_eq!(turn.status, TurnStatus::Interrupted, "{turn:?}");
    page.check();
}

#[tokio::test]
async fn a_web_page_in_the_size_of_a_phone_is_pressed_where_it_shows() {
    let Some(chrome) = Chrome::start().await else {
        return;
    };
    let world = World::new();
    let (server, client) = world.start().await;
    if !offer_browser(&client).await {
        return;
    }
    let site = Site::start().await;
    let project = world.add_project(&client).await;
    let new = thread_in(&project, ACP, PermissionMode::FullAccess);
    let thread = client.call(new).await;
    let code = server.code(&world, false).await;
    let address = format!("http://{}", server.address);
    let mut page = chrome.open(&format!("{address}/#pair={code}")).await;
    page.sees("shop").await;
    page.go(&format!("{address}/t/{}", thread.id)).await;
    page.until("the thread", "!!named('Submit message')").await;
    page.key("b", "KeyB", 66, true, true).await;
    page.press("Add panel surface").await;
    page.press("Browser").await;
    // The name of a person in front of the host, which could pass for the site.
    let url = site.url("/").replacen("//", "//google.com@", 1);
    page.type_in(".browser-address", &url).await;
    page.enter().await;
    until_page(&client, "the page", |tab| tab.title == "Shop").await;
    let host = url.rsplit_once('@').unwrap().1.trim_end_matches('/');
    let shown = format!("document.querySelector('.browser-address').value === '{host}'");
    page.until("only the host", &shown).await;

    let id = client.read(|state| state.hello.browser_tabs[0].id.clone());
    let look = BrowserLook {
        viewport: Some(Viewport::Phone),
        ..BrowserLook::default()
    };
    client.call(BrowserLookSet { id, look }).await;
    // The page says nothing about phones, so it is laid out 980 pixels wide, as on a real one.
    let place = page
        .until(
            "the size of a phone",
            "(() => {
                const picture = document.querySelector('.browser-picture');
                const drawn = picture.querySelector('img');
                const box = picture.getBoundingClientRect();
                return drawn.naturalHeight > drawn.naturalWidth * 2
                    && Math.abs(box.width / box.height - 390 / 844) < 0.01
                    && [box.left, box.top, box.width];
            })()",
        )
        .await;
    let [left, top, width]: [f64; 3] = serde_json::from_value(place).unwrap();
    let scale = width / 980.0;
    page.click(left + 100.0 * scale, top + 60.0 * scale).await;
    until_page(&client, "the button", |tab| tab.title == "Hello").await;
    page.picture_everywhere("as-phone").await;

    let long = format!("accounts.google.com.{}.localhost", "x".repeat(50));
    let long = site.url("/").replacen("127.0.0.1", &long, 1);
    page.type_in(".browser-address", "").await;
    page.eval("document.querySelector('.browser-address').select()")
        .await;
    page.type_in(".browser-address", &long).await;
    page.enter().await;
    page.until(
        "the end of the host",
        "/^…x+\\.localhost:\\d+$/.test(document.querySelector('.browser-address').value)",
    )
    .await;
    let end = "(() => {
        const field = document.querySelector('.browser-address');
        return field.value.startsWith('…x') && field.scrollWidth <= field.clientWidth;
    })()";
    page.until("room for it", end).await;
    page.as_phone(true).await;
    page.until("room for it on a phone", end).await;
    page.as_phone(false).await;
    page.picture_everywhere("long-host").await;
    page.check();
}

/// A picture of 800 x 600 that no compression makes small: more than a circuit may have in
/// flight.
async fn noise(page: &mut Page) -> Vec<u8> {
    let made = page
        .eval(
            "(() => {
                const canvas = new OffscreenCanvas(800, 600);
                const context = canvas.getContext('2d');
                const image = context.createImageData(800, 600);
                for (let i = 0; i < image.data.length; i++) image.data[i] = i % 4 == 3 ? 255 : Math.random() * 256;
                context.putImageData(image, 0, 0);
                return canvas.convertToBlob().then((blob) => blob.arrayBuffer()).then((bytes) => new Uint8Array(bytes).toBase64());
            })()",
        )
        .await;
    let bytes = STANDARD.decode(made.as_str().unwrap()).unwrap();
    assert!(bytes.len() > 1_000_000);
    bytes
}

/// The labels of the threads in the sidebar, read as one text.
const LABELS: &str =
    "[...document.querySelectorAll('.status-label')].map(e => e.textContent).join(' ')";

/// Lets the scripted Claude take its time, so that a person could watch it.
async fn slow_claude(client: &Client) {
    let seen = client.read(|state| state.hello.settings.clone());
    let mut settings = seen.clone();
    let agent = settings.agents.get_mut(&CLAUDE.into()).unwrap();
    let speed = ("RUSTYCREW_FAKE_SPEED".to_owned(), "0.2".to_owned());
    agent.env.extend([speed]);
    let changes = SettingsPatch::between(&seen, &settings).unwrap();
    client.call(SettingsSave { changes }).await;
}

#[tokio::test]
async fn a_thread_reads_as_working_while_its_background_agent_does() {
    let Some(chrome) = Chrome::start().await else {
        return;
    };
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    slow_claude(&client).await;
    let pairing = run(&world, &["pair"]).await;
    let link = pairing.stdout.lines().next().unwrap().to_owned();
    let mut page = chrome.open(&link).await;
    page.sees("shop").await;

    let started = |message_of: &str| ThreadCreate {
        message: Some(message(message_of)),
        ..thread_in(&project, CLAUDE, PermissionMode::FullAccess)
    };
    let thread = client.call(started("bgagent")).await;
    client.follow(&thread.id).await;
    client.turn_end(&thread.id, 1).await;
    // The turn is over, the work is not. The shelf of working threads starts closed.
    let shelf = "document.querySelector('[aria-label=\"Working threads\"] button')";
    page.until(
        "the working shelf",
        &format!("(() => {{ const b = {shelf}; if (!b) return false; b.click(); return true }})()"),
    )
    .await;
    let working = format!("{LABELS}.includes('Working') && !{LABELS}.includes('Done')");
    page.until("a working thread", &working).await;
    page.picture_everywhere("background-list").await;
    page.press("bgagent").await;
    page.sees("Running").await;
    // Gears that appeared one after the other step in the same picture: see `keep_in_step`.
    // On a slow machine the agent is done by now and none turns.
    page.until(
        "the gears on one beat",
        "document.getAnimations().filter((one) => one.animationName === 'spin')\
         .every((one) => one.startTime === 0)",
    )
    .await;
    page.type_in(MESSAGE, "status").await;
    page.picture_everywhere("background-thread").await;
    page.go(&format!("http://{}/", server.address)).await;
    let done = format!("{LABELS}.includes('Done') && !{LABELS}.includes('Working')");
    page.until("a thread that is done", &done).await;
    page.picture_everywhere("background-done").await;

    // A server left running: Stop ends it, and nothing is called done.
    let thread = client.call(started("devserver")).await;
    client.follow(&thread.id).await;
    client.turn_end(&thread.id, 1).await;
    page.press("devserver").await;
    page.picture_everywhere("background-server").await;
    page.press("Stop").await;
    page.loses("npm run dev running").await;
    page.until(
        "nothing left running",
        "!document.querySelector('.now-line')",
    )
    .await;
    page.picture_everywhere("background-stopped").await;
    page.check();
}

/// Where the conversation stands once it has stopped moving: `[from its start, from its end]`.
const RESTED: &str = "new Promise((done) => {
  const view = document.querySelector('.timeline');
  let last = view.scrollTop, same = 0;
  const look = () => {
    same = view.scrollTop === last ? same + 1 : 0;
    last = view.scrollTop;
    same < 20 ? requestAnimationFrame(look)
      : done([last, view.scrollHeight - view.clientHeight - last]);
  };
  requestAnimationFrame(look);
})";

async fn rested(page: &mut Page) -> (f64, f64) {
    let at = page.eval(RESTED).await;
    (at[0].as_f64().unwrap(), at[1].as_f64().unwrap())
}

#[tokio::test]
async fn the_wheel_goes_up_past_a_folded_message() {
    let Some(chrome) = Chrome::start().await else {
        return;
    };
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    // Tall enough to be folded, and far enough from the end not to be drawn there.
    let long = "une longue ligne\n".repeat(60);
    let thread = client
        .call(ThreadCreate {
            message: Some(message(&long)),
            ..thread_in(&project, ACP, PermissionMode::FullAccess)
        })
        .await;
    let id = &thread.id;
    client.follow(id).await;
    client.turn_end(id, 1).await;
    for turn in 2..=4 {
        client
            .call(MessageSend {
                thread_id: id.clone(),
                client_key: turn.to_string(),
                message: message(&"encore une ligne\n".repeat(20)),
                delivery: Delivery::Queue,
            })
            .await;
        client.turn_end(id, turn).await;
    }

    let code = server.code(&world, false).await;
    let address = format!("http://{}", server.address);
    let mut page = chrome.open(&format!("{address}/#pair={code}")).await;
    page.sees("shop").await;
    page.go(&format!("{address}/t/{id}")).await;
    page.until(
        "the end of the conversation",
        "(() => { const v = document.querySelector('.timeline'); return !!v && v.scrollTop > 1000 && v.scrollHeight - v.clientHeight - v.scrollTop < 2 })()",
    )
    .await;

    // Counted from the end, which what is drawn above does not move.
    let (mut top, mut left) = rested(&mut page).await;
    while top > 0.0 {
        page.wheel(700.0, 450.0, -240.0).await;
        let now = rested(&mut page).await;
        assert!(
            now.1 > left,
            "a turn of the wheel went from {left} to {} of the end",
            now.1
        );
        (top, left) = now;
    }

    // And by the smallest steps, as a touchpad does, under a message that was just sent and
    // has free space under it.
    page.type_in(MESSAGE, "hang").await;
    page.enter().await;
    page.until("the turn to run", "!!named('Stop generation')")
        .await;
    let (start, _) = rested(&mut page).await;
    for _ in 0..30 {
        page.wheel(700.0, 450.0, -1.0).await;
        rested(&mut page).await;
    }
    let (end, _) = rested(&mut page).await;
    assert!(
        start - end >= 25.0,
        "30 small steps went from {start} to {end}"
    );
    page.check();
}

#[tokio::test]
async fn a_thread_at_its_usage_limit_says_when_it_resumes() {
    let Some(chrome) = Chrome::start().await else {
        return;
    };
    let world = World::new();
    let (_server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let pairing = run(&world, &["pair"]).await;
    let link = pairing.stdout.lines().next().unwrap().to_owned();
    let mut page = chrome.open(&link).await;
    page.sees("shop").await;
    let thread = client
        .call(ThreadCreate {
            message: Some(message("limit")),
            ..thread_in(&project, CLAUDE, PermissionMode::FullAccess)
        })
        .await;
    client.follow(&thread.id).await;
    client.turn_end(&thread.id, 1).await;
    page.press("limit").await;
    page.sees("Resumes at").await;
    page.picture_everywhere("limit").await;

    page.as_phone(true).await;
    page.press("Resume now").await;
    client.turn_end(&thread.id, 2).await;
    page.loses("Resumes at").await;
    page.picture("limit-resumed").await;
    page.check();
}

/// How far the end of the conversation is under the view, in every frame as it is drawn, from
/// the moment it shows: `[milliseconds, pixels]`. The client moves the view after the layout of
/// a frame, when `requestAnimationFrame` has run already: an `IntersectionObserver` looks after
/// that. After `GROW_AT` milliseconds, what is above the view gets `GROW` pixels taller, as a
/// picture or a block that is only now laid out does.
const WATCH_END: &str = "new Promise((done) => {
  const seen = [];
  let start, grown = false;
  const look = () => {
    const view = document.querySelector('.timeline');
    const column = view?.querySelector('.timeline-column');
    if (column?.querySelector('[data-part]')) {
      start ??= performance.now();
      const at = performance.now() - start;
      if (!grown && at > GROW_AT) {
        grown = true;
        const above = column.querySelector('[data-part]');
        above.style.paddingBottom = `${parseFloat(above.style.paddingBottom || 0) + GROW}px`;
      }
      const drawn = new IntersectionObserver((all) => {
        drawn.disconnect();
        seen.push([Math.round(at), Math.round(view.scrollHeight - view.clientHeight - view.scrollTop)]);
      });
      drawn.observe(view);
    }
    start === undefined || performance.now() - start < 1200
      ? requestAnimationFrame(look) : setTimeout(done, 200, seen);
  };
  look();
})";

/// Watches the view while something above grows by less than a screen, which is what used to
/// be scrolled through, and asks that no frame shows anything but the end.
async fn stays_at_the_end(page: &mut Page, what: &str) {
    let script = WATCH_END.replace("GROW_AT", "150").replace("GROW", "300");
    let seen = page.eval(&script).await;
    let seen: Vec<(i64, i64)> = serde_json::from_value(seen).unwrap();
    assert!(seen.len() > 10, "{what}: {seen:?}");
    assert!(
        seen.iter().all(|(_, left)| left.abs() <= 1),
        "{what}: {seen:?}"
    );
}

#[tokio::test]
async fn a_thread_opens_and_comes_back_at_its_very_end_and_a_reader_is_left_alone() {
    let Some(chrome) = Chrome::start().await else {
        return;
    };
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let thread = client
        .call(ThreadCreate {
            message: Some(message("markdown")),
            ..thread_in(&project, ACP, PermissionMode::FullAccess)
        })
        .await;
    let id = &thread.id;
    client.follow(id).await;
    client.turn_end(id, 1).await;
    for turn in 2..=4 {
        client
            .call(MessageSend {
                thread_id: id.clone(),
                client_key: turn.to_string(),
                message: message("markdown"),
                delivery: Delivery::Queue,
            })
            .await;
        client.turn_end(id, turn).await;
    }
    let code = server.code(&world, false).await;
    let address = format!("http://{}", server.address);
    let mut page = chrome.open(&format!("{address}/#pair={code}")).await;
    page.sees("shop").await;

    page.go(&format!("{address}/t/{id}")).await;
    page.until("the new page", "location.pathname.startsWith('/t/')")
        .await;
    stays_at_the_end(&mut page, "opened").await;

    // Long after it opened, then back from another window.
    tokio::time::sleep(std::time::Duration::from_secs(6)).await;
    page.eval("dispatchEvent(new Event('focus'))").await;
    stays_at_the_end(&mut page, "come back").await;

    // Someone who went up to read stays there, whatever grows and however often they leave.
    for _ in 0..3 {
        page.wheel(700.0, 450.0, -240.0).await;
        rested(&mut page).await;
    }
    let (_, left) = rested(&mut page).await;
    assert!(left > 200.0, "the wheel went up: {left}");
    page.eval("dispatchEvent(new Event('focus'))").await;
    let script = WATCH_END.replace("GROW_AT", "150").replace("GROW", "300");
    page.eval(&script).await;
    // Counted from the end, which what grows above does not move.
    let (_, now_left) = rested(&mut page).await;
    assert!((now_left - left).abs() <= 1.0, "{left} became {now_left}");
    page.check();
}
