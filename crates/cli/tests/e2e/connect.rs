//! Reaching a machine through the real Connect server.

use crate::harness::*;
use rustycrew_peer::{CloseCode, Event, Goal, MachineKey, PairingKey};
use rustycrew_proto::rpc::DevicesList;

fn online(count: usize) -> impl Fn(&[rustycrew_connect_api::Machine]) -> bool {
    move |machines| machines.len() == count && machines.iter().all(|machine| machine.online)
}

/// Puts the machine of a world in the list, as its user does.
pub async fn link(world: &World, connect: &Connect, browser: &Browser) -> Exit {
    let linking = Linking::start(world, connect).await;
    let asked = browser.ask_for(&linking.code).await;
    assert_eq!(asked.status, 204, "{asked:?}");
    linking.question().await;
    let done = linking.answer("y").await;
    assert!(done.status.success(), "{done:?}");
    done
}

fn with_code(code: &str) -> Goal {
    Goal::Pair(PairingKey::from_code(code).unwrap())
}

async fn status(world: &World) -> (Option<i32>, String) {
    let status = run(world, &["connect", "status"]).await;
    (status.status.code(), status.stdout + &status.stderr)
}

#[tokio::test]
async fn a_machine_is_reached_through_connect_whatever_stops() {
    let world = World::new();
    let mut connect = Connect::start().await;
    let ada = connect.owner("ada").await;
    let server = Server::start(&world).await;
    let (code, said) = status(&world).await;
    assert!(code == Some(3) && said.contains("not linked"), "{said}");

    let linking = Linking::start(&world, &connect).await;
    let offer = ada.offer(&linking.code).await;
    assert_eq!(offer.version, env!("CARGO_PKG_VERSION"));
    assert_eq!(ada.ask_for(&linking.code).await.status, 204);
    let question = linking.question().await;
    assert!(
        question.contains("account ada, asked by Firefox on Linux (127.0.0.1)"),
        "{question}"
    );
    assert!(ada.machines().await.is_empty(), "nothing before the yes");
    let done = linking.answer("y").await;
    assert!(done.status.success(), "{done:?}");
    assert!(
        done.stdout.contains("This machine is online there."),
        "{done:?}"
    );
    let (code, said) = status(&world).await;
    assert!(code == Some(0) && said.contains("as ada"), "{said}");
    let machines = ada.sees("the machine online", online(1)).await;
    let desk = machines[0].id.clone();

    // A phone pairs through Connect, and does real work.
    let mut phone = Phone::dial(&ada, 1).await.unwrap();
    let code = server.code(&world, false).await;
    let circuit = phone.enter(with_code(&code), &desk).await.unwrap();
    assert_eq!(phone.call(circuit, DevicesList {}).await.len(), 1);
    let pinned = phone.machine.unwrap();

    // A phone that pinned another machine, and one that was never approved.
    let mut stranger = Phone::dial(&ada, 2).await.unwrap();
    let wrong = MachineKey::from_bytes([9; 32]);
    let end = stranger.enter(Goal::Connect(wrong), &desk).await;
    assert_eq!(end, Err(Some(Event::Closed(CloseCode::Handshake))));
    let end = stranger.enter(Goal::Connect(pinned), &desk).await;
    assert!(matches!(end, Err(Some(Event::Refused(_)))), "{end:?}");

    // The machine goes offline and comes back, with its link kept.
    server.kill().await;
    assert_eq!(phone.end(circuit).await, Some(CloseCode::Offline));
    let gone = |machines: &[rustycrew_connect_api::Machine]| !machines[0].online;
    ada.sees("the machine offline", gone).await;
    let end = phone.enter(Goal::Connect(pinned), &desk).await;
    assert_eq!(end, Err(Some(Event::Closed(CloseCode::Offline))));
    let (code, said) = status(&world).await;
    assert!(code == Some(3) && said.contains("is not running"), "{said}");
    let server = Server::start(&world).await;
    ada.sees("the machine online again", online(1)).await;
    let circuit = phone.enter(Goal::Connect(pinned), &desk).await.unwrap();
    assert_eq!(phone.call(circuit, DevicesList {}).await.len(), 1);

    // Connect stops and comes back. The machine finds it again by itself.
    connect.kill();
    assert_eq!(phone.end(circuit).await, None);
    let offline = async || {
        let (_, said) = status(&world).await;
        said.contains("tries again by itself").then_some(())
    };
    eventually_asked("the machine to notice", offline).await;
    connect.start_again().await;
    ada.sees("the machine after a restart", online(1)).await;
    let mut phone = Phone::dial(&ada, 1).await.unwrap();
    let circuit = phone.enter(Goal::Connect(pinned), &desk).await.unwrap();
    assert_eq!(phone.call(circuit, DevicesList {}).await.len(), 1);

    let twice = run(&world, &["connect", "link", &connect.url()]).await;
    assert!(
        !twice.status.success() && twice.stderr.contains("already linked"),
        "{twice:?}"
    );

    // Unlinked: the list forgets it at once, and a restart does not bring it back.
    let unlinked = run(&world, &["connect", "unlink"]).await;
    assert!(unlinked.status.success(), "{unlinked:?}");
    assert!(
        !unlinked.stdout.contains("could not be told"),
        "{unlinked:?}"
    );
    phone
        .end(circuit)
        .await
        .expect("the circuit is closed, not the socket");
    ada.sees("an empty list", <[_]>::is_empty).await;
    assert!(!world.home().join("connect.token").exists());
    server.kill().await;
    let _server = Server::start(&world).await;
    let (_, said) = status(&world).await;
    assert!(said.contains("not linked"), "{said}");
}

#[tokio::test]
async fn accounts_do_not_see_the_machines_of_each_other() {
    let connect = Connect::start().await;
    let (ada, eve) = (connect.owner("ada").await, connect.member("eve").await);
    let (ours, theirs) = (World::new(), World::new());
    let (desk, _laptop) = (Server::start(&ours).await, Server::start(&theirs).await);
    link(&ours, &connect, &ada).await;
    link(&theirs, &connect, &eve).await;
    let of_ada = ada.sees("her machine", online(1)).await;
    let of_eve = eve.sees("hers", online(1)).await;
    assert_ne!(of_ada[0].id, of_eve[0].id);

    // Even with a code that works, and the same answer as for a machine that never was.
    let code = desk.code(&ours, false).await;
    let mut phone = Phone::dial(&eve, 1).await.unwrap();
    let foreign = phone.enter(with_code(&code), &of_ada[0].id).await;
    let unknown = phone.enter(with_code(&code), "nothing").await;
    assert!(
        matches!(foreign, Err(Some(Event::Closed(_)))),
        "{foreign:?}"
    );
    assert_eq!(foreign, unknown);
    let remove = format!("DELETE /api/machines/{}", of_ada[0].id);
    assert_eq!(eve.send(&remove, None).await.status, 404);
    let mut phone = Phone::dial(&ada, 1).await.unwrap();
    phone.enter(with_code(&code), &of_ada[0].id).await.unwrap();

    // Removed in the list: the machine says so.
    assert_eq!(ada.send(&remove, None).await.status, 204);
    let removed = async || {
        let (code, said) = status(&ours).await;
        (code == Some(3) && said.contains("removed from the list")).then_some(())
    };
    eventually_asked("the machine to know", removed).await;
    assert_eq!(eve.machines().await.len(), 1);
    // And it can be linked again without unlinking it first.
    link(&ours, &connect, &ada).await;
    ada.sees("it again", online(1)).await;
}

#[tokio::test]
async fn nothing_is_linked_without_a_yes_and_unlinking_needs_nobody() {
    let world = World::new();
    let mut connect = Connect::start().await;
    let ada = connect.owner("ada").await;
    let alone = run(&world, &["connect", "link", &connect.url()]).await;
    assert!(alone.stderr.contains("not running"), "{alone:?}");
    let server = Server::start(&world).await;
    for answer in ["n", "", "maybe"] {
        let linking = Linking::start(&world, &connect).await;
        assert_eq!(ada.ask_for(&linking.code).await.status, 204);
        linking.question().await;
        let refused = linking.answer(answer).await;
        assert!(!refused.status.success(), "{refused:?}");
        assert!(refused.stderr.contains("nothing was linked"), "{refused:?}");
    }
    assert!(ada.machines().await.is_empty());

    link(&world, &connect, &ada).await;
    connect.kill();
    let failed = async || {
        let (code, _) = status(&world).await;
        (code == Some(3)).then_some(())
    };
    eventually_asked("the machine to notice", failed).await;
    let unlinked = run(&world, &["connect", "unlink"]).await;
    assert!(
        unlinked.stdout.contains("could not be told"),
        "{unlinked:?}"
    );
    let nobody = run(&world, &["connect", "link", &connect.url()]).await;
    assert!(nobody.stderr.contains("cannot be reached"), "{nobody:?}");

    // Also with the machine's own server stopped.
    connect.start_again().await;
    link(&world, &connect, &ada).await;
    server.kill().await;
    let unlinked = run(&world, &["connect", "unlink"]).await;
    assert!(
        unlinked.stdout.contains("could not be told"),
        "{unlinked:?}"
    );
    let again = run(&world, &["connect", "unlink"]).await;
    assert!(again.stdout.contains("was not linked"), "{again:?}");
}
