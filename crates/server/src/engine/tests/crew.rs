//! Who works in a thread, as its clients see it.

use super::{turns::follow, *};
use rustycrew_proto::{CrewId, CrewMember, CrewState, PermissionMode::*, rpc::CrewWorkGet};

fn only(view: &ThreadView) -> &CrewMember {
    assert!(view.crew.runs.is_empty());
    let [member] = &view.crew.members[..] else {
        panic!("one member, not {:?}", view.crew.members);
    };
    member
}

#[tokio::test]
async fn a_subagent_is_followed_kept_and_can_be_opened() {
    let mut world = World::new().await;
    let new = world.options(FullAccess, None);
    let id = world.create(new).await.unwrap().id;
    let (client, mut frames) = world.app.hub.connect();
    let engine = &world.app.engine;
    let mut seen = engine.view(&world.app, &id, Some(client)).await.unwrap();
    world.send(&id, "subagent").await;
    let view = world.settled(&id).await;
    let mut states = Vec::new();
    while seen.seq < view.seq {
        if let ServerFrame::Thread { seq, change, .. } = frames.recv().await.unwrap() {
            follow(&mut seen, seq, change);
            states.extend(seen.crew.members.iter().map(|member| member.state));
        }
    }
    assert_eq!(seen.crew, view.crew, "live is what a reload shows");
    assert_eq!(states.first(), Some(&CrewState::Running));
    let member = only(&view).clone();
    assert_eq!(member.state, CrewState::Done);
    assert_eq!(member.title, "Explore the project");
    assert_eq!(member.role.as_deref(), Some("Explore"));
    assert_eq!(
        member.prompt.as_deref(),
        Some("List the files and describe them.")
    );
    assert!(member.result.as_deref().unwrap().contains("entries"));
    assert!(member.ended_at.is_some(), "{member:#?}");
    assert!(member.started_at <= member.ended_at, "{member:#?}");
    assert_eq!((member.now.as_deref(), member.can_stop), (None, false));
    assert!(!member.actions.is_empty() && member.can_open);

    let ask = CrewWorkGet {
        thread_id: id.clone(),
        id: member.id.clone(),
        from: 0,
    };
    let work = world.app.engine.crew_work(&world.app, ask).await.unwrap();
    assert_eq!(
        work.prompt.as_deref(),
        Some("List the files and describe them.")
    );
    assert!(!work.open && work.items.len() >= 2);
    let nobody = CrewWorkGet {
        thread_id: id.clone(),
        id: CrewId {
            row: "nobody".into(),
            index: None,
        },
        from: 0,
    };
    let refused = world.app.engine.crew_work(&world.app, nobody).await;
    assert!(is_refused(refused, ErrorCode::NotFound));

    world.restart().await;
    assert_eq!(only(&world.view(&id).await), &member);
}

#[tokio::test]
async fn nobody_is_at_work_after_a_restart() {
    let mut world = World::new().await;
    let id = world.start_in(FullAccess, "subagent then long").await;
    world.until(&id, |view| !view.crew.members.is_empty()).await;
    world.restart().await;
    let view = world.view(&id).await;
    assert!(only(&view).state.is_over());
}

#[tokio::test]
async fn a_reverted_turn_takes_its_subagents_with_it() {
    let world = World::new().await;
    let id = world.start("hello").await;
    world.settled(&id).await;
    let view = world.turn(&id, "subagent").await;
    only(&view);
    world.revert(&id, &view.turns[1], false).await.unwrap();
    assert!(world.view(&id).await.crew.is_empty());
}
