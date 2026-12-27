//! The engine with the browser of this machine. Skipped where there is none, unless
//! `RUSTYCREW_BROWSER_TESTS` asks for it.

use rustycrew_browser::{
    CdpError, Event, Launch, Page, Running,
    cdp::TOO_LARGE,
    find, keys,
    launch::{self, SANDBOX_VARIABLE},
    page::{Button, Cast, Metrics, Mouse, Press, explain},
    tree,
};
use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::mpsc,
};

const SITE: &str = "<!doctype html><meta charset=utf-8><title>Shop</title><h1>Shop</h1>\
    <label>Name <input id=i></label><input type=password aria-label=Secret value=hunter2>\
    <button onclick=\"document.querySelector('p').textContent=i.value\">Greet</button><p>-</p>\
    <button onclick=\"alert('Hello')\">Alert</button>\
    <iframe srcdoc=\"<button onclick=&quot;parent.document.title='in'&quot;>Inside</button>\"></iframe>\
    <div style='height:3000px'></div><button onclick=\"document.title='far'\">Far</button>";

/// Answers everything with one page, and counts who came.
async fn site() -> (SocketAddr, mpsc::UnboundedReceiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (seen, visits) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut request = vec![0; 8192];
                let read = stream.read(&mut request).await.unwrap_or(0);
                let _ = seen.send(String::from_utf8_lossy(&request[..read]).into_owned());
                let head = "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\nconnection: close";
                let answer = format!("{head}\r\ncontent-length: {}\r\n\r\n{SITE}", SITE.len());
                let _ = stream.write_all(answer.as_bytes()).await;
            });
        }
    });
    (address, visits)
}

type Started = (Running, mpsc::Receiver<Event>);

async fn start(profile: &Path, closed_port: u16) -> Option<Started> {
    start_through(|browser| browser, profile, closed_port).await
}

/// `through` gives the program that starts the browser it is given.
async fn start_through(
    through: impl FnOnce(PathBuf) -> PathBuf,
    profile: &Path,
    closed_port: u16,
) -> Option<Started> {
    let forced = std::env::var_os("RUSTYCREW_BROWSER_TESTS").is_some();
    let found = match find::find(None) {
        Ok(found) => found,
        Err(missing) if forced => panic!("{missing}"),
        Err(_) => return None,
    };
    let launch = Launch {
        program: through(found.path),
        profile: profile.to_owned(),
        closed_port,
        sandbox: std::env::var(SANDBOX_VARIABLE).as_deref() != Ok("0"),
    };
    match launch::start(&launch).await {
        Ok(started) => Some(started),
        Err(error) if forced => panic!("{error}"),
        Err(error) => {
            eprintln!("skipped: {error}");
            None
        }
    }
}

async fn wait_for(events: &mut mpsc::Receiver<Event>, method: &str) -> Event {
    let mut seen = Vec::new();
    let found = async {
        loop {
            let event = events.recv().await.expect("the browser ended");
            seen.push(event.method.clone());
            if event.method == method {
                return event;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(40), found)
        .await
        .unwrap_or_else(|_| panic!("no {method} after {seen:?}"))
}

fn reference(tree: &tree::Tree, start: &str) -> i64 {
    let line = tree.text.lines().find(|line| line.contains(start));
    let line = line.unwrap_or_else(|| panic!("no {start} in\n{}", tree.text));
    let (_, rest) = line.split_once("[ref=e").unwrap();
    tree.refs[&rest.split(']').next().unwrap().parse().unwrap()]
}

#[tokio::test]
async fn a_page_is_read_used_and_seen() {
    let data = tempfile::tempdir().unwrap();
    let (site, _visits) = site().await;
    let Some((running, mut events)) = start(data.path(), 9).await else {
        return;
    };
    let page = Page::open(&running.cdp, &running.user_agent).await.unwrap();
    page.set_metrics(Metrics {
        width: 800,
        height: 600,
        scale: 1.0,
        is_mobile: false,
    });
    assert_eq!(page.go(&format!("http://{site}/")).await.unwrap(), None);
    wait_for(&mut events, "Page.loadEventFired").await;

    let read = tree::describe(&page.documents().await.unwrap(), 0);
    assert!(!read.text.contains("hunter2"), "{}", read.text);
    let none = keys::Modifiers::default();
    let name = page
        .find(reference(&read, "textbox \"Name\""))
        .await
        .unwrap();
    page.click(name, Button::Left, 1, none).await.unwrap();
    page.text("Éléonore 日本 👋");
    let greet = page
        .find(reference(&read, "button \"Greet\""))
        .await
        .unwrap();
    page.click(greet, Button::Left, 1, none).await.unwrap();
    let said = page.script("document.querySelector('p').textContent").await;
    assert_eq!(said.unwrap(), "Éléonore 日本 👋");

    for (button, title) in [("Inside", "in"), ("Far", "far")] {
        let place = page.find(reference(&read, button)).await.unwrap();
        page.click(place, Button::Left, 1, none).await.unwrap();
        assert_eq!(page.script("document.title").await.unwrap(), title);
    }

    // The page waits for the answer, and so does the click.
    let alert = page.find(reference(&read, "Alert")).await.unwrap();
    let clicking = {
        let page = page.clone();
        tokio::spawn(async move { page.click(alert, Button::Left, 1, none).await })
    };
    let dialog = wait_for(&mut events, "Page.javascriptDialogOpening").await;
    assert_eq!(dialog.params["message"], "Hello");
    page.tell(
        "Page.handleJavaScriptDialog",
        serde_json::json!({ "accept": true }),
    );
    clicking.await.unwrap().unwrap();

    page.start_cast(Cast {
        quality: 60,
        max_width: 800,
        max_height: 600,
    });
    page.evaluate(
        "document.body.style.background = 'red'",
        Duration::from_secs(5),
    )
    .await
    .unwrap()
    .unwrap();
    let frame = wait_for(&mut events, "Page.screencastFrame").await;
    assert!(
        frame.params["data"]
            .as_str()
            .is_some_and(|data| data.len() > 100)
    );
    page.stop_cast();
    page.paint(false);
    page.paint(true);
    assert!(page.picture(None, None).await.unwrap().starts_with("iVBOR"));
    running.stop().await;
}

/// As a person does it: nothing waits for the answer to what came before.
#[tokio::test]
async fn text_goes_where_the_press_before_it_led() {
    let data = tempfile::tempdir().unwrap();
    let (site, _visits) = site().await;
    let Some((running, mut events)) = start(data.path(), 9).await else {
        return;
    };
    let page = Page::open(&running.cdp, &running.user_agent).await.unwrap();
    page.go(&format!("http://{site}/")).await.unwrap();
    wait_for(&mut events, "Page.loadEventFired").await;
    let spot = "(() => { const b = i.getBoundingClientRect(); return [b.x + 9, b.y + 9] })()";
    let spot = page.script(spot).await.unwrap();
    let (x, y) = (spot[0].as_f64().unwrap(), spot[1].as_f64().unwrap());
    let press = |down, name: &str| {
        page.key(&keys::Key {
            down,
            ..keys::parse(name).unwrap()
        });
    };
    for round in 0..10 {
        let clear = "i.value = ''; i.blur(); document.querySelector('p').textContent = '-'";
        page.script(clear).await.unwrap();
        for (action, button, clicks) in [
            (Press::Move, Button::None, 0),
            (Press::Down, Button::Left, 1),
            (Press::Up, Button::Left, 1),
        ] {
            page.mouse(Mouse {
                press: action,
                x,
                y,
                button,
                buttons: u8::from(action == Press::Down),
                clicks,
                modifiers: keys::Modifiers::default(),
            });
        }
        page.text("Zoé 👋");
        for name in ["Tab", "Tab", "Enter"] {
            press(true, name);
            press(false, name);
        }
        let mut greeted = serde_json::Value::Null;
        for _ in 0..30 {
            let read = "[i.value, document.querySelector('p').textContent, document.activeElement.outerHTML.slice(0, 40)]";
            greeted = page.script(read).await.unwrap();
            if greeted[1] == "Zoé 👋" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(greeted[1], "Zoé 👋", "{round}: {greeted}");
    }
    running.stop().await;
}

#[tokio::test]
async fn pages_reach_neither_the_closed_port_nor_the_protocol() {
    let data = tempfile::tempdir().unwrap();
    let (open, _) = site().await;
    let (closed, mut visits) = site().await;
    let port = closed.port();
    let Some((running, mut events)) = start(data.path(), port).await else {
        return;
    };
    let page = Page::open(&running.cdp, &running.user_agent).await.unwrap();
    for host in ["127.0.0.1", "localhost", "127.1", "[::ffff:127.0.0.1]"] {
        let url = format!("http://{host}:{port}/");
        let error = page.go(&url).await.unwrap().unwrap_or_default();
        assert!(explain(&error, &url).contains("ERR_"), "{url} opened");
    }
    page.go(&format!("http://{open}/")).await.unwrap();
    wait_for(&mut events, "Page.loadEventFired").await;
    let script = format!(
        "Promise.all([fetch('http://127.0.0.1:{port}/', {{ mode: 'no-cors' }}).then(() => 1, () => 0),\
         new Promise(done => {{ const socket = new WebSocket('ws://localhost:{port}/ws');\
         socket.onopen = () => done(1); socket.onerror = () => done(0) }})])"
    );
    let reached = page.evaluate(&script, Duration::from_secs(10)).await;
    assert_eq!(reached.unwrap().unwrap(), serde_json::json!([0, 0]));
    assert!(
        visits.try_recv().is_err(),
        "somebody came to the closed port"
    );
    let bridge = page
        .script("typeof chrome === 'undefined' || !chrome.debugger")
        .await;
    assert_eq!(bridge.unwrap(), true);
    running.stop().await;
}

/// A script that starts the browser with more arguments: of two that are the same, the last
/// one counts. Another program writes it, since a file that this one still writes, in whatever
/// test, could not be started.
#[cfg(unix)]
fn script(folder: &Path, browser: &Path, more: &[String]) -> PathBuf {
    let path = folder.join("browser.sh");
    let more: Vec<_> = more.iter().map(|one| format!("'{one}'")).collect();
    let text = format!(
        "#!/bin/sh\nexec '{}' \"$@\" {}\n",
        browser.display(),
        more.join(" ")
    );
    let written = std::process::Command::new("/bin/sh")
        .args(["-c", r#"printf %s "$1" > "$0" && chmod +x "$0""#])
        .arg(&path)
        .arg(text)
        .status();
    assert!(written.unwrap().success());
    path
}

#[cfg(unix)]
#[tokio::test]
async fn a_site_of_the_internet_opens_without_https_and_reaches_no_server_of_this_machine() {
    let data = tempfile::tempdir().unwrap();
    let (private, mut visits) = site().await;
    let (here, _) = site().await;
    let (public, _) = site().await;
    // To the browser this is a site of the internet.
    let more = [
        format!("--host-resolver-rules=MAP shop.example.com {public}"),
        format!("--ip-address-space-overrides={public}=public"),
    ];
    let through = |browser: PathBuf| script(data.path(), &browser, &more);
    let Some((running, mut events)) = start_through(through, &data.path().join("profile"), 9).await
    else {
        return;
    };
    let page = Page::open(&running.cdp, &running.user_agent).await.unwrap();
    let ask = format!(
        "fetch('http://{private}/', {{ mode: 'no-cors' }}).then(() => 'got it', () => 'nothing')"
    );
    for (url, told) in [
        (format!("http://{here}/"), "got it"),
        ("http://shop.example.com/".into(), "nothing"),
    ] {
        assert_eq!(page.go(&url).await.unwrap(), None, "{url}");
        wait_for(&mut events, "Page.loadEventFired").await;
        assert_eq!(page.script("location.href").await.unwrap(), url);
        let answer = page.evaluate(&ask, Duration::from_secs(20)).await;
        assert_eq!(answer.unwrap().unwrap(), told, "{url}");
        assert_eq!(visits.try_recv().is_ok(), told == "got it", "{url}");
    }
    running.stop().await;
}

#[tokio::test]
async fn what_a_page_says_at_great_length_is_not_taken_in() {
    let data = tempfile::tempdir().unwrap();
    let Some((running, mut events)) = start(data.path(), 9).await else {
        return;
    };
    let page = Page::open(&running.cdp, &running.user_agent).await.unwrap();
    let patience = Duration::from_secs(20);
    let log = "console.log('x'.repeat(4e7)); 'said'";
    let said = page.evaluate(log, patience).await.unwrap();
    assert_eq!(said.unwrap(), "said");
    let event = wait_for(&mut events, TOO_LARGE).await;
    assert_eq!(event.session, Some(page.session.clone()));
    assert_eq!(event.params["method"], "Runtime.consoleAPICalled");
    let long = page.evaluate("'x'.repeat(4e7)", patience).await;
    assert!(matches!(long, Err(CdpError::TooLarge)), "{long:?}");
    assert_eq!(page.script("1 + 1").await.unwrap(), 2);
    running.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_lock_of_another_computer_does_not_keep_it_from_starting() {
    let data = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink("old-container-57", data.path().join("SingletonLock")).unwrap();
    let Some((running, _events)) = start(data.path(), 9).await else {
        return;
    };
    // One that really runs is respected, and named.
    let launch = Launch {
        program: find::find(None).unwrap().path,
        profile: data.path().to_owned(),
        closed_port: 9,
        sandbox: std::env::var(SANDBOX_VARIABLE).as_deref() != Ok("0"),
    };
    let second = launch::start(&launch).await.err();
    assert!(
        matches!(second, Some(launch::LaunchError::InUse(_))),
        "{second:?}"
    );
    running.stop().await;
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn it_ends_when_it_is_dropped_and_starts_again_on_the_same_profile() {
    let data = tempfile::tempdir().unwrap();
    for _ in 0..2 {
        let Some((running, mut events)) = start(data.path(), 9).await else {
            return;
        };
        let folder = data.path().to_string_lossy().into_owned();
        assert!(processes_with(&folder) > 0);
        drop(running);
        while events.recv().await.is_some() {}
        for _ in 0..50 {
            if processes_with(&folder) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(processes_with(&folder), 0, "something is left behind");
    }
}

#[cfg(target_os = "linux")]
fn processes_with(argument: &str) -> usize {
    let processes = std::fs::read_dir("/proc").unwrap().flatten();
    processes
        .filter_map(|process| std::fs::read(process.path().join("cmdline")).ok())
        .filter(|line| String::from_utf8_lossy(line).contains(argument))
        .count()
}
