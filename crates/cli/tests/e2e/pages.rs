//! Pages of the browser panel, in the browser of this machine. Skipped where there is none.

use crate::harness::*;
use rustycrew_browser::find;
use rustycrew_platform::testing;
use rustycrew_proto::{rpc::*, *};
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

const SHOP: &str = "<!doctype html><meta charset=utf-8><title>Shop</title>\
    <style>body{margin:0}input,button,select{display:block;height:40px;width:300px}</style>\
    <input aria-label=Name id=i><button onclick=\"document.title='Hello '+i.value\">Greet</button>\
    <button onclick=\"document.title=confirm('Sure é?')?'yes':'no'\">Ask</button>\
    <select onchange=\"document.title=value\"><option>one<option>two</select>\
    <a href=/file.zip>Download</a><div style='height:4000px'></div>";

/// A small local site.
struct Site {
    address: SocketAddr,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Site {
    async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::<Mutex<Vec<String>>>::default();
        let seen = requests.clone();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let seen = seen.clone();
                tokio::spawn(async move {
                    let mut request = vec![0; 8192];
                    let read = stream.read(&mut request).await.unwrap_or(0);
                    let request = String::from_utf8_lossy(&request[..read]).into_owned();
                    let is_file = request.starts_with("GET /file.zip");
                    seen.lock().unwrap().push(request);
                    let (kind, body) = match is_file {
                        true => ("application/zip", "zip"),
                        false => ("text/html", SHOP),
                    };
                    let head = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: {kind}\r\nconnection: close\r\n\
                         content-length: {}\r\n\r\n",
                        body.len()
                    );
                    let _ = stream.write_all((head + body).as_bytes()).await;
                });
            }
        });
        Self { address, requests }
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }
}

/// Lets the server find the browser, or says that there is none to test with.
async fn offer_browser(client: &Client) -> bool {
    let forced = std::env::var_os("RUSTYCREW_BROWSER_TESTS").is_some();
    let path = match find::find(None) {
        Ok(found) => found.path.to_str().unwrap().to_owned(),
        Err(missing) => {
            assert!(!forced, "{missing}");
            eprintln!("skipped: {missing}");
            return false;
        }
    };
    let changes = serde_json::from_value(serde_json::json!({ "browser": { "path": path } }));
    client
        .call(SettingsSave {
            changes: changes.unwrap(),
        })
        .await;
    true
}

async fn thread(world: &World, client: &Client) -> Thread {
    let project = world.add_project(client).await;
    let new = thread_in(&project, ACP, PermissionMode::Supervised);
    client.call(new).await
}

async fn open(client: &Client, thread: &Thread, address: &str) -> BrowserTabId {
    let call = BrowserOpen {
        thread_id: thread.id.clone(),
        address: Some(address.to_owned()),
    };
    client.call(call).await.id
}

async fn watch(client: &Client, id: &BrowserTabId, width: u32, height: u32) {
    let call = BrowserWatch {
        id: id.clone(),
        width,
        height,
        scale: 1.0,
    };
    client.call(call).await;
}

async fn until_tab(
    client: &Client,
    id: &BrowserTabId,
    what: &str,
    is_so: impl Fn(&BrowserTab) -> bool,
) -> BrowserTab {
    client
        .until(what, |state| {
            state.page(id).filter(|tab| is_so(tab)).cloned()
        })
        .await
}

async fn until_titled(client: &Client, id: &BrowserTabId, title: &str) {
    until_tab(client, id, &format!("the title {title}"), |tab| {
        tab.title == title && tab.state == BrowserState::Ready
    })
    .await;
}

/// Confirms every picture until one is as wanted.
async fn until_pictured(
    client: &Client,
    id: &BrowserTabId,
    is_so: impl Fn(&BrowserFrame) -> bool,
) -> BrowserFrame {
    let mut last = 0;
    loop {
        let frame = client
            .until("a picture", |state| {
                let (_, frame) = state.pictures.get(id)?;
                (frame.number > last).then(|| frame.clone())
            })
            .await;
        last = frame.number;
        let id = id.clone();
        client.call(BrowserSeen { id, number: last }).await;
        if is_so(&frame) {
            return frame;
        }
    }
}

async fn input(client: &Client, id: &BrowserTabId, input: Vec<PageInput>) {
    let id = id.clone();
    client.call(BrowserInput { id, input }).await;
}

fn click(x: f64, y: f64) -> Vec<PageInput> {
    let mouse = |action| PageInput::Mouse {
        action,
        x,
        y,
        button: MouseButton::Left,
        clicks: 1,
        held: HeldKeys::default(),
    };
    vec![
        mouse(MouseAction::Move),
        mouse(MouseAction::Down),
        mouse(MouseAction::Up),
    ]
}

fn key(key: &str) -> Vec<PageInput> {
    let press = |down| PageInput::Key {
        key: key.into(),
        code: key.into(),
        down,
        repeat: false,
        held: HeldKeys::default(),
    };
    vec![press(true), press(false)]
}

#[tokio::test]
async fn a_page_is_opened_seen_and_used() {
    let world = World::new();
    let (server, client) = world.start().await;
    if !offer_browser(&client).await {
        return;
    }
    let site = Site::start().await;
    let thread = thread(&world, &client).await;
    let id = open(&client, &thread, &site.url("/")).await;
    let asleep = client.read(|state| state.page(&id).cloned());
    assert_eq!(asleep.unwrap().state, BrowserState::Asleep, "nobody looks");

    watch(&client, &id, 700, 500).await;
    until_titled(&client, &id, "Shop").await;
    let frame = until_pictured(&client, &id, |frame| frame.width == 700.0).await;
    assert_eq!(frame.height, 500.0);
    assert!(frame.data.starts_with("/9j/"), "a JPEG");

    input(&client, &id, click(100.0, 20.0)).await;
    let text = "Éléonore 日本 👋".to_owned();
    input(&client, &id, vec![PageInput::Text { text }]).await;
    input(&client, &id, key("Tab")).await;
    input(&client, &id, key("Enter")).await;
    until_titled(&client, &id, "Hello Éléonore 日本 👋").await;

    // A dialog holds the page, not the calls that answer it.
    input(&client, &id, click(100.0, 100.0)).await;
    let tab = until_tab(&client, &id, "the question", |tab| tab.dialog.is_some()).await;
    assert_eq!(tab.dialog.unwrap().message, "Sure é?");
    let answer = BrowserDialogAnswer {
        id: id.clone(),
        accept: true,
        text: None,
    };
    client.call(answer).await;
    until_titled(&client, &id, "yes").await;

    // The list is not in the picture: the client shows it.
    input(&client, &id, click(100.0, 140.0)).await;
    let tab = until_tab(&client, &id, "the choices", |tab| tab.menu.is_some()).await;
    assert_eq!(tab.menu.unwrap().options[1].label, "two");
    let index = Some(1);
    client.call(BrowserMenuPick { id: id.clone(), index }).await;
    until_titled(&client, &id, "two").await;

    input(&client, &id, click(20.0, 165.0)).await;
    let tab = until_tab(&client, &id, "the refusal", |tab| tab.notice.is_some()).await;
    assert!(tab.notice.unwrap().contains("file.zip"));

    // Two at once, one of them a phone.
    let phone = server.pair(&world, false).await;
    watch(&phone, &id, 390, 600).await;
    until_pictured(&phone, &id, |frame| frame.width == 390.0).await;
    until_pictured(&client, &id, |frame| frame.width == 390.0).await;
    client.call(BrowserClose { id: id.clone() }).await;
    phone
        .until("the tab to go", |state| state.page(&id).is_none().then_some(()))
        .await;
}

#[tokio::test]
async fn a_browser_that_is_killed_starts_again_and_leaves_nothing() {
    let world = World::new();
    let (mut server, client) = world.start().await;
    if !offer_browser(&client).await {
        return;
    }
    let site = Site::start().await;
    let thread = thread(&world, &client).await;
    let id = open(&client, &thread, &site.url("/")).await;
    watch(&client, &id, 700, 500).await;
    until_titled(&client, &id, "Shop").await;

    let pid = std::fs::read_link(world.home().join("browser")).ok();
    assert_eq!(pid, None, "the profile is a folder");
    let browser = browser_of(&world);
    browser.kill();
    until_tab(&client, &id, "the crash to be told", |tab| {
        tab.state == BrowserState::Crashed
    })
    .await;
    let to = BrowserMove::Reload;
    client.call(BrowserGo { id: id.clone(), to }).await;
    until_titled(&client, &id, "Shop").await;
    until_pictured(&client, &id, |_| true).await;

    let browser = browser_of(&world);
    server.stop().await;
    wait_until_gone(&[browser]).await;
}

/// The browser that works in the data folder of a world.
fn browser_of(world: &World) -> testing::Process {
    let home = world.home().to_string_lossy().into_owned();
    todo!("{home}")
}

#[tokio::test]
async fn a_page_cannot_reach_the_server_and_a_guest_sees_no_page() {
    let world = World::new();
    let (server, client) = world.start().await;
    if !offer_browser(&client).await {
        return;
    }
    let site = Site::start().await;
    let thread = thread(&world, &client).await;
    for address in [
        "file:///etc/passwd".to_owned(),
        "chrome://version".to_owned(),
        "data:text/html,hi".to_owned(),
        "javascript:alert(1)".to_owned(),
        format!("http://{}/", server.address),
        format!("http://localhost:{}/", server.address.rsplit(':').next().unwrap()),
    ] {
        let call = BrowserOpen {
            thread_id: thread.id.clone(),
            address: Some(address.clone()),
        };
        let error = client.refused(call).await;
        assert_eq!(error.code, ErrorCode::Invalid, "{address}");
    }

    let guest = server.pair(&world, true).await;
    let id = open(&client, &thread, &site.url("/")).await;
    watch(&client, &id, 700, 500).await;
    until_titled(&client, &id, "Shop").await;
    let watching = BrowserWatch {
        id: id.clone(),
        width: 10,
        height: 10,
        scale: 1.0,
    };
    assert_eq!(guest.refused(watching).await.code, ErrorCode::Forbidden);
    let picture = BrowserPicture { id, area: None };
    assert_eq!(guest.refused(picture).await.code, ErrorCode::Forbidden);
    let told = guest.read(|state| state.hello.browser_tabs.len());
    assert_eq!(told, 0);
    let asked = site.requests.lock().unwrap().join("\n").to_lowercase();
    assert!(!asked.contains("cookie:"), "the profile is empty: {asked}");
}
