//! Yes and no from a notification, against the server that people run and a machine that
//! misbehaves.

use super::{
    machine::{CODE, Machine as Fake},
    phone::Phone,
    server::Desk,
};
use crate::*;
use rustycrew_proto::{Access, AllowScope, RequestAnswer};
use std::time::Duration;
use tokio::time::{Instant, sleep};

const SHORT: Duration = Duration::from_millis(700);

async fn answer(phone: &Phone, machine: &Machine, allow: bool) -> Answered {
    let core = &phone.core;
    let answered = core.answer(machine.id.clone(), "t".into(), "a".into(), allow);
    answered.await.unwrap()
}

#[tokio::test]
async fn an_answer_names_its_request_and_allows_it_once() {
    let desk = Fake::start().await;
    let phone = Phone::new();
    let machine = phone.pair(&desk.address, CODE).await.unwrap();
    let once = RequestAnswer::Allow {
        scope: AllowScope::Once,
    };
    let no = RequestAnswer::Deny { feedback: None };
    for (allow, expected) in [(true, once), (false, no)] {
        assert_eq!(answer(&phone, &machine, allow).await, Answered::Given);
        let given = desk.now.lock().unwrap().answers.pop().unwrap();
        assert_eq!(
            (given.thread_id.as_str(), given.request_id.as_str()),
            ("t", "a")
        );
        assert_eq!(given.answer, expected);
        assert!(given.within_ms.is_some_and(|within| within <= 20_000));
    }
    let gone = phone
        .core
        .answer("other".into(), "t".into(), "a".into(), true);
    assert_eq!(gone.await, Err(CoreError::UnknownMachine));
}

#[tokio::test]
async fn an_answer_that_cannot_leave_in_time_never_does() {
    let desk = Fake::start().await;
    let phone = Phone::new();
    let machine = phone.pair(&desk.address, CODE).await.unwrap();
    desk.set(|now| now.frozen = true);
    let start = Instant::now();
    let answered = phone.core.answer_within(SHORT, &machine.id).await;
    assert!(matches!(answered, Answered::NotSent { .. }), "{answered:?}");
    assert!(start.elapsed() < SHORT * 2);
    desk.set(|now| now.frozen = false);
    sleep(SHORT).await;
    assert!(desk.now.lock().unwrap().answers.is_empty());
}

#[tokio::test]
async fn an_answer_without_a_word_back_is_not_called_unsent() {
    let desk = Fake::start().await;
    let phone = Phone::new();
    let machine = phone.pair(&desk.address, CODE).await.unwrap();
    desk.set(|now| now.mute = true);
    let answered = phone.core.answer_within(SHORT, &machine.id).await;
    assert!(matches!(answered, Answered::Unsure { .. }), "{answered:?}");
    assert_eq!(desk.now.lock().unwrap().answers.len(), 1, "sent once");
}

#[tokio::test]
async fn a_network_that_is_just_coming_back_is_waited_for() {
    let desk = Fake::start().await;
    let phone = Phone::new();
    let machine = phone.pair(&desk.address, CODE).await.unwrap();
    let stopped = desk.stop().await;
    let back = async {
        sleep(SHORT).await;
        stopped.start().await
    };
    let (answered, desk) = tokio::join!(answer(&phone, &machine, true), back);
    assert_eq!(answered, Answered::Given);
    assert_eq!(desk.now.lock().unwrap().answers.len(), 1);
    // Without its approval there is nothing to wait for.
    desk.set(|now| now.devices.clear());
    let start = Instant::now();
    let refused = answer(&phone, &machine, true).await;
    assert!(
        matches!(&refused, Answered::NotSent { problem } if problem.contains("no longer approved")),
        "{refused:?}"
    );
    assert!(start.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn a_real_machine_refuses_what_is_closed_and_who_may_only_watch() {
    let desk = Desk::start().await;
    let mut thread = desk.thread("t").await;
    desk.asks(&mut thread, "a", 5).await;
    for (access, expected) in [(Access::Full, None), (Access::ReadOnly, Some("only watch"))] {
        let phone = Phone::new();
        let link = desk.code(access).await;
        let machine = phone.core.pair(link, false).await.unwrap();
        // No agent runs behind this request.
        match (answer(&phone, &machine, true).await, expected) {
            (Answered::NoLonger, None) => {}
            (Answered::NotSent { problem }, Some(words)) if problem.contains(words) => {}
            (other, _) => panic!("{access:?}: {other:?}"),
        }
    }
}
