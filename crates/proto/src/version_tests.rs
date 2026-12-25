use super::*;
use crate::rpc::*;
use crate::*;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

#[test]
fn each_side_says_who_is_too_old() {
    let offer = |version, oldest| Offer { version, oldest };
    let client = offer(7, 5);
    for (server, answer) in [
        (offer(7, 7), Ok(())),
        // An older client against a newer server.
        (offer(9, 7), Ok(())),
        (offer(9, 8), Err(Side::Client)),
        // A newer client against an older server.
        (offer(5, 1), Ok(())),
        (offer(4, 1), Err(Side::Server)),
        // A server from before the range says 0.
        (offer(5, 0), Ok(())),
        (offer(2, 0), Err(Side::Server)),
    ] {
        assert_eq!(client.accepts(server), answer, "{server:?}");
    }
}

#[test]
fn this_version_talks_to_itself() {
    let server = Offer {
        version: PROTOCOL_VERSION,
        oldest: OLDEST_CLIENT,
    };
    assert_eq!(Offer::CLIENT.accepts(server), Ok(()));
}

#[test]
fn a_session_without_a_range_still_reads() {
    let mut session = recorded()["session"].take();
    session.as_object_mut().unwrap().remove("oldest_client");
    let session: SessionInfo = serde_json::from_value(session).unwrap();
    assert_eq!(session.oldest_client, 0);
}

/// What a server of protocol 3 sends. Never edit what is there: a client must read it for as
/// long as `OLDEST_SERVER` is 3. Add new values in a new file.
fn recorded() -> Value {
    serde_json::from_str(include_str!("../tests/recorded/3.json")).unwrap()
}

type Read = fn(Value) -> Result<(), String>;

fn read<T: DeserializeOwned>(value: Value) -> Result<(), String> {
    let read: Result<T, _> = serde_json::from_value(value);
    read.map(|_| ()).map_err(|error| error.to_string())
}

/// How a client reads each part of the recording.
const PARTS: [(&str, Read); 13] = [
    ("frames", read::<Vec<ServerFrame>>),
    ("session", read::<SessionInfo>),
    ("view", read::<<ThreadSubscribe as Rpc>::Output>),
    ("git_status", read::<<GitStatusGet as Rpc>::Output>),
    ("diff", read::<<GitDiffGet as Rpc>::Output>),
    ("branches", read::<<GitBranches as Rpc>::Output>),
    ("files", read::<Vec<FileContent>>),
    ("pull_request", read::<<PrDetailGet as Rpc>::Output>),
    ("pull_requests", read::<<PrSearch as Rpc>::Output>),
    ("skills", read::<<SkillsList as Rpc>::Output>),
    ("search", read::<<ThreadsSearch as Rpc>::Output>),
    ("devices", read::<<DevicesList as Rpc>::Output>),
    ("devices_status", read::<<DevicesStatus as Rpc>::Output>),
];

/// Every place in a value, itself included.
fn places(value: &Value) -> Vec<String> {
    let inner: Vec<(String, &Value)> = match value {
        Value::Object(fields) => fields.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Value::Array(list) => {
            let numbered = list.iter().enumerate();
            numbered.map(|(i, v)| (i.to_string(), v)).collect()
        }
        _ => Vec::new(),
    };
    let mut all = vec![String::new()];
    for (key, value) in inner {
        all.extend(places(value).iter().map(|rest| format!("/{key}{rest}")));
    }
    all
}

/// Reads each part once per change that a newer server could have made to it.
fn survives(change: impl Fn(&str, &mut Value) -> bool) -> usize {
    let recorded = recorded();
    assert_eq!(recorded.as_object().unwrap().len(), PARTS.len());
    let mut count = 0;
    for (name, read) in PARTS {
        read(recorded[name].clone()).unwrap_or_else(|error| panic!("{name}: {error}"));
        for place in places(&recorded[name]) {
            let mut newer = recorded[name].clone();
            if change(&place, newer.pointer_mut(&place).unwrap()) {
                read(newer).unwrap_or_else(|error| panic!("{name}{place}: {error}"));
                count += 1;
            }
        }
    }
    count
}

#[test]
fn a_client_reads_values_that_a_newer_server_invented() {
    // Enums are strings, or objects whose `type` or `state` is one.
    let count = survives(|_, value| {
        let changes = value.is_string();
        if changes {
            *value = json!("from_the_future");
        }
        changes
    });
    assert!(count > 200, "{count}");
}

#[test]
fn a_client_reads_objects_with_fields_that_a_newer_server_added() {
    let count = survives(|place, value| {
        // These hold the user's own keys.
        let last = place.rsplit('/').next().unwrap_or_default();
        let is_map = matches!(last, "agents" | "env" | "keybindings" | "answers");
        match value {
            Value::Object(fields) if !is_map => {
                fields.insert("later".into(), json!({ "a": [1] })).is_none()
            }
            _ => false,
        }
    });
    assert!(count > 60, "{count}");
}

/// Enums a client may send back are never sent with a value it did not understand.
#[test]
fn what_was_not_understood_is_never_sent_back() {
    let config: RunConfig =
        serde_json::from_value(json!({ "agent": "claude", "mode": "later" })).unwrap();
    assert_eq!(config.mode, PermissionMode::Unknown);
    assert!(!is_known(&config));
    assert!(is_known(&RunConfig {
        mode: PermissionMode::Auto,
        ..config
    }));
    for tagged in [
        serde_json::from_value::<ScheduleTarget>(json!({ "type": "later", "a": 1 })).unwrap(),
        ScheduleTarget::Unknown,
    ] {
        assert_eq!(tagged, ScheduleTarget::Unknown);
        assert!(!is_known(&tagged));
    }
}

#[test]
fn an_older_server_refuses_a_choice_it_does_not_know() {
    let call = |mode: &str| {
        let params = json!({ "id": "t", "patch": { "config": { "agent": "a", "mode": mode } } });
        let call = json!({ "method": "thread_update", "params": params });
        serde_json::from_value::<Call>(call).unwrap().check()
    };
    assert_eq!(call("auto"), Ok(()));
    assert_eq!(call("later").unwrap_err().code, ErrorCode::Invalid);
}

#[test]
fn an_access_that_is_not_known_gives_the_least() {
    let access: Access = serde_json::from_value(json!("admin")).unwrap();
    assert_eq!(access, Access::ReadOnly);
}
