use super::*;
use rustycrew_peer::{
    CIRCUIT_CREDIT, FRAME_COST, Frame, HEADER, MAX_CIRCUITS, MAX_PAYLOAD, OpenRequest, Purpose,
};

const DESK: &str = "mac_desk";

fn greeting(instance: u8) -> Greeting {
    Greeting {
        versions: Versions::CURRENT,
        instance: [instance; 16],
        ping_every: 20,
    }
}

fn relay(budget: Budget) -> Arc<Relay> {
    Arc::new(Relay::new([0; 16], budget))
}

fn join(relay: &Arc<Relay>, account: &str, party: Party, instance: u8) -> Joined {
    let joined = relay.join(account, party).unwrap();
    let hello = Frame::Hello(greeting(instance)).encode();
    assert_eq!(joined.receive(&hello), Ok(None));
    let welcome = joined.next_frame().unwrap();
    assert!(matches!(Frame::decode(&welcome), Ok(Frame::Welcome(_))));
    joined
}

fn machine(relay: &Arc<Relay>, account: &str, id: &str) -> Joined {
    join(relay, account, Party::Machine { id: id.into() }, 1)
}

fn client(relay: &Arc<Relay>, account: &str) -> Joined {
    join(relay, account, Party::Client { session: 1 }, 2)
}

fn open(circuit: u32, target: &str) -> Vec<u8> {
    let request = OpenRequest {
        versions: Versions::CURRENT,
        purpose: Purpose::Connect,
        target: target.into(),
        more: vec![7, 8],
    };
    let payload = &request.encode();
    Frame::Open { circuit, payload }.encode()
}

fn data(circuit: u32, payload: &[u8]) -> Vec<u8> {
    Frame::Data { circuit, payload }.encode()
}

fn close(circuit: u32, code: CloseCode) -> Vec<u8> {
    Frame::Close { circuit, code }.encode()
}

fn credit(circuit: u32, bytes: u32) -> Vec<u8> {
    Frame::Credit { circuit, bytes }.encode()
}

fn all(joined: &Joined) -> Vec<Vec<u8>> {
    std::iter::from_fn(|| joined.next_frame()).collect()
}

/// A client with circuit 1 open to the desk, which knows it as circuit 1 too.
fn pair(relay: &Arc<Relay>) -> (Joined, Joined) {
    let desk = machine(relay, "ada", DESK);
    let phone = client(relay, "ada");
    phone.receive(&open(1, DESK)).unwrap();
    assert_eq!(all(&desk).len(), 1);
    (desk, phone)
}

#[test]
fn frames_go_to_the_other_end_under_its_own_number() {
    let relay = relay(Budget::default());
    let desk = machine(&relay, "ada", DESK);
    let first = client(&relay, "ada");
    let second = client(&relay, "ada");
    assert_eq!(second.receive(&open(5, DESK)), Ok(None));
    assert_eq!(first.receive(&open(9, DESK)), Ok(None));
    // The name of the machine is for the relay. All the rest is unchanged.
    assert_eq!(all(&desk), [open(1, ""), open(2, "")]);

    first.receive(&data(9, b"from the first")).unwrap();
    second.receive(&data(5, b"from the second")).unwrap();
    assert_eq!(
        all(&desk),
        [data(1, b"from the second"), data(2, b"from the first")]
    );
    desk.receive(&data(2, b"back")).unwrap();
    assert_eq!(all(&first), [data(9, b"back")]);
    assert!(all(&second).is_empty());

    first.receive(&close(9, CloseCode::Done)).unwrap();
    assert_eq!(all(&desk), [close(2, CloseCode::Done)]);
    // Too late, and forgotten.
    desk.receive(&data(2, b"late")).unwrap();
    first.receive(&data(9, b"late")).unwrap();
    assert!(all(&first).is_empty() && all(&desk).is_empty());
    assert_eq!(relay.state().waiting(), (0, 1, 3));
}

#[test]
fn what_was_sent_before_a_close_still_arrives() {
    let relay = relay(Budget::default());
    let (desk, phone) = pair(&relay);
    phone.receive(&data(1, b"dropped")).unwrap();
    desk.receive(&data(1, b"last words")).unwrap();
    desk.receive(&close(1, CloseCode::Protocol)).unwrap();
    assert!(all(&desk).is_empty(), "it does not listen any more");
    assert_eq!(
        all(&phone),
        [data(1, b"last words"), close(1, CloseCode::Protocol)]
    );
    assert_eq!(relay.state().waiting(), (0, 0, 2));
}

#[test]
fn circuits_reach_a_slow_machine_in_order_even_when_they_are_over() {
    let relay = relay(Budget::default());
    let desk = machine(&relay, "ada", DESK);
    let phone = client(&relay, "ada");
    for circuit in 1..=3 {
        phone.receive(&open(circuit, DESK)).unwrap();
    }
    phone.receive(&close(1, CloseCode::Done)).unwrap();
    let frames = all(&desk);
    assert_eq!(frames[..3], [open(1, ""), open(2, ""), open(3, "")]);
    assert!(frames[3..].contains(&close(1, CloseCode::Done)));
}

#[test]
fn an_absent_machine_and_one_of_another_account_look_the_same() {
    let relay = relay(Budget::default());
    let _desk = machine(&relay, "ada", DESK);
    let eve = client(&relay, "eve");
    for (circuit, target) in [(1, DESK), (2, "mac_nothing"), (3, "")] {
        let absent = Absent {
            circuit,
            machine: target.into(),
        };
        assert_eq!(eve.receive(&open(circuit, target)), Ok(Some(absent)));
        eve.refuse(circuit, CloseCode::NotFound);
        assert_eq!(all(&eve), [close(circuit, CloseCode::NotFound)]);
    }
    assert_eq!(relay.state().waiting(), (0, 0, 2));
}

#[test]
fn a_sender_without_credit_loses_its_circuit_only() {
    let relay = relay(Budget::default());
    let (desk, phone) = pair(&relay);
    phone.receive(&open(2, DESK)).unwrap();
    all(&desk);
    let payload = vec![0; MAX_PAYLOAD];
    let frames = CIRCUIT_CREDIT as usize / (MAX_PAYLOAD + FRAME_COST);
    for _ in 0..frames {
        phone.receive(&data(1, &payload)).unwrap();
    }
    let left = CIRCUIT_CREDIT as usize - frames * (MAX_PAYLOAD + FRAME_COST) - FRAME_COST;
    phone.receive(&data(1, &payload[..left])).unwrap();
    assert_eq!(all(&desk).len(), frames + 1, "all of the credit");
    phone.receive(&data(1, b"a")).unwrap();
    assert_eq!(all(&desk), [close(1, CloseCode::Credit)]);
    assert_eq!(all(&phone), [close(1, CloseCode::Credit)]);
    phone.receive(&data(2, b"a")).unwrap();
    assert_eq!(all(&desk), [data(2, b"a")]);
}

#[test]
fn grants_that_wait_are_added_up_and_let_the_sender_go_on() {
    let relay = relay(Budget::default());
    let (desk, phone) = pair(&relay);
    phone.receive(&data(1, &[0; 1000])).unwrap();
    all(&desk);
    for _ in 0..100 {
        desk.receive(&credit(1, 10)).unwrap();
    }
    assert_eq!(all(&phone), [credit(1, 1000)]);
    // More than was ever spent.
    desk.receive(&credit(1, CIRCUIT_CREDIT)).unwrap();
    assert_eq!(all(&phone), [close(1, CloseCode::Credit)]);
}

#[test]
fn a_second_open_costs_the_circuit() {
    let relay = relay(Budget::default());
    let (desk, phone) = pair(&relay);
    phone.receive(&open(1, DESK)).unwrap();
    assert_eq!(all(&desk), [close(1, CloseCode::Protocol)]);
    assert_eq!(all(&phone), [close(1, CloseCode::Protocol)]);
}

#[test]
fn a_socket_that_breaks_the_protocol_is_given_up() {
    let relay = relay(Budget::default());
    let fresh = relay.join("ada", Party::Client { session: 1 }).unwrap();
    assert!(matches!(
        fresh.receive(&open(1, DESK)),
        Err(Fault::Protocol(_))
    ));
    let old = Greeting {
        versions: Versions {
            oldest: 90,
            newest: 91,
        },
        ..greeting(1)
    };
    assert_eq!(
        fresh.receive(&Frame::Hello(old).encode()),
        Err(Fault::Versions)
    );
    assert_eq!(all(&fresh).len(), 1, "it is told what this server speaks");

    let phone = client(&relay, "ada");
    assert!(phone.receive(&Frame::Hello(greeting(1)).encode()).is_err());
    assert!(phone.receive(&data(1, b"a")).is_err(), "never opened");
    assert!(phone.receive(&[]).is_err());
    assert!(phone.receive(&[9; 9]).is_err());
    assert!(phone.receive(&vec![4; HEADER + MAX_PAYLOAD + 1]).is_err());
    let desk = machine(&relay, "ada", DESK);
    assert!(desk.receive(&open(1, "")).is_err(), "machines never open");
}

#[test]
fn a_machine_that_leaves_is_offline_for_its_clients() {
    let relay = relay(Budget::default());
    let changes = relay.changes();
    let (desk, phone) = pair(&relay);
    assert!(relay.is_online(DESK) && changes.has_changed().unwrap());
    drop(desk);
    assert!(!relay.is_online(DESK));
    assert_eq!(all(&phone), [close(1, CloseCode::Offline)]);
    assert!(phone.receive(&open(2, DESK)).unwrap().is_some());

    let (desk, phone) = {
        let desk = machine(&relay, "ada", DESK);
        phone.receive(&open(3, DESK)).unwrap();
        all(&desk);
        (desk, phone)
    };
    drop(phone);
    assert_eq!(all(&desk), [close(1, CloseCode::Done)]);
    assert_eq!(relay.state().waiting(), (0, 0, 1));
}

#[tokio::test]
async fn the_newest_socket_of_a_machine_wins() {
    let relay = relay(Budget::default());
    let (old, phone) = pair(&relay);
    let same = machine(&relay, "ada", DESK);
    assert_eq!(old.ended().await, Ending::Renewed);
    assert_eq!(all(&phone), [close(1, CloseCode::Offline)]);
    let copy = join(&relay, "ada", Party::Machine { id: DESK.into() }, 9);
    assert_eq!(same.ended().await, Ending::Replaced);
    // What the old ones still say, and that they leave, changes nothing.
    assert_eq!(old.receive(&data(1, b"a")), Ok(None));
    drop((old, same));
    assert!(relay.is_online(DESK));
    phone.receive(&open(2, DESK)).unwrap();
    assert_eq!(all(&copy), [open(1, "")]);
}

#[tokio::test]
async fn sockets_end_with_their_session_or_machine() {
    let relay = relay(Budget::default());
    let (desk, phone) = pair(&relay);
    let other = join(&relay, "ada", Party::Client { session: 2 }, 2);
    relay.end_session(1);
    assert_eq!(phone.ended().await, Ending::NotAllowed);
    assert_eq!(all(&desk), [close(1, CloseCode::Done)]);
    other.receive(&open(1, DESK)).unwrap();
    relay.end_machine(DESK);
    assert_eq!(desk.ended().await, Ending::NotAllowed);
    assert!(!relay.is_online(DESK));
    assert_eq!(all(&other), [close(1, CloseCode::Offline)]);
}

#[test]
fn circuits_and_clients_are_counted() {
    let relay = relay(Budget::default());
    let desk = machine(&relay, "ada", DESK);
    let phone = client(&relay, "ada");
    let tablet = client(&relay, "ada");
    let many = MAX_CIRCUITS as u32;
    for circuit in 1..many {
        phone.receive(&open(circuit, DESK)).unwrap();
    }
    tablet.receive(&open(1, DESK)).unwrap();
    assert!(all(&tablet).is_empty(), "the last one that fits");
    tablet.receive(&open(2, DESK)).unwrap();
    assert_eq!(all(&tablet), [close(2, CloseCode::Busy)]);
    // An ended circuit counts until the machine has heard of its end.
    phone.receive(&close(1, CloseCode::Done)).unwrap();
    tablet.receive(&open(3, DESK)).unwrap();
    assert_eq!(all(&tablet), [close(3, CloseCode::Busy)]);
    all(&desk);
    tablet.receive(&open(4, DESK)).unwrap();
    assert!(all(&tablet).is_empty());

    let party = || Party::Client { session: 1 };
    let more: Vec<_> = (2..MOST_CLIENTS)
        .map(|_| relay.join("ada", party()).unwrap())
        .collect();
    assert!(relay.join("ada", party()).is_none());
    assert!(relay.join("eve", party()).is_some());
    assert!(
        relay
            .join("ada", Party::Machine { id: "b".into() })
            .is_some()
    );
    drop(more);
    assert!(relay.join("ada", party()).is_some());
}

#[test]
fn refusals_do_not_pile_up() {
    let relay = relay(Budget::default());
    let phone = client(&relay, "ada");
    for circuit in 1..5000 {
        phone.receive(&open(circuit, DESK)).unwrap();
        phone.refuse(circuit, CloseCode::Offline);
    }
    assert_eq!(all(&phone).len(), 1024);
}

#[test]
fn readers_that_never_read_cost_their_own_account_only() {
    let cost = HEADER + 1000 + FRAME_COST;
    let relay = relay(Budget {
        total: 100 * cost,
        account: 10 * cost,
    });
    let desk = machine(&relay, "ada", DESK);
    let phone = client(&relay, "ada");
    let bobs = machine(&relay, "bob", "mac_bob");
    let bob = client(&relay, "bob");
    bob.receive(&open(1, "mac_bob")).unwrap();
    for circuit in 1..=2 {
        phone.receive(&open(circuit, DESK)).unwrap();
    }
    all(&desk);
    all(&bobs);
    let payload = [0; 1000];
    phone.receive(&data(1, &payload)).unwrap();
    for _ in 0..9 {
        phone.receive(&data(2, &payload)).unwrap();
    }
    bob.receive(&data(1, &payload)).unwrap();
    assert_eq!(relay.state().waiting().0, 11 * cost, "at the limit");
    phone.receive(&data(1, b"a")).unwrap();
    // The one that held the most is gone, and the others go on.
    assert_eq!(all(&phone), [close(2, CloseCode::Busy)]);
    let frames = all(&desk);
    assert_eq!(frames.len(), 3);
    assert!(frames.contains(&close(2, CloseCode::Busy)));
    assert_eq!(all(&bobs), [data(1, &payload)]);
    assert_eq!(relay.state().waiting().0, 0);
}

#[test]
fn the_total_has_a_limit_of_its_own() {
    let cost = HEADER + 1000 + FRAME_COST;
    let relay = relay(Budget {
        total: 3 * cost,
        account: 100 * cost,
    });
    let mut parties = Vec::new();
    for name in ["ada", "bob"] {
        let desk = machine(&relay, name, name);
        let phone = client(&relay, name);
        phone.receive(&open(1, name)).unwrap();
        all(&desk);
        parties.push((desk, phone));
    }
    for _ in 0..2 {
        parties[0].1.receive(&data(1, &[0; 1000])).unwrap();
    }
    parties[1].1.receive(&data(1, &[0; 1000])).unwrap();
    parties[1].1.receive(&data(1, b"a")).unwrap();
    assert_eq!(all(&parties[0].1), [close(1, CloseCode::Busy)]);
    assert_eq!(all(&parties[1].0).len(), 2);
}

#[test]
fn circuits_take_turns() {
    let relay = relay(Budget::default());
    let desk = machine(&relay, "ada", DESK);
    let phone = client(&relay, "ada");
    phone.receive(&open(1, DESK)).unwrap();
    phone.receive(&open(2, DESK)).unwrap();
    all(&desk);
    for _ in 0..3 {
        phone.receive(&data(1, b"a")).unwrap();
    }
    phone.receive(&data(2, b"b")).unwrap();
    phone.ping();
    let order: Vec<_> = all(&desk).iter().map(|frame| frame[4]).collect();
    assert_eq!(order, [1, 2, 1, 1]);
    assert_eq!(all(&phone), [Frame::Ping { every: None }.encode()]);
    phone
        .receive(&Frame::Ping { every: Some(240) }.encode())
        .unwrap();
    assert_eq!(all(&phone), [Frame::Pong.encode()]);
    assert_eq!(*phone.pace.borrow(), Duration::from_secs(240));
}
