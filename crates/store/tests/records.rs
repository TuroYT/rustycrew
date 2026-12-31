mod common;

use common::*;
use rustycrew_proto::*;
use rustycrew_store::{ConnectAccount, Credential, KnownAgent, PairingCode, ScheduleMaker, Store};
use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU32, Ordering},
};

const DAY: i64 = 24 * 60 * 60 * 1000;

fn approval(id: &str, thread: &str, at: i64) -> Request {
    Request {
        id: id.into(),
        thread_id: thread.into(),
        turn_id: "u1".into(),
        item_id: Some("tool".into()),
        created_at: at,
        body: RequestBody::Approval {
            tool: "Bash".into(),
            kind: ToolKind::Command,
            title: "rm -rf build".into(),
            reason: None,
            input: serde_json::json!({"command": "rm -rf build"}),
            changes: vec![],
            can_allow_session: true,
            can_allow_project: true,
        },
    }
}

fn queued(id: &str, text: &str, attachments: Vec<Attachment>) -> QueuedMessage {
    QueuedMessage {
        id: id.into(),
        text: text.into(),
        attachments,
        comments: vec![],
        fresh: true,
        created_at: 5,
    }
}

#[tokio::test]
async fn requests_save_update_and_delete() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    let s = &fx.store;
    s.request_save(&approval("r1", "t", 1)).await.unwrap();
    s.request_save(&approval("r2", "t", 2)).await.unwrap();
    let mut changed = approval("r1", "t", 1);
    changed.body = RequestBody::Questions {
        questions: vec![Question {
            id: "q".into(),
            header: "h".into(),
            text: "t".into(),
            options: vec![QuestionOption {
                label: "a".into(),
                description: String::new(),
            }],
            multiple: false,
            allow_other: true,
        }],
    };
    s.request_save(&changed).await.unwrap();
    assert_eq!(
        s.requests(&t).await.unwrap(),
        vec![changed, approval("r2", "t", 2)]
    );
    s.request_delete(&"r1".into()).await.unwrap();
    s.request_delete(&"r1".into()).await.unwrap();
    assert_eq!(s.requests(&t).await.unwrap().len(), 1);
    assert!(s.requests(&"other".into()).await.unwrap().is_empty());
    assert!(s.request_save(&approval("r3", "ghost", 3)).await.is_err());
}

#[tokio::test]
async fn the_queue_keeps_its_order_and_is_replaced_whole() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    let s = &fx.store;
    let pic = attachment("pic");
    s.queue_set(
        &t,
        vec![
            queued("b", "second?", vec![]),
            queued("a", "first?", vec![pic.clone()]),
            queued("c", "third", vec![]),
        ],
    )
    .await
    .unwrap();
    let ids: Vec<_> = s
        .queue(&t)
        .await
        .unwrap()
        .iter()
        .map(|m| m.id.to_string())
        .collect();
    assert_eq!(ids, ["b", "a", "c"], "the order given, not the id order");
    assert_eq!(s.queue(&t).await.unwrap()[1].attachments, vec![pic]);

    s.queue_set(&t, vec![queued("c", "edited", vec![])])
        .await
        .unwrap();
    let left = s.queue(&t).await.unwrap();
    assert_eq!((left.len(), left[0].text.as_str()), (1, "edited"));
    s.queue_set(&t, vec![]).await.unwrap();
    assert!(s.queue(&t).await.unwrap().is_empty());
    s.queue_set(&t, vec![]).await.unwrap();

    s.queue_set(&t, vec![queued("keep", "kept", vec![])])
        .await
        .unwrap();
    let dup = s
        .queue_set(&t, vec![queued("x", "1", vec![]), queued("x", "2", vec![])])
        .await;
    assert!(dup.is_err());
    let after = s.queue(&t).await.unwrap();
    assert_eq!(after.len(), 1, "a failed replacement leaves the old queue");
    assert_eq!(after[0].id.as_str(), "keep");
}

#[tokio::test]
async fn keys_are_claimed_once_per_thread_and_forgotten_after_seven_days() {
    let fx = with_thread().await;
    let s = &fx.store;
    s.thread_save(&thread("t2", "p")).await.unwrap();
    let (t, t2): (ThreadId, ThreadId) = ("t".into(), "t2".into());
    assert!(s.claim_key(&t, "k", 1_000).await.unwrap());
    assert!(!s.claim_key(&t, "k", 1_001).await.unwrap());
    assert!(
        s.claim_key(&t2, "k", 1_001).await.unwrap(),
        "keys are per thread"
    );
    assert!(s.claim_key(&t, "other", 1_002).await.unwrap());
    assert!(
        s.claim_key(&t, "", 1_003).await.unwrap(),
        "an empty key is a key"
    );

    let just_under = 1_000 + 7 * DAY;
    assert!(
        !s.claim_key(&t, "k", just_under).await.unwrap(),
        "still kept at exactly seven days"
    );
    assert!(
        s.claim_key(&t, "k", just_under + 1).await.unwrap(),
        "forgotten one millisecond later"
    );
    assert!(
        !s.claim_key(&t, "k", just_under + 2).await.unwrap(),
        "and claimed again from there"
    );
    assert!(
        s.claim_key(&t, "early", i64::MIN).await.unwrap(),
        "no overflow on odd clocks"
    );
}

#[tokio::test]
async fn attachments_keep_their_order_and_are_pruned_when_unused() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    let s = &fx.store;
    for (id, at) in [("a", 10), ("b", 20), ("c", 30), ("d", 5)] {
        s.attachment_add(&attachment(id), at).await.unwrap();
    }
    let got = s
        .attachments(&["c".into(), "missing".into(), "a".into(), "c".into()])
        .await
        .unwrap();
    assert_eq!(
        got.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(),
        ["c", "a", "c"]
    );
    assert_eq!(got[0], attachment("c"));
    assert!(s.attachments(&[]).await.unwrap().is_empty());

    s.turn_save(&turn("t", "u1", 1)).await.unwrap();
    let body = ItemBody::User {
        text: "see".into(),
        attachments: vec![attachment("a")],
        comments: vec![],
        fresh: false,
        state: MessageState::Sent,
    };
    s.items_save(&t, vec![item("m", Some("u1"), 1, body)])
        .await
        .unwrap();
    s.queue_set(&t, vec![queued("q", "later", vec![attachment("b")])])
        .await
        .unwrap();

    assert!(
        s.attachments_prune(5).await.unwrap().is_empty(),
        "d was created at 5, not before"
    );
    assert_eq!(
        s.attachments_prune(6).await.unwrap(),
        vec![AttachmentId::from("d")]
    );
    assert!(
        s.attachments_prune(1_000).await.unwrap() == vec![AttachmentId::from("c")],
        "a and b are in use"
    );
    assert_eq!(
        s.attachments(&["a".into(), "b".into(), "c".into(), "d".into()])
            .await
            .unwrap()
            .len(),
        2
    );

    s.queue_set(&t, vec![]).await.unwrap();
    assert_eq!(
        s.attachments_prune(1_000).await.unwrap(),
        vec![AttachmentId::from("b")]
    );
    s.items_save(&t, vec![user("m", Some("u1"), 1, "no attachment now")])
        .await
        .unwrap();
    assert_eq!(
        s.attachments_prune(1_000).await.unwrap(),
        vec![AttachmentId::from("a")]
    );
    assert!(s.attachments_prune(i64::MAX).await.unwrap().is_empty());
}

#[tokio::test]
async fn attachments_freed_by_a_revert_live_as_long_as_a_new_upload() {
    let fx = with_thread().await;
    let (s, t) = (&fx.store, ThreadId::from("t"));
    for id in ["kept", "freed", "unsent"] {
        s.attachment_add(&attachment(id), 5).await.unwrap();
    }
    for (ordinal, id) in [(1, "kept"), (2, "freed")] {
        let turn_id = format!("u{ordinal}");
        s.turn_save(&turn("t", &turn_id, ordinal)).await.unwrap();
        let body = ItemBody::User {
            text: "look".into(),
            attachments: vec![attachment(id)],
            comments: vec![],
            fresh: false,
            state: MessageState::Sent,
        };
        let message = item(id, Some(&turn_id), i64::from(ordinal), body);
        s.items_save(&t, vec![message]).await.unwrap();
    }
    s.truncate(&t, 2, 1_000).await.unwrap();
    assert_eq!(
        s.attachments_prune(1_000).await.unwrap(),
        vec![AttachmentId::from("unsent")],
    );
    assert_eq!(
        s.attachments_prune(1_001).await.unwrap(),
        vec![AttachmentId::from("freed")],
    );
}

#[tokio::test]
async fn pruning_returns_ids_oldest_first() {
    let fx = fixture();
    for (id, at) in [("z", 1), ("y", 2), ("x", 3)] {
        fx.store.attachment_add(&attachment(id), at).await.unwrap();
    }
    let ids: Vec<_> = fx
        .store
        .attachments_prune(10)
        .await
        .unwrap()
        .iter()
        .map(|i| i.to_string())
        .collect();
    assert_eq!(ids, ["z", "y", "x"]);
}

#[tokio::test]
async fn an_attachment_added_twice_is_one_attachment() {
    let fx = fixture();
    let mut a = attachment("a");
    fx.store.attachment_add(&a, 1).await.unwrap();
    a.size = u64::MAX;
    fx.store.attachment_add(&a, 2).await.unwrap();
    let got = fx.store.attachments(&["a".into()]).await.unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(
        got[0].size,
        i64::MAX as u64,
        "sizes beyond the database range are capped"
    );
}

#[tokio::test]
async fn known_agents_are_replaced_and_leave_the_settings_alone() {
    let fx = fixture();
    let s = &fx.store;
    assert_eq!(s.known_agents().await.unwrap(), []);
    let known = KnownAgent {
        id: "claude".into(),
        driver: Driver::Claude,
        command: "claude".into(),
        args: Vec::new(),
        models: Vec::new(),
        default_model: Some("haïku".into()),
    };
    s.known_agents_save(vec![known.clone()]).await.unwrap();
    assert_eq!(s.known_agents().await.unwrap(), [known]);
    assert_eq!(s.settings().await.unwrap(), Settings::default());
    s.known_agents_save(Vec::new()).await.unwrap();
    assert_eq!(s.known_agents().await.unwrap(), []);
}

#[tokio::test]
async fn settings_default_then_round_trip() {
    let fx = fixture();
    let s = &fx.store;
    assert_eq!(s.settings().await.unwrap(), Settings::default());
    let mut settings = Settings {
        branch_prefix: "x/".into(),
        writer: Some(WriterConfig {
            agent: "codex".into(),
            model: None,
        }),
        keybindings: BTreeMap::from([("palette.open".to_owned(), "mod+k".to_owned())]),
        agents: BTreeMap::from([(
            AgentId::from("mine"),
            AgentSettings {
                driver: Some(Driver::Acp),
                command: "my-agent".into(),
                ..Default::default()
            },
        )]),
        ..Default::default()
    };
    s.settings_save(&settings).await.unwrap();
    assert_eq!(s.settings().await.unwrap(), settings);
    settings.branch_prefix = String::new();
    s.settings_save(&settings).await.unwrap();
    assert_eq!(s.settings().await.unwrap().branch_prefix, "");
}

fn schedule(id: &str, name: &str) -> Schedule {
    Schedule {
        id: id.into(),
        spec: ScheduleSpec {
            name: name.into(),
            prompt: "run the tests".into(),
            recurrence: Recurrence::Daily {
                hour: 7,
                minute: 30,
                weekdays: vec![0, 4],
            },
            target: ScheduleTarget::NewThread {
                project_id: "p".into(),
                config: config(),
                workspace: WorkspaceKind::Worktree,
            },
            enabled: true,
            time_zone: Some("Europe/Paris".into()),
        },
        next_run_at: Some(99),
        last_run_at: None,
        last_thread_id: None,
        last_error: Some("boom".into()),
        last_status: RunStatus::Failed,
    }
}

#[tokio::test]
async fn schedules_keep_creation_order_across_edits() {
    let fx = fixture();
    let s = &fx.store;
    assert!(s.schedules().await.unwrap().is_empty());
    s.schedule_save(&schedule("b", "second")).await.unwrap();
    s.schedule_save(&schedule("a", "first")).await.unwrap();
    s.schedule_save(&schedule("b", "second, edited"))
        .await
        .unwrap();
    let all = s.schedules().await.unwrap();
    assert_eq!(
        all.iter().map(|x| x.spec.name.as_str()).collect::<Vec<_>>(),
        ["second, edited", "first"]
    );
    assert_eq!(all[1], schedule("a", "first"));
    s.schedule_delete(&"b".into()).await.unwrap();
    s.schedule_delete(&"b".into()).await.unwrap();
    assert_eq!(s.schedules().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_schedule_keeps_its_maker_until_somebody_else_saves_it() {
    let fx = fixture();
    let s = &fx.store;
    let maker = ScheduleMaker {
        thread_id: "t".into(),
        mode: PermissionMode::AcceptEdits,
        plan: true,
    };
    let id = "a".into();
    assert_eq!(s.schedule_maker(&id).await.unwrap(), None);
    s.schedule_save_by(&schedule("a", "one"), Some(&maker))
        .await
        .unwrap();
    s.schedule_save(&schedule("a", "two")).await.unwrap();
    assert_eq!(s.schedule_maker(&id).await.unwrap(), Some(maker));
    s.schedule_save_by(&schedule("a", "three"), None)
        .await
        .unwrap();
    assert_eq!(s.schedule_maker(&id).await.unwrap(), None);
    assert_eq!(s.schedules().await.unwrap()[0].spec.name, "three");
}

fn code(hash: &str, access: Access, expires_at: i64, created_by: Option<&str>) -> PairingCode {
    PairingCode {
        hash: hash.into(),
        psk: [7; 32],
        access,
        expires_at,
        created_by: created_by.map(Into::into),
    }
}

fn token(hash: &str) -> Credential {
    Credential::Token(hash.into())
}

/// Pairs a new device with a code and returns the access it got.
async fn take(store: &Store, code: &str, now: i64) -> Option<Access> {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let id = format!("new-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    let paired = store.pair(code, &device(&id, now), token(&id), now).await;
    paired.unwrap().map(|paired| paired.device.access)
}

#[tokio::test]
async fn pairing_codes_work_once_and_expire() {
    let fx = fixture();
    let s = &fx.store;
    let add = async |hash, access, expires| {
        s.pairing_add(code(hash, access, expires, None))
            .await
            .unwrap();
    };
    add("a", Access::ReadOnly, 1_000).await;
    add("b", Access::Full, 2_000).await;
    assert_eq!(take(s, "nope", 0).await, None);
    let valid = Some(Access::ReadOnly);
    assert_eq!(take(s, "a", 999).await, valid, "just before it expires");
    assert_eq!(take(s, "a", 999).await, None, "used");
    assert_eq!(take(s, "b", 2_000).await, None, "expired at its time");
    assert_eq!(take(s, "b", 0).await, None, "an expired code is gone");
    assert_eq!(s.devices().await.unwrap().len(), 1, "no code, no device");

    add("c", Access::Full, 5_000).await;
    add("old", Access::Full, 10).await;
    assert_eq!(take(s, "c", 4_999).await, Some(Access::Full));
    assert_eq!(take(s, "old", 0).await, None, "forgotten with the use of c");
}

#[tokio::test]
async fn only_valid_codes_give_their_key() {
    let fx = fixture();
    let s = &fx.store;
    assert_eq!(s.pairing_keys(0).await.unwrap(), []);
    for (hash, expires_at) in [("a", 10), ("b", 11), ("c", 12)] {
        let code = code(hash, Access::Full, expires_at, None);
        assert!(!format!("{code:?}").contains("7, 7"), "a key is not logged");
        s.pairing_add(code).await.unwrap();
    }
    assert!(take(s, "c", 5).await.is_some());
    let valid = [("b".to_owned(), [7; 32])];
    assert_eq!(s.pairing_keys(10).await.unwrap(), valid);
    assert_eq!(s.pairing_keys(11).await.unwrap(), []);
}

#[tokio::test]
async fn pairing_codes_go_with_the_device_that_made_them() {
    let fx = fixture();
    let s = &fx.store;
    for id in ["a", "b"] {
        s.device_add(&device(id, 1), token(id)).await.unwrap();
        let code = code(id, Access::Full, 100, Some(id));
        s.pairing_add(code).await.unwrap();
    }
    let own = code("machine", Access::Full, 100, None);
    s.pairing_add(own).await.unwrap();
    s.device_delete(&"a".into()).await.unwrap();
    assert_eq!(take(s, "a", 1).await, None);
    // A call that was already running when the device went away.
    let late = code("late", Access::Full, 100, Some("a"));
    assert!(s.pairing_add(late).await.is_err());
    assert_eq!(take(s, "late", 1).await, None);
    for kept in ["b", "machine"] {
        assert_eq!(take(s, kept, 1).await, Some(Access::Full), "{kept}");
    }
    let approved_by: Vec<_> = (s.devices().await.unwrap().into_iter())
        .map(|device| device.approved_by)
        .collect();
    assert_eq!(approved_by, [None, Some("b".into()), None]);
}

#[tokio::test]
async fn a_device_with_a_key_is_found_by_it_alone() {
    let fx = fixture();
    let s = &fx.store;
    let key = |byte| Credential::Key(vec![byte; 65]);
    let mut phone = device("phone", 1_000);
    phone.client = ClientKind::App;
    let app = code("a", Access::ReadOnly, 5_000, None);
    s.pairing_add(app.clone()).await.unwrap();
    let paired = s.pair("a", &phone, key(1), 1_000).await.unwrap().unwrap();
    assert_eq!(paired.replaced, None);
    assert_eq!(paired.device.access, Access::ReadOnly);

    assert_eq!(s.device_by(key(2), 1_000).await.unwrap(), None);
    let found = s.device_by(key(1), 2_000).await.unwrap().unwrap();
    assert_eq!(found.client, ClientKind::App);
    assert_eq!((found.id.as_str(), found.last_seen_at), ("phone", 2_000));
    let idle = 2_000 + 30 * DAY;
    assert_eq!(s.device_by(key(1), idle + 1).await.unwrap(), None, "idle");

    // The same key again ends its first approval, and the codes that one made.
    let made = code("made", Access::Full, 5_000, Some("phone"));
    s.pairing_add(made).await.unwrap();
    s.pairing_add(app).await.unwrap();
    let again = s.pair("a", &device("again", 1), key(1), 3_000).await;
    assert_eq!(again.unwrap().unwrap().replaced, Some("phone".into()));
    assert_eq!(s.devices().await.unwrap().len(), 1);
    assert_eq!(take(s, "made", 3_000).await, None);
}

fn device(id: &str, at: i64) -> Device {
    Device {
        id: id.into(),
        name: format!("Phone {id}"),
        access: Access::Full,
        created_at: at,
        last_seen_at: at,
        current: false,
        client: ClientKind::Browser,
        approved_by: None,
    }
}

#[tokio::test]
async fn devices_are_found_by_token_and_idle_ones_are_refused() {
    let fx = fixture();
    let s = &fx.store;
    s.device_add(&device("d1", 1_000), token("tok-1"))
        .await
        .unwrap();
    let mut readonly = device("d2", 500);
    readonly.access = Access::ReadOnly;
    s.device_add(&readonly, token("tok-2")).await.unwrap();

    assert_eq!(s.device_by(token("unknown"), 2_000).await.unwrap(), None);
    let seen = s.device_by(token("tok-1"), 5_000).await.unwrap().unwrap();
    assert_eq!(
        (seen.id.as_str(), seen.last_seen_at, seen.current),
        ("d1", 5_000, false)
    );
    let all = s.devices().await.unwrap();
    assert_eq!(
        all.iter()
            .map(|d| (d.id.as_str(), d.last_seen_at))
            .collect::<Vec<_>>(),
        [("d2", 500), ("d1", 5_000)],
        "oldest first, last seen kept"
    );
    assert_eq!(all[0].access, Access::ReadOnly);
    let earlier = s.device_by(token("tok-1"), 4_000).await.unwrap().unwrap();
    assert_eq!(
        earlier.last_seen_at, 5_000,
        "the clock going back never moves last_seen_at back"
    );

    let idle = 5_000 + 30 * DAY;
    assert!(
        s.device_by(token("tok-1"), idle).await.unwrap().is_some(),
        "exactly 30 days is still fine"
    );
    assert!(
        s.device_by(token("tok-2"), 500 + 30 * DAY + 1)
            .await
            .unwrap()
            .is_none(),
        "one millisecond more is not"
    );
    assert!(
        s.devices().await.unwrap().len() == 2,
        "an idle device stays listed until revoked"
    );

    assert!(
        s.device_add(&device("d3", 1), token("tok-1"))
            .await
            .is_err(),
        "token hashes are unique"
    );
    s.device_delete(&"d1".into()).await.unwrap();
    s.device_delete(&"d1".into()).await.unwrap();
    assert_eq!(s.device_by(token("tok-1"), 6_000).await.unwrap(), None);
}

fn usage(input: u64, cost: Option<f64>) -> TokenUsage {
    TokenUsage {
        input,
        output: 2,
        cache_read: 3,
        cache_write: 4,
        cost_usd: cost,
    }
}

#[tokio::test]
async fn usage_groups_by_local_day_agent_and_model() {
    let fx = fixture();
    let s = &fx.store;
    // 2026-12-23 23:30 UTC, then 2026-12-24 00:30 UTC.
    let late: i64 = 1_798_068_600_000;
    let after_midnight = late + 60 * 60 * 1000;
    let claude: AgentId = "claude".into();
    s.usage_add(late, &claude, "opus", &usage(10, Some(0.25)))
        .await
        .unwrap();
    s.usage_add(after_midnight, &claude, "opus", &usage(20, Some(0.5)))
        .await
        .unwrap();
    s.usage_add(after_midnight, &claude, "sonnet", &usage(1, None))
        .await
        .unwrap();
    s.usage_add(after_midnight, &"codex".into(), "gpt", &usage(1, None))
        .await
        .unwrap();

    let utc = s.usage(0, 0).await.unwrap();
    let key = |r: &UsageRow| format!("{} {} {} {}", r.day, r.agent, r.model, r.turns);
    assert_eq!(
        utc.iter().map(key).collect::<Vec<_>>(),
        [
            "2026-12-23 claude opus 1",
            "2026-12-24 claude opus 1",
            "2026-12-24 claude sonnet 1",
            "2026-12-24 codex gpt 1"
        ]
    );
    assert_eq!(utc[0].usage, usage(10, Some(0.25)));
    assert_eq!(
        utc[2].usage.cost_usd, None,
        "no cost reported stays unknown"
    );

    let paris = s.usage(0, 60).await.unwrap();
    assert_eq!(
        paris.iter().map(|r| r.day.as_str()).collect::<Vec<_>>(),
        ["2026-12-24"; 3],
        "both opus turns share a local day"
    );
    assert_eq!(paris[0].turns, 2);
    assert_eq!(
        paris[0].usage,
        TokenUsage {
            input: 30,
            output: 4,
            cache_read: 6,
            cache_write: 8,
            cost_usd: Some(0.75)
        }
    );
    let newyork = s.usage(0, -300).await.unwrap();
    assert!(newyork.iter().all(|r| r.day == "2026-12-23"), "{newyork:?}");

    assert_eq!(
        s.usage(after_midnight, 0).await.unwrap().len(),
        3,
        "since is inclusive"
    );
    assert_eq!(s.usage(after_midnight + 1, 0).await.unwrap().len(), 0);
    assert!(fixture().store.usage(0, 0).await.unwrap().is_empty());
}

#[tokio::test]
async fn usage_survives_deleting_threads_and_odd_values() {
    let fx = with_thread().await;
    let s = &fx.store;
    s.usage_add(1_000, &"claude".into(), "m", &usage(1, Some(f64::NAN)))
        .await
        .unwrap();
    s.usage_add(
        2_000,
        &"claude".into(),
        "m",
        &TokenUsage {
            input: u64::MAX,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    s.usage_add(i64::MAX, &"claude".into(), "m", &usage(1, None))
        .await
        .unwrap();
    s.thread_delete(&"t".into()).await.unwrap();
    s.project_delete(&"p".into()).await.unwrap();
    let rows = s.usage(0, 0).await.unwrap();
    assert_eq!(rows.len(), 1, "the row with no calendar date is left out");
    assert_eq!(rows[0].turns, 2);
    assert_eq!(
        rows[0].usage.input,
        i64::MAX as u64,
        "a sum past the database range is capped, not an error"
    );
    assert_eq!(rows[0].usage.cost_usd, None, "NaN is not a cost");
}

fn limit(agent: &str, label: &str, used: f64) -> LimitWindow {
    LimitWindow {
        agent: agent.into(),
        label: label.into(),
        used,
        resets_at: Some(10),
        updated_at: 5,
        window_ms: None,
    }
}

#[tokio::test]
async fn limits_are_replaced_per_agent() {
    let fx = fixture();
    let s = &fx.store;
    assert!(s.limits().await.unwrap().is_empty());
    s.limits_save(vec![
        limit("claude", "Week", 0.5),
        limit("claude", "5 hours", 0.1),
        limit("codex", "Week", 0.9),
    ])
    .await
    .unwrap();
    let labels = |all: &[LimitWindow]| {
        all.iter()
            .map(|l| format!("{} {}", l.agent, l.label))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        labels(&s.limits().await.unwrap()),
        ["claude Week", "claude 5 hours", "codex Week"]
    );

    s.limits_save(vec![limit("claude", "Month", 0.2)])
        .await
        .unwrap();
    assert_eq!(
        labels(&s.limits().await.unwrap()),
        ["claude Month", "codex Week"],
        "codex was not in the call"
    );
    s.limits_save(vec![]).await.unwrap();
    assert_eq!(s.limits().await.unwrap().len(), 2);

    s.limits_save(vec![
        limit("codex", "Week", 0.1),
        limit("codex", "Week", 0.7),
    ])
    .await
    .unwrap();
    let all = s.limits().await.unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[1].used, 0.7, "the last of two equal windows wins");

    s.limits_save(vec![
        limit("codex", "Week", f64::NAN),
        LimitWindow {
            resets_at: None,
            ..limit("codex", "Day", 1.5)
        },
    ])
    .await
    .unwrap();
    let all = s.limits().await.unwrap();
    assert_eq!(
        (all[1].used, all[2].used, all[2].resets_at),
        (0.0, 1.5, None)
    );
}

#[tokio::test]
async fn the_link_to_connect_and_its_rule_are_kept_apart() {
    let fx = fixture();
    let s = &fx.store;
    assert_eq!(s.connect_browsers().await.unwrap(), BrowserRule::Full);
    let account = ConnectAccount {
        url: "https://c.example".into(),
        account: "ada".into(),
        machine: "m1".into(),
    };
    s.connect_set(Some(account.clone())).await.unwrap();
    s.connect_browsers_set(BrowserRule::Off).await.unwrap();
    assert_eq!(s.connect().await.unwrap(), Some(account));
    s.connect_set(None).await.unwrap();
    assert_eq!(s.connect().await.unwrap(), None);
    assert_eq!(s.connect_browsers().await.unwrap(), BrowserRule::Off);
}
