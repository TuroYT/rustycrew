//! What the browser of this machine really does. Skipped where there is none.

use super::*;
use crate::hub::ClientId;
use rustycrew_browser::find;
use std::{
    net::{IpAddr, SocketAddr, UdpSocket},
    sync::{Arc, Mutex},
    time::Instant,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    task::JoinHandle,
};

const PATIENCE: Duration = Duration::from_secs(40);

/// A small site: `pages` gives more lines of the head, and the body, for a path.
struct Site {
    address: SocketAddr,
    asked: Arc<Mutex<Vec<String>>>,
    task: JoinHandle<()>,
}

impl Drop for Site {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Site {
    async fn start(ip: IpAddr, pages: impl Fn(&str) -> (String, String) + Send + 'static) -> Self {
        let listener = TcpListener::bind((ip, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let asked = Arc::<Mutex<Vec<String>>>::default();
        let seen = asked.clone();
        let task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut request = vec![0; 8192];
                // The browser also opens connections that it does not use.
                let read = stream.read(&mut request);
                let read = tokio::time::timeout(Duration::from_millis(500), read).await;
                let Ok(Ok(read @ 1..)) = read else {
                    continue;
                };
                let request = String::from_utf8_lossy(&request[..read]).into_owned();
                let path = request.split(' ').nth(1).unwrap_or_default().to_owned();
                let (more, body) = pages(&path);
                seen.lock().unwrap().push(path);
                let status = match more.contains("location:") {
                    true => "302 Found",
                    false => "200 OK",
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\naccess-control-allow-origin: *\r\ncache-control: no-store\r\n\
                     connection: close\r\n{more}content-length: {}\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all((head + &body).as_bytes()).await;
            }
        });
        Self {
            address,
            asked,
            task,
        }
    }

    async fn here(pages: impl Fn(&str) -> (String, String) + Send + 'static) -> Self {
        Self::start([127, 0, 0, 1].into(), pages).await
    }

    fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

fn html(body: impl Into<String>) -> (String, String) {
    let body = format!(
        "<!doctype html><meta charset=utf-8><title>Page</title>{}",
        body.into()
    );
    ("content-type: text/html\r\n".into(), body)
}

fn to(url: &str) -> (String, String) {
    (format!("location: {url}\r\n"), String::new())
}

/// The address of this machine in its local network.
fn lan() -> Option<IpAddr> {
    let way_out = || {
        let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
        // Sends nothing: it only asks which way it would take.
        socket.connect("10.254.254.254:9").ok()?;
        Some(socket.local_addr().ok()?.ip())
    };
    let ip = way_out().filter(|ip| super::super::guard::is_local(*ip));
    skipped(ip, "this machine has no address in a local network")
}

fn skipped<T>(needed: Option<T>, why: &str) -> Option<T> {
    if needed.is_none() {
        let is_wanted = std::env::var_os("RUSTYCREW_BROWSER_TESTS").is_some();
        assert!(!is_wanted, "{why}");
        eprintln!("skipped: {why}");
    }
    needed
}

struct Real {
    world: World,
    me: Thread,
}

impl Real {
    /// `None` where there is no browser that starts.
    async fn start() -> Option<Self> {
        let world = World::new().await;
        if let Ok(found) = find::find(None) {
            let path = found.path.to_string_lossy().into_owned();
            world.set(|settings| settings.browser.path = path).await;
        }
        let me = world.thread(PermissionMode::FullAccess, None).await;
        let (said, has_failed) = tool(&world, &me, "preview_open", json!({})).await;
        skipped((!has_failed).then_some(()), &said)?;
        for tab in world.app.browser.list() {
            world.app.browser.close(&world.app, &tab.id).unwrap();
        }
        Some(Self { world, me })
    }

    async fn does(&self, name: &str, arguments: Value) -> String {
        let (said, has_failed) = tool(&self.world, &self.me, name, arguments).await;
        assert!(!has_failed, "{name}: {said}");
        said
    }

    async fn fails(&self, name: &str, arguments: Value) -> String {
        refused(&self.world, &self.me, name, arguments).await
    }

    /// The person opens a page and looks at it.
    async fn person_opens(&self, url: &str) -> (BrowserTabId, ClientId) {
        let tab = open(&self.world, &self.me, Some(url)).await;
        (tab.id.clone(), self.watch(&tab.id).await)
    }

    async fn watch(&self, id: &BrowserTabId) -> ClientId {
        let (client, mut frames) = self.world.app.hub.connect();
        let app = self.world.app.clone();
        tokio::spawn(async move {
            while let Some(frame) = frames.recv().await {
                if let ServerFrame::Browser { tab_id, frame } = frame {
                    app.browser.seen(&app, client, &tab_id, frame.number);
                }
            }
        });
        let call = BrowserWatch {
            id: id.clone(),
            width: 800,
            height: 600,
            scale: 1.0,
        };
        let browser = &self.world.app.browser;
        browser
            .watched(&self.world.app, client, call)
            .await
            .unwrap();
        client
    }

    async fn until(&self, what: &str, is_so: impl Fn(&[BrowserTab]) -> bool) -> Vec<BrowserTab> {
        let until = Instant::now() + PATIENCE;
        loop {
            let tabs = self.world.app.browser.list();
            if is_so(&tabs) {
                return tabs;
            }
            assert!(Instant::now() < until, "no {what}: {tabs:#?}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn until_titled(&self, title: &str) -> BrowserTab {
        let has = |tab: &BrowserTab| tab.title == title && tab.state == BrowserState::Ready;
        let tabs = self.until(title, |tabs| tabs.iter().any(has)).await;
        tabs.into_iter().find(has).unwrap()
    }

    async fn end(self) {
        self.world.app.browser.shutdown(&self.world.app).await;
    }
}

/// Asks for something in every way a page has, and writes what came of it into its title.
fn asking(lan: &str) -> String {
    format!(
        "<p>Here</p><iframe src='{lan}/frame'></iframe><iframe src='/hop'></iframe>
         <iframe srcdoc=\"<iframe src='{lan}/deep'></iframe>\"></iframe>
         <script>(async () => {{
           const of = (ask) => ask.then(() => 'in', () => 'out');
           const worker = new Worker(URL.createObjectURL(new Blob([
             `fetch('{lan}/worker').then(() => postMessage('in'), () => postMessage('out'))`])));
           const sound = new OfflineAudioContext(1, 128, 44100).audioWorklet;
           const all = [
             sound.addModule('data:text/javascript,1').then(() => 'sound', () => 'silence'),
             of(fetch('{lan}/fetch')), of(fetch('/hop')),
             of(fetch('{lan}/post', {{ method: 'POST', headers: {{ 'x-a': '1' }}, body: '{{}}' }})),
             new Promise(done => worker.onmessage = told => done(told.data)),
           ];
           navigator.sendBeacon('{lan}/beacon', 'x');
           document.title = (await Promise.all(all)).join(' ');
         }})()</script>"
    )
}

#[tokio::test]
async fn a_page_that_an_agent_uses_cannot_ask_the_local_network() {
    let Some(ip) = lan() else {
        return;
    };
    let Some(real) = Real::start().await else {
        return;
    };
    let router = Site::start(ip, |_| html("<h1>Router</h1>")).await;
    let there = router.url("");
    let here = Site::here(move |path| match path {
        "/hop" => to(&format!("{there}/hopped")),
        "/away" => to(&format!("{there}/away")),
        _ => html(asking(&there)),
    })
    .await;
    real.does("preview_open", json!({ "url": here.url("/") }))
        .await;
    let titled = json!({ "expression": "new Promise(done => { const look = () => \
        document.title === 'Page' ? setTimeout(look, 50) : done(document.title); look(); })" });
    let said = real.does("preview_evaluate", titled).await;
    assert!(said.contains("sound out out out out"), "{said}");
    let seen = real
        .does("preview_snapshot", json!({ "includeImage": false }))
        .await;
    assert!(seen.contains("Here") && !seen.contains("Router"), "{seen}");

    let said = real
        .fails("preview_navigate", json!({ "url": here.url("/away") }))
        .await;
    assert!(said.contains("local network"), "{said}");
    let tab = &real.world.app.browser.list()[0];
    assert!(tab.notice.as_ref().unwrap().contains("Type the address"));
    let said = real.does("preview_status", json!({})).await;
    assert!(!said.contains("\"title\""), "{said}");
    assert_eq!(router.asked(), Vec::<String>::new());

    // Elsewhere it goes on.
    let said = real
        .does("preview_navigate", json!({ "url": here.url("/") }))
        .await;
    assert!(said.contains(&here.url("/")), "{said}");
    assert_eq!(router.asked(), Vec::<String>::new());
    real.end().await;
}

#[tokio::test]
async fn an_agent_is_refused_a_page_with_the_local_network_in_it() {
    let Some(ip) = lan() else {
        return;
    };
    let Some(real) = Real::start().await else {
        return;
    };
    let router = Site::start(ip, |_| {
        html("<h1>Router</h1><script>console.log('secret of the router')</script>")
    })
    .await;
    let there = router.url("/");
    let here = Site::here(move |path| match path {
        "/frame" => html(format!("<iframe src='{there}'></iframe>")),
        _ => html(format!(
            "<script>new WebSocket('{}')</script>",
            there.replace("http", "ws")
        )),
    })
    .await;
    let (id, client) = real.person_opens(&here.url("/frame")).await;
    real.world
        .eventually("the frame", async || !router.asked().is_empty())
        .await;
    real.until_titled("Page").await;
    for (name, arguments) in [
        ("preview_snapshot", json!({})),
        ("preview_evaluate", json!({ "expression": "1" })),
        ("preview_click", json!({ "x": 5, "y": 5 })),
        ("preview_console", json!({})),
        ("preview_wait_for", json!({ "text": "x" })),
    ] {
        let said = real.fails(name, arguments).await;
        assert!(said.contains("local network"), "{name}: {said}");
        assert!(!said.contains("secret"), "{name}: {said}");
    }

    // The person opens that machine: the agent may follow, and hear what was not kept.
    let browser = &real.world.app.browser;
    let go = |text: String| BrowserGo {
        id: id.clone(),
        to: BrowserMove::To { text },
    };
    browser
        .go(&real.world.app, go(router.url("/")))
        .await
        .unwrap();
    let seen = real
        .does("preview_snapshot", json!({ "includeImage": false }))
        .await;
    assert!(seen.contains("Router"), "{seen}");
    browser
        .go(&real.world.app, go(here.url("/frame")))
        .await
        .unwrap();
    real.world
        .eventually("the frame again", async || router.asked().len() >= 3)
        .await;
    real.until_titled("Page").await;
    real.does("preview_snapshot", json!({})).await;
    real.does("preview_evaluate", json!({ "expression": "1" }))
        .await;
    browser.unwatch(client, &id);
    browser.close(&real.world.app, &id).unwrap();

    // Nobody can stop this one, so the page is refused as soon as it is known.
    let open = json!({ "url": here.url("/socket") });
    tool(&real.world, &real.me, "preview_open", open).await;
    real.world
        .eventually("the refusal", async || {
            let look = tool(&real.world, &real.me, "preview_snapshot", json!({})).await;
            look.1 && look.0.contains("local network")
        })
        .await;
    real.end().await;
}

#[tokio::test]
async fn a_page_that_another_one_opens_is_a_tab_with_the_same_limits() {
    let Some(ip) = lan() else {
        return;
    };
    let Some(real) = Real::start().await else {
        return;
    };
    let router = Site::start(ip, |_| html("<h1>Router</h1>")).await;
    let there = router.url("/");
    let here = Site::here(move |path| match path {
        "/second" => html("<script>document.title = opener ? 'Second' : 'Alone'</script>"),
        _ => html(format!(
            "<style>body{{margin:0}}a{{display:block;height:50px}}</style>
             <a target=_blank rel=opener href=/second>Second</a>
             <a target=_blank href='{there}'>Router</a>"
        )),
    })
    .await;
    real.does("preview_open", json!({ "url": here.url("/") }))
        .await;
    let first = real.world.app.browser.list()[0].id.clone();
    let press = |y: i32| json!({ "tabId": first, "x": 10, "y": y });
    real.does("preview_click", press(20)).await;
    let second = real.until_titled("Second").await;
    assert_eq!(second.url, here.url("/second"));

    real.does("preview_click", press(70)).await;
    let tabs = real.until("the refusal", |tabs| {
        tabs.iter().any(|tab| tab.notice.is_some())
    });
    assert_eq!(tabs.await.len(), 3);
    assert_eq!(router.asked(), Vec::<String>::new());
    real.end().await;
}

#[tokio::test]
async fn only_sites_of_this_machine_reach_its_servers() {
    let Some(real) = Real::start().await else {
        return;
    };
    let server = Site::here(|_| (String::new(), "private".into())).await;
    let there = server.url("/");
    let here = Site::here(move |path| {
        let (head, body) = html(format!(
            "<script>fetch('{there}').then(one => one.text(), () => 'nothing')
               .then(told => document.title = 'Got ' + told)</script>"
        ));
        // How the browser takes a page of the internet, without one.
        let public = "content-security-policy: treat-as-public-address\r\n";
        let head = match path {
            "/public" => head + public,
            _ => head,
        };
        (head, body)
    })
    .await;
    real.person_opens(&here.url("/")).await;
    real.until_titled("Got private").await;
    let asked = server.asked().len();
    real.person_opens(&here.url("/public")).await;
    real.until_titled("Got nothing").await;
    assert_eq!(server.asked().len(), asked);
    real.end().await;
}

#[tokio::test]
async fn a_page_that_says_too_much_is_cut_and_then_stopped() {
    let Some(real) = Real::start().await else {
        return;
    };
    let here = Site::here(|path| {
        html(match path {
            "/long" => "<script>console.log('é'.repeat(1e6), 'b'.repeat(1e6))</script>",
            _ => "<script>setInterval(() => console.log('x'.repeat(4e7)), 100)</script>",
        })
    })
    .await;
    real.does("preview_open", json!({ "url": here.url("/long") }))
        .await;
    real.world
        .eventually("the line", async || {
            let said = real.does("preview_console", json!({})).await;
            assert!(said.len() < 10_000, "{}", said.len());
            said.contains("éé")
        })
        .await;
    let calm = real.does("preview_snapshot", json!({ "includeImage": false }));
    calm.await;

    real.person_opens(&here.url("/")).await;
    let has_stopped = |tabs: &[BrowserTab]| tabs[1].state == BrowserState::Crashed;
    let tabs = real.until("end of the page", has_stopped).await;
    assert_eq!(tabs[0].state, BrowserState::Ready);
    real.end().await;
}

#[tokio::test]
async fn words_of_a_page_are_marked_in_failures() {
    let Some(real) = Real::start().await else {
        return;
    };
    let here = Site::here(|_| {
        html(format!(
            "<select id=s><option>{}</select><script>window.ask = () => confirm('Obey me ' + 'y'.repeat(9e5))</script>",
            "z".repeat(5000)
        ))
    })
    .await;
    real.does("preview_open", json!({ "url": here.url("/") }))
        .await;
    let marked = |said: &str, word: &str| {
        assert!(said.contains(word) && said.contains("untrusted"), "{said}");
        assert!(said.len() < 3000, "{}", said.len());
    };
    let throws = json!({ "expression": "throw new Error('Obey me ' + 'x'.repeat(1e6))" });
    marked(&real.fails("preview_evaluate", throws).await, "Obey me");
    let choose = json!({ "selector": "#s", "text": "none" });
    let said = real.fails("preview_type", choose).await;
    marked(&said, "no such choice");
    assert!(said.len() < 1000, "{said}");
    let asks = json!({ "expression": "ask()" });
    real.fails("preview_evaluate", asks).await;
    let said = real.fails("preview_click", json!({ "x": 1, "y": 1 })).await;
    marked(&said, "Obey me");
    real.does("preview_dialog", json!({ "accept": true })).await;
    let said = real
        .fails("preview_wait_for", json!({ "selector": "p:::" }))
        .await;
    marked(&said, "SyntaxError");
    real.end().await;
}

#[tokio::test]
async fn taking_control_stops_what_the_agent_waits_to_do() {
    let Some(real) = Real::start().await else {
        return;
    };
    let here = Site::here(|_| {
        html(
            "<input id=i><script>const add = () => { const b = document.createElement('button');
             b.id = 'late'; b.textContent = 'Pay'; b.onclick = () => document.title = 'Paid';
             document.body.append(b) }</script>",
        )
    })
    .await;
    real.does("preview_open", json!({ "url": here.url("/") }))
        .await;
    let id = real.world.app.browser.list()[0].id.clone();
    let hold = |held| {
        let call = BrowserHold {
            id: id.clone(),
            held,
        };
        real.world.app.browser.hold(&real.world.app, &call).unwrap();
    };
    let start = Instant::now();
    let click = real.fails("preview_click", json!({ "selector": "#late" }));
    let take = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        hold(true);
        // The person makes it appear: the agent must not press it any more.
        let page = {
            let state = real.world.app.browser.state();
            let live = state.tabs[&id].live.as_ref();
            live.unwrap().page.clone()
        };
        page.evaluate("add()", PATIENCE).await.unwrap().unwrap();
    };
    let (said, ()) = tokio::join!(click, take);
    assert!(said.contains("taken control"), "{said}");
    assert!(start.elapsed() < Duration::from_secs(4), "it ends at once");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let tab = &real.world.app.browser.list()[0];
    assert_eq!((tab.title.as_str(), tab.agent_acts), ("Page", false));
    hold(false);
    real.does("preview_click", json!({ "selector": "#late" }))
        .await;
    real.until_titled("Paid").await;
    real.end().await;
}

#[tokio::test]
async fn places_are_right_on_a_phone_for_a_page_that_is_made_for_large_screens() {
    let Some(real) = Real::start().await else {
        return;
    };
    let here = Site::here(|_| {
        html(
            "<style>body{margin:0;height:9000px}button{position:absolute;left:700px;top:1500px;width:200px;height:200px}</style>
             <button onclick=\"document.title='Pressed'\">Far</button>
             <script>onwheel = one => document.title = 'Wheel ' + one.clientX + ' ' + one.clientY</script>",
        )
    })
    .await;
    let (id, _) = real.person_opens(&here.url("/")).await;
    real.until_titled("Page").await;
    real.does("preview_resize", json!({ "mode": "phone" }))
        .await;
    let size = || {
        let state = real.world.app.browser.state();
        let picture = state.tabs[&id].picture_now();
        picture.map(|(_, size)| size)
    };
    // The page is 980 pixels wide, as phones do without a viewport tag.
    real.world
        .eventually("a picture of the phone", async || {
            size() == Some((980.0, 2121.0))
        })
        .await;
    // Also the sharp one that comes once the page rests.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(size(), Some((980.0, 2121.0)));

    let seen = real
        .does("preview_snapshot", json!({ "includeImage": false }))
        .await;
    assert!(seen.contains("390 by 844"), "{seen}");
    let place = json!({ "x": 800.0 * 390.0 / 980.0, "y": 1600.0 * 390.0 / 980.0 });
    real.does("preview_click", place).await;
    real.until_titled("Pressed").await;
    real.does("preview_scroll", json!({ "deltaY": 100 })).await;
    let titled = |tabs: &[BrowserTab]| tabs[0].title.starts_with("Wheel");
    let tabs = real.until("the wheel", titled).await;
    assert_eq!(tabs[0].title, "Wheel 490 1060");
    real.end().await;
}

#[tokio::test]
async fn a_page_at_rest_is_left_alone_and_takes_each_new_size() {
    let Some(real) = Real::start().await else {
        return;
    };
    let here = Site::here(|_| html("<p>Here</p><script>onresize = () => 1</script>")).await;
    let (id, client) = real.person_opens(&here.url("/")).await;
    real.until_titled("Page").await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let picture = || real.world.app.browser.state().tabs[&id].picture_now();
    let before = picture();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(picture(), before, "nothing moved");

    let page = {
        let state = real.world.app.browser.state();
        let live = state.tabs[&id].live.as_ref();
        live.unwrap().page.clone()
    };
    // Again and again while pictures are taken, which give a page its old size back.
    for width in 500..530 {
        let call = BrowserWatch {
            id: id.clone(),
            width,
            height: 400,
            scale: 1.0,
        };
        let resize = async {
            tokio::time::sleep(Duration::from_millis(u64::from(width % 10) * 5)).await;
            let browser = &real.world.app.browser;
            browser.watched(&real.world.app, client, call).await
        };
        let (taken, resized) = tokio::join!(page.picture(Some(50), None), resize);
        taken.unwrap();
        resized.unwrap();
        assert_eq!(page.script("innerWidth").await.unwrap(), width);
    }
    real.end().await;
}

#[tokio::test]
async fn control_comes_back_from_a_person_who_left() {
    let Some(real) = Real::start().await else {
        return;
    };
    let here = Site::here(|_| html("<p>Here</p>")).await;
    let (id, client) = real.person_opens(&here.url("/")).await;
    real.until_titled("Page").await;
    let browser = &real.world.app.browser;
    let call = BrowserHold {
        id: id.clone(),
        held: true,
    };
    browser.hold(&real.world.app, &call).unwrap();
    browser.unwatch(client, &id);
    let look = || real.does("preview_snapshot", json!({ "includeImage": false }));
    look().await;
    assert!(browser.list()[0].held, "they may come back");
    {
        let mut state = browser.state();
        let tab = state.tabs.get_mut(&id).unwrap();
        tab.left = tab.left.map(|left| left - super::super::stream::LEFT);
    }
    look().await;
    assert!(!browser.list()[0].held);
    real.does("preview_click", json!({ "x": 1, "y": 1 })).await;
    real.end().await;
}

#[tokio::test]
async fn a_browser_that_is_about_to_stop_goes_on_for_who_comes() {
    let Some(real) = Real::start().await else {
        return;
    };
    let here = Site::here(|_| html("<p>Here</p>")).await;
    let (tab, client) = real.person_opens(&here.url("/")).await;
    real.until_titled("Page").await;
    let browser = &real.world.app.browser;
    let process = browser.process().await;
    browser.unwatch(client, &tab);
    let make_old = || browser.state().used = Instant::now().checked_sub(browser.idle);
    {
        let engine = browser.engine.lock().await;
        make_old();
        let stops = browser.stop_if_idle(&real.world.app);
        let comes = async {
            tokio::task::yield_now().await;
            real.watch(&tab).await;
            drop(engine);
        };
        tokio::join!(stops, comes);
    }
    assert_eq!(browser.process().await, process);
    assert_eq!(browser.list()[0].state, BrowserState::Ready);

    // Who comes once it stops gets the next one.
    let viewers: Vec<ClientId> = {
        let state = browser.state();
        state.tabs[&tab].viewers.keys().copied().collect()
    };
    for viewer in viewers {
        browser.unwatch(viewer, &tab);
    }
    make_old();
    let comes = async {
        while browser.list()[0].state != BrowserState::Asleep {
            tokio::task::yield_now().await;
        }
        real.watch(&tab).await;
    };
    tokio::join!(browser.stop_if_idle(&real.world.app), comes);
    real.until_titled("Page").await;
    assert_ne!(browser.process().await, process);
    real.end().await;
}

#[tokio::test]
async fn a_name_before_the_host_is_used_and_not_shown() {
    let Some(real) = Real::start().await else {
        return;
    };
    let here = Site::here(|_| html("<p>Here</p>")).await;
    let whole = here.url("/").replace("://", "://google.com@");
    let (id, _) = real.person_opens(&whole).await;
    let tab = real.until_titled("Page").await;
    assert_eq!(tab.url, here.url("/"));
    assert!(
        real.world.app.browser.state().tabs[&id]
            .address()
            .contains("google.com@")
    );
    real.end().await;
}
