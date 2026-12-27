//! With a fake Codex and a fake Anthropic: no test reaches a real account.

use super::*;
use crate::api::harness::{World, fake_agent};
use axum::{
    Router,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri},
};
use rustycrew_proto::rpc::{Rpc, UsageReset, UsageResets};
use std::collections::{BTreeMap, VecDeque};

const TOKEN: &str = "test-token-not-a-real-one";

async fn codex(world: &World, env: &[(&str, &str)]) {
    let home = world.dir.path().join("codex");
    let mut env: BTreeMap<String, String> = env
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    env.insert("RUSTYCREW_FAKE_HOME".into(), home.to_str().unwrap().into());
    let agent = AgentSettings {
        driver: Some(Driver::Codex),
        command: fake_agent().into(),
        env,
        ..AgentSettings::default()
    };
    world
        .set(|settings| {
            settings.agents.insert("cx".into(), agent);
        })
        .await;
}

/// What the fake Codex was asked to use.
fn asked(world: &World) -> Vec<Value> {
    let log = std::fs::read_to_string(world.dir.path().join("codex/resets.log"));
    let log = log.unwrap_or_default();
    log.lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

const TWO: &str = r#"{"availableCount":2,"credits":[
    {"id":"late","status":"available","title":"Full reset","expiresAt":2000000000},
    {"id":"soon","status":"available","expiresAt":1900000000},
    {"id":"gone","status":"redeemed"}]}"#;

#[tokio::test]
async fn codex_resets_are_listed_and_one_is_used_per_look() {
    let world = World::new().await;
    codex(&world, &[("RUSTYCREW_FAKE_RESETS", TWO)]).await;
    let (app, cx) = (&world.app, AgentId::from("cx"));
    // Nothing is used that no look has named.
    let early = consume(app, &cx, "soon".into()).await;
    assert_eq!(early.unwrap_err().code, ErrorCode::Conflict);

    let found = list(app, &cx).await.unwrap();
    let ids: Vec<_> = found.options.iter().map(|o| o.credit.as_str()).collect();
    assert_eq!(ids, ["soon", "late"]);
    assert_eq!(found.options[0].label, "Usage limit reset");
    assert_eq!(found.options[0].expires_at, Some(1_900_000_000_000));
    assert!(asked(&world).is_empty(), "looking uses nothing");

    let other = consume(app, &cx, "gone".into()).await;
    assert_eq!(other.unwrap_err().code, ErrorCode::Conflict);
    let used = consume(app, &cx, "soon".into()).await;
    assert_eq!(used, Ok(ResetOutcome::Reset));
    assert_eq!(asked(&world)[0]["creditId"], "soon");
    // A second press, or a second device with an old list, spends nothing.
    let again = consume(app, &cx, "soon".into()).await;
    assert_eq!(again.unwrap_err().code, ErrorCode::Conflict);
    assert_eq!(asked(&world).len(), 1);
}

#[tokio::test]
async fn an_unanswered_reset_is_asked_again_with_the_same_key() {
    let world = World::new().await;
    let env = [
        ("RUSTYCREW_FAKE_RESETS", r#"{"availableCount":1}"#),
        ("RUSTYCREW_FAKE_RESET_OUTCOME", "die"),
    ];
    codex(&world, &env).await;
    let (app, cx) = (&world.app, AgentId::from("cx"));
    let found = list(app, &cx).await.unwrap();
    assert_eq!(found.options[0].credit, "");
    assert_eq!(found.options[0].count, 1);
    for _ in 0..2 {
        let failed = consume(app, &cx, String::new()).await.unwrap_err();
        assert!(failed.message.contains("could not be confirmed"));
        // Looking again in between forgets nothing about the request.
        list(app, &cx).await.unwrap();
    }
    let asked = asked(&world);
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0]["idempotencyKey"], asked[1]["idempotencyKey"]);
    assert!(asked[0].get("creditId").is_none());
}

#[tokio::test]
async fn accounts_without_resets_say_so() {
    let world = World::new().await;
    let (app, cx) = (&world.app, AgentId::from("cx"));
    codex(&world, &[]).await;
    assert!(list(app, &cx).await.unwrap().none.is_some());
    codex(
        &world,
        &[("RUSTYCREW_FAKE_RESETS", r#"{"availableCount":0}"#)],
    )
    .await;
    assert!(list(app, &cx).await.unwrap().none.is_some());
    assert!(list(app, &"nope".into()).await.is_err());
}

/// Method, address, headers and body of a request.
type Asked = (Method, String, HeaderMap, String);

/// Everything the fake Anthropic was asked, and what it answers next.
#[derive(Clone, Default)]
struct Fake {
    seen: Arc<Mutex<Vec<Asked>>>,
    answers: Arc<Mutex<VecDeque<(u16, Value)>>>,
}

async fn answer(
    State(fake): State<Fake>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, String) {
    let uri = uri.to_string();
    fake.seen.lock().unwrap().push((method, uri, headers, body));
    let next = fake.answers.lock().unwrap().pop_front();
    let (status, body) = next.unwrap_or((500, Value::Null));
    (StatusCode::from_u16(status).unwrap(), body.to_string())
}

/// A world whose `claude` entry is signed in to a fake Anthropic.
async fn anthropic() -> (World, Fake) {
    let fake = Fake::default();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new().fallback(answer).with_state(fake.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let world = World::configured(Default::default(), |config| config.anthropic = base).await;
    let home = world.dir.path().join("claude");
    std::fs::create_dir_all(&home).unwrap();
    let credentials = json!({ "claudeAiOauth": { "accessToken": TOKEN } });
    std::fs::write(home.join(".credentials.json"), credentials.to_string()).unwrap();
    let account = json!({ "oauthAccount": { "organizationUuid": "org-1" } });
    std::fs::write(home.join(".claude.json"), account.to_string()).unwrap();
    signed_in(&world, &[]).await;
    (world, fake)
}

async fn signed_in(world: &World, more: &[(&str, &str)]) {
    let home = world.dir.path().join("claude");
    let mut env = BTreeMap::from([(
        "CLAUDE_CONFIG_DIR".to_owned(),
        home.to_str().unwrap().to_owned(),
    )]);
    env.extend(more.iter().map(|(n, v)| ((*n).to_owned(), (*v).to_owned())));
    let agent = AgentSettings {
        driver: Some(Driver::Claude),
        command: fake_agent().into(),
        env,
        ..AgentSettings::default()
    };
    world
        .set(|settings| {
            settings.claude_resets = true;
            settings.agents.insert("claude".into(), agent);
        })
        .await;
}

fn grants() -> Value {
    json!({ "cedar_ember": { "eligible": true, "next_grant_id": "g_1", "grants": [
        { "id": "g_1", "resets_left": 2, "usable_now": true, "type": "session" },
        { "id": "g_2", "resets_left": 1, "usable_now": true, "clears": ["seven_day"],
          "ends_at": "2999-01-01T00:00:00Z" },
        { "id": "old", "resets_left": 1, "usable_now": true, "ends_at": "2000-01-01T00:00:00Z" },
        { "id": "paused", "resets_left": 1, "usable_now": true, "paused": true },
        { "id": "../x", "resets_left": 1, "usable_now": true },
        { "id": "none", "resets_left": 0, "usable_now": true },
    ]}})
}

// The sign-in of macOS is in the Keychain.
#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn claude_is_only_asked_when_the_setting_allows_it() {
    let (world, fake) = anthropic().await;
    let (app, claude) = (&world.app, AgentId::from("claude"));
    world.set(|settings| settings.claude_resets = false).await;
    assert!(list(app, &claude).await.unwrap().off);
    assert!(consume(app, &claude, "g_1".into()).await.is_err());
    assert!(fake.seen.lock().unwrap().is_empty());

    world.set(|settings| settings.claude_resets = true).await;
    // Another sign-in than the file: nothing is read or sent.
    signed_in(&world, &[("ANTHROPIC_BASE_URL", "http://127.0.0.1:1")]).await;
    assert!(list(app, &claude).await.unwrap().none.is_some());
    assert!(fake.seen.lock().unwrap().is_empty());
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn claude_resets_are_listed_and_used_once() {
    let (world, fake) = anthropic().await;
    let (app, claude) = (&world.app, AgentId::from("claude"));
    fake.answers.lock().unwrap().extend([
        (200, grants()),
        // Unknown: the same request again.
        (200, json!({ "result": "unavailable" })),
        (503, Value::Null),
        (200, json!({ "result": "reset" })),
    ]);
    let found = list(app, &claude).await.unwrap();
    let options: Vec<_> = found
        .options
        .iter()
        .map(|o| (o.credit.as_str(), o.label.as_str(), o.count))
        .collect();
    assert_eq!(
        options,
        [("g_1", "5-hour reset", 2), ("g_2", "Weekly reset", 1)]
    );
    for _ in 0..2 {
        let unsure = consume(app, &claude, "g_1".into()).await.unwrap_err();
        assert!(!unsure.message.contains(TOKEN));
    }
    let used = consume(app, &claude, "g_1".into()).await;
    assert_eq!(used, Ok(ResetOutcome::Reset));
    assert!(consume(app, &claude, "g_1".into()).await.is_err());

    let seen = fake.seen.lock().unwrap();
    assert_eq!(seen.len(), 4);
    assert_eq!(seen[0].0, Method::GET);
    assert_eq!(seen[0].1, "/api/oauth/usage?cedar_ember=1&skip_spend=1");
    assert_eq!(seen[0].2["authorization"], format!("Bearer {TOKEN}"));
    let bodies: Vec<Value> = seen[1..]
        .iter()
        .map(|(method, path, _, body)| {
            assert_eq!(method, Method::POST);
            assert_eq!(path, "/api/organizations/org-1/reset_rate_limits");
            serde_json::from_str(body).unwrap()
        })
        .collect();
    assert_eq!(bodies[0]["grant_id"], "g_1");
    assert_eq!(bodies[0]["program"], "cedar_ember");
    assert!(
        bodies
            .iter()
            .all(|b| b["request_id"] == bodies[0]["request_id"])
    );
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn refusals_of_anthropic_are_told_without_the_token() {
    let (world, fake) = anthropic().await;
    let (app, claude) = (&world.app, AgentId::from("claude"));
    for (status, said) in [(401, "Sign in"), (429, "Try again"), (500, "HTTP 500")] {
        let echo = json!({ "error": TOKEN });
        fake.answers.lock().unwrap().push_back((status, echo));
        let refused = list(app, &claude).await.unwrap_err().message;
        assert!(
            refused.contains(said) && !refused.contains(TOKEN),
            "{refused}"
        );
    }
    for block in [
        Value::Null,
        json!({ "eligible": false }),
        json!({ "eligible": true }),
    ] {
        let answer = json!({ "cedar_ember": block });
        fake.answers.lock().unwrap().push_back((200, answer));
        assert!(list(app, &claude).await.unwrap().none.is_some());
    }
}

#[cfg(not(target_os = "macos"))]
#[tokio::test]
async fn a_refusal_after_a_lost_answer_keeps_the_request_id() {
    let (world, fake) = anthropic().await;
    let (app, claude) = (&world.app, AgentId::from("claude"));
    fake.answers.lock().unwrap().extend([
        (200, grants()),
        (503, Value::Null),
        // Says nothing about the first attempt.
        (429, Value::Null),
        (200, json!({ "result": "already_used" })),
    ]);
    list(app, &claude).await.unwrap();
    // What a server that starts again would find.
    let disk = rustycrew_store::Store::open(&app.config.database()).unwrap();
    let folder = world.dir.path().join("claude");
    let slot = format!("CLAUDE_CONFIG_DIR={} g_1", folder.display());
    let mut noted = Vec::new();
    for _ in 0..2 {
        let failed = consume(app, &claude, "g_1".into()).await.unwrap_err();
        assert!(!failed.message.contains(TOKEN));
        noted.push(disk.reset_request(&slot).await.unwrap());
    }
    assert!(noted[0].is_some() && noted[0] == noted[1], "{noted:?}");
    let done = consume(app, &claude, "g_1".into()).await;
    assert_eq!(done, Ok(ResetOutcome::AlreadyRedeemed));
    assert_eq!(disk.reset_request(&slot).await.unwrap(), None);
    let seen = fake.seen.lock().unwrap();
    let ids: Vec<Value> = seen[1..]
        .iter()
        .map(|(_, _, _, body)| serde_json::from_str::<Value>(body).unwrap()["request_id"].take())
        .collect();
    assert_eq!(ids.len(), 3);
    assert!(ids.iter().all(|id| *id == ids[0]), "{ids:?}");
    assert!(uuid::Uuid::parse_str(ids[0].as_str().unwrap()).is_ok());
    let agents = seen.iter().map(|(_, _, headers, _)| &headers["user-agent"]);
    let agents: Vec<_> = agents.collect();
    assert!(agents.windows(2).all(|two| two[0] == two[1]), "{agents:?}");
}

#[tokio::test]
async fn read_only_devices_neither_look_for_resets_nor_use_them() {
    let world = World::new().await;
    codex(&world, &[("RUSTYCREW_FAKE_RESETS", TWO)]).await;
    let look = || UsageResets { agent: "cx".into() };
    let spend = || UsageReset {
        agent: "cx".into(),
        credit: "soon".into(),
    };
    assert!(look().into_call().needs_full_access());
    assert!(spend().into_call().needs_full_access());
    // Through the calls of a device.
    assert_eq!(world.call(look()).await.unwrap().options.len(), 2);
    assert_eq!(world.call(spend()).await, Ok(ResetOutcome::Reset));
}
