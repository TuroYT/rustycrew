//! Yes and no from a notification, against the server that people run and a machine that
//! misbehaves.

use super::{
    machine::{CODE, Machine as Fake},
    phone::Phone,
    server::Desk,
};
use crate::*;
use rustycrew_proto::{Access, AllowScope, RequestAnswer};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, copy},
    net::{TcpListener, TcpStream},
    time::{Instant, sleep},
};

const SHORT: Duration = Duration::from_millis(700);

/// A way to the machine that holds one of its replies on each connection: the one with the number
/// in the counter.
async fn slow_way(desk: &Desk, hold: Duration) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let desk = desk.address.strip_prefix("http://").unwrap().to_owned();
    let held = Arc::new(AtomicUsize::new(0));
    let number = held.clone();
    tokio::spawn(async move {
        while let Ok((phone, _)) = listener.accept().await {
            let (desk, number) = (desk.clone(), number.clone());
            tokio::spawn(async move {
                let desk = TcpStream::connect(desk).await.unwrap();
                let (mut from_desk, mut to_desk) = desk.into_split();
                let (mut from_phone, mut to_phone) = phone.into_split();
                tokio::spawn(async move { copy(&mut from_phone, &mut to_desk).await });
                let mut bytes = vec![0; 64 * 1024];
                for count in 1.. {
                    let Ok(length @ 1..) = from_desk.read(&mut bytes).await else {
                        return;
                    };
                    if count == number.load(Ordering::Relaxed) {
                        sleep(hold).await;
                    }
                    if to_phone.write_all(&bytes[..length]).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    (address, held)
}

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

#[tokio::test]
async fn an_answer_that_was_held_up_is_told_as_not_sent() {
    // Held for more than half of the time, with room for a slow computer.
    let (patience, hold) = (Duration::from_secs(10), Duration::from_secs(6));
    // One of the first replies says that the phone is let in. From there on the time of the
    // machine runs, and the phone does not know it yet.
    let tries = (1..=6).map(|number| async move {
        let desk = Desk::start().await;
        let (address, held) = slow_way(&desk, hold).await;
        let phone = Phone::new();
        let code = desk.code(Access::Full).await.code;
        let machine = phone.pair(&address, &code).await.unwrap();
        held.store(number, Ordering::Relaxed);
        phone.core.answer_within(patience, &machine.id).await
    });
    let answered = futures_util::future::join_all(tries).await;
    let is_late = |answered: &Answered| matches!(answered, Answered::NotSent { problem } if problem.contains("too long"));
    assert!(answered.iter().any(is_late), "{answered:?}");
}
