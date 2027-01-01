//! `request_secret`, from the call of the agent to the file it is given.

use super::*;
use rustycrew_proto::rpc::{RequestRespond, SecretKeep, ThreadDelete, TurnInterrupt};
use std::path::{Path, PathBuf};

const VALUE: &str = "hunter2-\u{e9}-correct horse";

/// A thread whose agent is in the middle of a turn.
async fn at_work(world: &World) -> ThreadId {
    let id = world
        .thread(PermissionMode::FullAccess, Some("endless"))
        .await
        .id;
    world
        .eventually("the agent works", || async {
            world.stored(&id).await.status == ThreadStatus::Running
        })
        .await;
    id
}

/// `settled` also ends when a person is waited for.
async fn at_rest(world: &World, id: &ThreadId) {
    world
        .eventually("the turn ends", || async {
            !world.stored(id).await.status.is_busy()
        })
        .await;
}

fn ask(name: &str, seconds: u64) -> Value {
    json!({ "name": name, "reason": "To list\nthe plans", "timeout_seconds": seconds })
}

async fn open_requests(world: &World, id: &ThreadId) -> Vec<Request> {
    world.app.store.requests(id).await.unwrap()
}

/// Waits until the card is there.
async fn card(world: &World, id: &ThreadId) -> Request {
    world
        .eventually("the card shows", || async {
            !open_requests(world, id).await.is_empty()
        })
        .await;
    open_requests(world, id).await.remove(0)
}

async fn answer(world: &World, card: &Request, answer: RequestAnswer) -> Result<(), RpcError> {
    world
        .call(RequestRespond {
            thread_id: card.thread_id.clone(),
            request_id: card.id.clone(),
            answer,
            within_ms: None,
        })
        .await
}

fn secret(text: &str) -> RequestAnswer {
    RequestAnswer::Secret {
        value: SecretText::new(text),
    }
}

/// The files of a folder that hold this text, in whatever form they have on the disk.
fn holding(folder: &Path, text: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(holding(&path, text));
        } else if std::fs::read(&path).is_ok_and(|bytes| {
            bytes
                .windows(text.len())
                .any(|window| window == text.as_bytes())
        }) {
            found.push(path);
        }
    }
    found
}

#[tokio::test]
async fn a_secret_reaches_the_agent_as_a_file_and_nothing_else() {
    let world = World::new().await;
    let me = at_work(&world).await;
    let call = async { tool(&world, &me, "request_secret", ask(" STRIPE  KEY ", 45)).await };
    let person = async {
        let card = card(&world, &me).await;
        let body = RequestBody::Secret {
            name: "STRIPE KEY".into(),
            reason: "To list the plans".into(),
        };
        assert_eq!(card.body, body);
        assert_eq!(
            world.stored(&me).await.status,
            ThreadStatus::NeedsAnswer,
            "the list says that the user is waited for"
        );
        // An answer of another kind, or nothing, leaves the card open.
        let scope = AllowScope::Once;
        for wrong in [RequestAnswer::Allow { scope }, secret("  ")] {
            let refused = answer(&world, &card, wrong).await.unwrap_err();
            assert_eq!(refused.code, ErrorCode::Invalid);
        }
        assert_eq!(open_requests(&world, &me).await.len(), 1);
        answer(&world, &card, secret(VALUE)).await.unwrap();
        // Only once.
        let again = answer(&world, &card, secret("other")).await.unwrap_err();
        assert_eq!(again.code, ErrorCode::Conflict);
    };
    let (told, ()) = tokio::join!(call, person);
    assert_eq!(told["status"], "saved", "{told}");
    assert!(!told.to_string().contains(VALUE));
    let file = PathBuf::from(told["file"].as_str().unwrap());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), VALUE);
    assert!(open_requests(&world, &me).await.is_empty());
    assert_eq!(world.stored(&me).await.status, ThreadStatus::Running);

    // Not in the database, its journal or anything else in the data folder.
    assert_eq!(
        holding(&world.app.config.home, VALUE),
        std::slice::from_ref(&file)
    );

    // It goes with the thread.
    world
        .call(TurnInterrupt {
            thread_id: me.clone(),
        })
        .await
        .unwrap();
    at_rest(&world, &me).await;
    let delete = ThreadDelete {
        id: me,
        delete_worktree: false,
    };
    world.call(delete).await.unwrap();
    assert!(!file.exists());
}

#[tokio::test]
async fn an_answer_that_comes_between_two_calls_is_kept_for_the_next() {
    let world = World::new().await;
    let me = at_work(&world).await;
    let waiting = tool(&world, &me, "request_secret", ask("TOKEN", 1)).await;
    assert_eq!(waiting["status"], "waiting", "{waiting}");
    assert!(waiting["next"].as_str().unwrap().contains("request_secret"));
    let first = card(&world, &me).await;
    // The same name does not ask twice.
    let waiting = tool(&world, &me, "request_secret", ask("TOKEN", 1)).await;
    assert_eq!(waiting["status"], "waiting");
    assert_eq!(open_requests(&world, &me).await.len(), 1);

    answer(&world, &first, secret("one")).await.unwrap();
    let saved = tool(&world, &me, "request_secret", ask("TOKEN", 1)).await;
    assert_eq!(saved["status"], "saved", "{saved}");
    // Once it was read, the same name asks anew: the first one may have been wrong.
    let waiting = tool(&world, &me, "request_secret", ask("TOKEN", 1)).await;
    assert_eq!(waiting["status"], "waiting");
    assert_ne!(card(&world, &me).await.id, first.id);
}

#[tokio::test]
async fn a_person_can_decline() {
    let world = World::new().await;
    let me = at_work(&world).await;
    let call = async { tool(&world, &me, "request_secret", ask("TOKEN", 45)).await };
    let person = async {
        let card = card(&world, &me).await;
        let no = RequestAnswer::Deny { feedback: None };
        answer(&world, &card, no).await.unwrap();
    };
    let (told, ()) = tokio::join!(call, person);
    assert_eq!(told["status"], "declined", "{told}");
    assert!(told.get("file").is_none());
    assert!(!world.app.config.secrets().exists());
}

#[tokio::test]
async fn a_card_closes_with_its_turn() {
    let world = World::new().await;
    let me = at_work(&world).await;
    let call = async { tool_error(&world, &me, "request_secret", ask("TOKEN", 45)).await };
    let person = async {
        let card = card(&world, &me).await;
        world
            .call(TurnInterrupt {
                thread_id: me.clone(),
            })
            .await
            .unwrap();
        at_rest(&world, &me).await;
        card
    };
    let (error, card) = tokio::join!(call, person);
    assert!(error.contains("turn ended"), "{error}");
    let late = answer(&world, &card, secret("late")).await.unwrap_err();
    assert_eq!(late.code, ErrorCode::Conflict);
    assert!(!world.app.config.secrets().exists());

    // Nobody looks at a thread at rest.
    let error = tool_error(&world, &me, "request_secret", ask("TOKEN", 1)).await;
    assert!(error.contains("no running turn"), "{error}");
}

#[tokio::test]
async fn a_secret_needs_a_name_and_a_reason_and_cards_are_few() {
    let world = World::new().await;
    let me = at_work(&world).await;
    for arguments in [
        json!({}),
        json!({ "name": "TOKEN" }),
        json!({ "name": " ", "reason": "x" }),
    ] {
        let error = tool_error(&world, &me, "request_secret", arguments).await;
        assert!(error.contains("is required"), "{error}");
    }
    let calls = (0..5).map(|n| {
        let (world, me) = (&world, &me);
        async move { tool(world, me, "request_secret", ask(&format!("T{n}"), 1)).await }
    });
    futures_util::future::join_all(calls).await;
    let error = tool_error(&world, &me, "request_secret", ask("T5", 1)).await;
    assert!(error.contains("Too many"), "{error}");
}

#[tokio::test]
async fn a_pasted_key_is_kept_for_a_thread_or_for_one_to_come() {
    let world = World::new().await;
    let me = caller(&world, PermissionMode::Auto).await;
    for thread_id in [Some(me.clone()), None] {
        let value = SecretText::new(VALUE);
        let path = world.call(SecretKeep { thread_id, value }).await.unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), VALUE);
    }
    let gone = SecretKeep {
        thread_id: Some("none".into()),
        value: SecretText::new(VALUE),
    };
    let refused = world.call(gone).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::NotFound);
}
