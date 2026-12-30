//! The routes, asked without a network. Sockets are in [`link`].

mod link;
mod members;
mod public;

use super::*;
use crate::{address::Proxies, store::testing::machine};
use axum::body::{Body, to_bytes};
use rustycrew_connect_api::{Me, State as Entry};
use serde_json::{Value, json};
use tower::ServiceExt;

const ORIGIN: &str = "https://connect.example.com";
const PASSWORD: &str = "correct horse battery";

struct Site {
    app: Shared,
    code: String,
    stop: watch::Sender<bool>,
    _dir: tempfile::TempDir,
}

/// A browser, with its cookies and its address.
#[derive(Clone)]
struct Browser {
    router: Router,
    cookies: Vec<(String, String)>,
    address: &'static str,
}

struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    fn message(&self) -> String {
        self.json()["message"].as_str().unwrap_or_default().into()
    }
}

impl Site {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            origin: ORIGIN.into(),
            listen: "127.0.0.1:0".parse().unwrap(),
            proxies: Proxies::default(),
            data: dir.path().into(),
        };
        let (stop, stopping) = watch::channel(false);
        let mut app = App::open(config, stopping).unwrap();
        let dist = dir.path().join("dist");
        std::fs::create_dir(&dist).unwrap();
        std::fs::write(dist.join("index.html"), "<head></head>").unwrap();
        app.assets = Assets::Folder(dist);
        let code = codes::new();
        app.store.offer_setup(codes::hash(&code)).await.unwrap();
        Self {
            app: Arc::new(app),
            code,
            stop,
            _dir: dir,
        }
    }

    fn browser(&self, address: &'static str) -> Browser {
        Browser {
            router: router(self.app.clone()),
            cookies: Vec::new(),
            address,
        }
    }

    /// The browser of the owner, after the setup.
    async fn owner(&self) -> Browser {
        let mut browser = self.browser("203.0.113.1");
        let answer = browser.set_up(&self.code, "ada").await;
        assert_eq!(
            answer.status,
            StatusCode::NO_CONTENT,
            "{}",
            answer.message()
        );
        browser
    }

    async fn member(&self, name: &str) -> Browser {
        let hash = self.app.passwords.hash(PASSWORD.into()).await.unwrap();
        self.app.store.add_member(name, &hash.unwrap()).await;
        let mut browser = self.browser("203.0.113.2");
        let answer = browser.sign_in(name, PASSWORD).await;
        assert_eq!(
            answer.status,
            StatusCode::NO_CONTENT,
            "{}",
            answer.message()
        );
        browser
    }

    async fn machine_of(&self, name: &str, key: u8) -> String {
        let account = self.app.store.account_by_name(name.into()).await.unwrap();
        let add = self
            .app
            .store
            .add_machine(account.unwrap().id, machine("desk", key), 1);
        match add.await.unwrap() {
            crate::store::Added::Machine(id) => id,
            full => panic!("{full:?}"),
        }
    }
}

impl Browser {
    async fn send(&mut self, method: &str, path: &str, body: Option<Value>) -> Answer {
        self.send_from(Some(ORIGIN), method, path, body).await
    }

    async fn send_from(
        &mut self,
        origin: Option<&str>,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Answer {
        let mut request = axum::http::Request::builder()
            .method(method)
            .uri(path)
            .header("x-forwarded-for", format!("9.9.9.9, {}", self.address));
        if let Some(origin) = origin {
            request = request.header("origin", origin);
        }
        if !self.cookies.is_empty() {
            let pairs = self.cookies.iter().map(|(k, v)| format!("{k}={v}"));
            request = request.header("cookie", pairs.collect::<Vec<_>>().join("; "));
        }
        if body.is_some() {
            request = request.header("content-type", "application/json");
        }
        let body = body.map_or(Body::empty(), |body| Body::from(body.to_string()));
        let mut request = request.body(body).unwrap();
        let proxy: SocketAddr = "172.18.0.2:1".parse().unwrap();
        request.extensions_mut().insert(ConnectInfo(proxy));
        let response = self.router.clone().oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        for cookie in parts.headers.get_all("set-cookie") {
            self.keep(cookie.to_str().unwrap());
        }
        Answer {
            status: parts.status,
            headers: parts.headers,
            body: to_bytes(body, usize::MAX).await.unwrap().into(),
        }
    }

    fn keep(&mut self, cookie: &str) {
        assert!(
            cookie.ends_with("; HttpOnly; Secure; SameSite=Strict"),
            "{cookie}"
        );
        let (name, rest) = cookie.split_once('=').unwrap();
        let (value, attributes) = rest.split_once(';').unwrap();
        assert!(name.starts_with("__Host-") && attributes.contains("Path=/;"));
        self.cookies.retain(|(known, _)| known != name);
        if !attributes.contains("Max-Age=0;") {
            self.cookies.push((name.into(), value.into()));
        }
    }

    async fn get(&mut self, path: &str) -> Answer {
        self.send("GET", path, None).await
    }

    async fn status(&mut self, method: &str, path: &str) -> StatusCode {
        self.send(method, path, None).await.status
    }

    async fn state(&mut self) -> Entry {
        serde_json::from_slice(&self.get("/api/state").await.body).unwrap()
    }

    async fn me(&mut self) -> Option<Me> {
        match self.state().await {
            Entry::SignedIn(me) => Some(me),
            _ => None,
        }
    }

    async fn set_up(&mut self, code: &str, name: &str) -> Answer {
        let form = json!({"code": code, "name": name, "password": PASSWORD, "browser": "Firefox"});
        self.send("POST", "/api/setup", Some(form)).await
    }

    async fn sign_in(&mut self, name: &str, password: &str) -> Answer {
        let form = json!({"name": name, "password": password, "browser": "Firefox"});
        self.send("POST", "/api/sign-in", Some(form)).await
    }
}

#[tokio::test]
async fn the_first_one_with_the_code_becomes_the_owner() {
    let site = Site::new().await;
    let mut stranger = site.browser("203.0.113.9");
    assert_eq!(stranger.state().await, Entry::Setup);
    let refused = stranger.set_up("0000-0000-0000", "eve").await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert!(refused.message().contains("code is wrong"));
    assert_eq!(
        stranger.set_up(&site.code, "é").await.status,
        StatusCode::BAD_REQUEST
    );

    let mut owner = site.owner().await;
    let me = owner.me().await.unwrap();
    assert_eq!((me.name.as_str(), me.role), ("ada", Role::Owner));
    assert_eq!(stranger.state().await, Entry::SignIn);
    let late = stranger.set_up(&site.code, "eve").await;
    assert!(late.message().contains("has an owner already"));
}

#[tokio::test]
async fn signing_in_and_out() {
    let site = Site::new().await;
    site.owner().await;
    let mut phone = site.browser("203.0.113.5");
    for (name, password) in [
        ("ada", "wrong"),
        ("eve", PASSWORD),
        ("", ""),
        ("a b", PASSWORD),
    ] {
        let answer = phone.sign_in(name, password).await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
        assert_eq!(answer.message(), "The name or the password is wrong.");
    }
    assert!(phone.sign_in("ADA", PASSWORD).await.status.is_success());
    let old = phone.clone();
    // The new session takes the place of the one before.
    assert!(phone.sign_in("ada", PASSWORD).await.status.is_success());
    assert!(phone.me().await.is_some() && old.clone().me().await.is_none());
    let sessions = phone.get("/api/sessions").await.json();
    assert_eq!(sessions.as_array().unwrap().len(), 2);
    assert_eq!(sessions[0]["current"], true);
    assert_eq!(sessions[1]["current"], false);

    let before = phone.clone();
    assert!(phone.status("POST", "/api/sign-out").await.is_success());
    assert_eq!(phone.state().await, Entry::SignIn);
    // Its token does not work any more either.
    assert!(before.clone().me().await.is_none());
    assert!(phone.status("POST", "/api/sign-out").await.is_success());
}

#[tokio::test]
async fn guessing_locks_the_stranger_out_and_not_the_owner() {
    let site = Site::new().await;
    let mut owner = site.owner().await;
    owner.status("POST", "/api/sign-out").await;
    let mut stranger = site.browser("203.0.113.66");
    for _ in 0..10 {
        let answer = stranger.sign_in("ada", "wrong").await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
    }
    let answer = stranger.sign_in("ada", PASSWORD).await;
    assert_eq!(answer.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(
        answer.message().contains("Try again in"),
        "{}",
        answer.message()
    );
    // The name is slowed for every stranger, wherever they are.
    let mut elsewhere = site.browser("198.51.100.1");
    let answer = elsewhere.sign_in("Ada", PASSWORD).await;
    assert_eq!(answer.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(owner.sign_in("ada", PASSWORD).await.status.is_success());
}

#[tokio::test]
async fn a_network_with_many_addresses_and_names_is_slowed_as_a_whole() {
    let site = Site::new().await;
    let mut owner = site.owner().await;
    owner.status("POST", "/api/sign-out").await;
    // From homes and with names that were each tried once.
    let network = [Key::SignInNetwork("2001:db8:1::".parse().unwrap())];
    for _ in 0..120 {
        site.app.limits.take(&network, now()).unwrap();
    }
    let mut stranger = site.browser("2001:db8:1:5::1");
    let answer = stranger.sign_in("ada", PASSWORD).await;
    assert_eq!(answer.status, StatusCode::TOO_MANY_REQUESTS);
    // Another network, and a browser that signed in before, wherever it is now.
    let mut elsewhere = site.browser("2001:db8:2:5::1");
    assert!(elsewhere.sign_in("ada", PASSWORD).await.status.is_success());
    owner.address = "2001:db8:1:5::1";
    assert!(owner.sign_in("ada", PASSWORD).await.status.is_success());
}

#[tokio::test]
async fn codes_are_not_guessed_for_long() {
    let site = Site::new().await;
    let mut stranger = site.browser("203.0.113.66");
    for _ in 0..30 {
        let answer = stranger.set_up("0000-0000-0000", "eve").await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN);
    }
    let answer = stranger.set_up(&site.code, "eve").await;
    assert_eq!(answer.status, StatusCode::TOO_MANY_REQUESTS);
    site.owner().await;
}

#[tokio::test]
async fn a_new_password_ends_the_other_sessions() {
    let site = Site::new().await;
    let mut owner = site.owner().await;
    let mut phone = site.browser("203.0.113.5");
    phone.sign_in("ada", PASSWORD).await;
    let mut change = async |current: &str, new: &str| {
        let form = json!({"current": current, "new": new});
        owner.send("POST", "/api/password", Some(form)).await
    };
    let wrong = change("wrong", "another long password").await;
    assert_eq!(wrong.message(), "The password is wrong.");
    assert_eq!(
        change(PASSWORD, "short").await.status,
        StatusCode::BAD_REQUEST
    );
    assert!(
        change(PASSWORD, "another long password")
            .await
            .status
            .is_success()
    );
    assert!(owner.me().await.is_some() && phone.me().await.is_none());
    assert!(!phone.sign_in("ada", PASSWORD).await.status.is_success());
    assert!(
        phone
            .sign_in("ada", "another long password")
            .await
            .status
            .is_success()
    );
}

#[tokio::test]
async fn the_code_of_reset_owner_replaces_the_password() {
    let site = Site::new().await;
    let mut owner = site.owner().await;
    let code = backup::reset_owner(&site.app.config.data).unwrap();
    let mut other = site.browser("203.0.113.5");
    let form = |code: &str| json!({"code": code, "password": "a brand new one", "browser": ""});
    let wrong = other.send("POST", "/api/reset", Some(form("AAAA"))).await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN);
    let right = other.send("POST", "/api/reset", Some(form(&code))).await;
    assert!(right.status.is_success());
    assert_eq!(other.me().await.unwrap().name, "ada");
    assert!(owner.me().await.is_none());
    let again = other.send("POST", "/api/reset", Some(form(&code))).await;
    assert_eq!(again.status, StatusCode::FORBIDDEN);
}

/// Every route that names something of an account. A new one belongs here.
#[tokio::test]
async fn an_account_finds_nothing_of_another() {
    let site = Site::new().await;
    let (mut ada, mut bob) = (site.owner().await, site.member("bob").await);
    let machine = site.machine_of("ada", 1).await;
    let bobs = site.machine_of("bob", 1).await;
    let ids = |answer: Answer| -> Vec<Value> {
        let list = match answer.json() {
            Value::Object(list) => list["machines"].clone(),
            list => list,
        };
        let list = list.as_array().unwrap().clone();
        list.into_iter().map(|entry| entry["id"].clone()).collect()
    };
    assert_eq!(ids(ada.get("/api/machines").await), [json!(machine)]);
    assert_eq!(ids(bob.get("/api/machines").await), [json!(bobs)]);
    let session = ids(ada.get("/api/sessions").await)[0].clone();
    assert!(!ids(bob.get("/api/sessions").await).contains(&session));

    for (theirs, missing) in [
        (format!("/api/machines/{machine}"), "/api/machines/mac_0"),
        (format!("/api/sessions/{session}"), "/api/sessions/999"),
    ] {
        let theirs = bob.send("DELETE", &theirs, None).await;
        let missing = bob.send("DELETE", missing, None).await;
        assert_eq!(theirs.status, StatusCode::NOT_FOUND);
        assert_eq!(theirs.body, missing.body);
    }
    assert!(ada.me().await.is_some());
    let own = format!("/api/machines/{machine}");
    assert_eq!(ada.status("DELETE", &own).await, StatusCode::NO_CONTENT);
    assert_eq!(ids(bob.get("/api/machines").await), [json!(bobs)]);
}

#[tokio::test]
async fn strangers_and_members_are_kept_out() {
    let site = Site::new().await;
    let mut ada = site.owner().await;
    let mut bob = site.member("bob").await;
    let mut stranger = site.browser("203.0.113.9");
    for (method, path) in [
        ("GET", "/api/sessions"),
        ("DELETE", "/api/sessions/1"),
        ("GET", "/api/machines"),
        ("DELETE", "/api/machines/mac_1"),
        ("GET", "/api/links/0000-0000"),
        ("POST", "/api/links/0000-0000"),
        ("GET", "/api/settings"),
        ("PUT", "/api/settings"),
        ("DELETE", "/api/restored"),
        ("POST", "/api/password"),
    ] {
        let status = stranger.status(method, path).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
    let save = json!({"machines_per_account": 3});
    for (method, path) in [
        ("GET", "/api/settings"),
        ("PUT", "/api/settings"),
        ("DELETE", "/api/restored"),
    ] {
        let answer = bob.send(method, path, Some(save.clone())).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{method} {path}");
    }
    let saved = ada.send("PUT", "/api/settings", Some(save.clone())).await;
    assert!(saved.status.is_success());
    assert_eq!(ada.get("/api/settings").await.json(), save);
    let none = json!({"machines_per_account": 0});
    let refused = ada.send("PUT", "/api/settings", Some(none)).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);

    let bob_id = site.app.store.account_by_name("bob".into()).await.unwrap();
    let off = site.app.store.set_disabled(bob_id.unwrap().id, true, 1);
    assert!(off.await.unwrap());
    assert_eq!(bob.state().await, Entry::SignIn);
    let refused = bob.sign_in("bob", PASSWORD).await;
    assert!(refused.message().contains("disabled this account"));
}

#[tokio::test]
async fn other_sites_cannot_write() {
    let site = Site::new().await;
    let mut ada = site.owner().await;
    for origin in [
        None,
        Some("null"),
        Some("https://evil.example"),
        Some("http://connect.example.com"),
        Some("https://connect.example.com.evil.example"),
    ] {
        let answer = ada.send_from(origin, "POST", "/api/sign-out", None).await;
        assert_eq!(answer.status, StatusCode::FORBIDDEN, "{origin:?}");
        assert!(answer.message().contains(ORIGIN));
    }
    assert!(ada.me().await.is_some());
}

#[tokio::test]
async fn the_page_knows_who_serves_it() {
    let site = Site::new().await;
    let mut browser = site.browser("203.0.113.9");
    for path in ["/", "/settings", "/m/mac_1/t/thr_1", "/add"] {
        let page = browser.get(path).await;
        let html = String::from_utf8(page.body).unwrap();
        assert_eq!(html, "<head><meta name=\"rustycrew-connect\" /></head>");
        let policy = page.headers["content-security-policy"].to_str().unwrap();
        assert!(policy.contains("form-action 'none'"));
        assert_eq!(page.headers["x-content-type-options"], "nosniff");
    }
    let health = browser.get("/healthz").await;
    assert_eq!(
        (health.status, &health.body[..]),
        (StatusCode::OK, &b"ok"[..])
    );
    for path in ["/api/nothing", "/link/nothing"] {
        assert_eq!(browser.status("GET", path).await, StatusCode::NOT_FOUND);
    }
    let refused = browser.status("POST", "/").await;
    assert_eq!(refused, StatusCode::METHOD_NOT_ALLOWED);
    let garbage = browser.send("POST", "/api/sign-in", Some(json!([]))).await;
    assert!(garbage.message().contains("Reload"));
}

#[test]
fn cookies_are_found_by_their_whole_name() {
    let mut headers = HeaderMap::new();
    headers.append("cookie", "xa=1; a=2; b".parse().unwrap());
    headers.append("cookie", "c=3=4".parse().unwrap());
    assert_eq!(cookie(&headers, "a"), Some("2"));
    assert_eq!(cookie(&headers, "c"), Some("3=4"));
    assert_eq!(cookie(&headers, "b"), None);
}
