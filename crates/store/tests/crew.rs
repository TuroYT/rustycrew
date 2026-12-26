mod common;

use common::*;
use rustycrew_proto::*;

fn agent(id: &str, turn: &str, ordinal: i64, run: bool, status: ToolStatus) -> Item {
    let mut call = ToolCall::new("Agent", ToolKind::Subagent, "Look around");
    call.status = status;
    call.input = serde_json::json!({ "prompt": "Look", "subagent_type": "Explore" });
    call.agent = Some(SubagentInfo {
        title: "Look around".into(),
        run,
        ..SubagentInfo::default()
    });
    item(id, Some(turn), ordinal, ItemBody::Tool(call))
}

fn member(row: &str, index: Option<u32>, state: CrewState) -> CrewMember {
    let row = row.into();
    CrewMember {
        state,
        ..CrewMember::new(CrewId { row, index }, "x", 5)
    }
}

/// A run `w` with two members in turn 1, a subagent `s` with a row inside in turn 2.
async fn crowd() -> (Fixture, ThreadId) {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    for (id, ordinal) in [("u1", 1), ("u2", 2)] {
        fx.store.turn_save(&turn("t", id, ordinal)).await.unwrap();
    }
    let inside = |id: &str, parent: &str, ordinal| Item {
        parent_id: Some(parent.into()),
        ..assistant(id, Some("u2"), ordinal, "Hello", false)
    };
    let mut nested = agent("n", "u2", 4, false, ToolStatus::Completed);
    nested.parent_id = Some("s".into());
    let rows = vec![
        agent("w", "u1", 1, true, ToolStatus::Running),
        agent("s", "u2", 2, false, ToolStatus::Completed),
        inside("s1", "s", 3),
        nested,
        inside("n1", "n", 5),
        assistant("other", Some("u2"), 6, "Not inside", false),
    ];
    fx.store.items_save(&t, rows).await.unwrap();
    let mut run = CrewRun::new("w".into(), "review", 4);
    run.can_stop = true;
    let members = vec![
        member("w", Some(1), CrewState::Done),
        member("w", Some(0), CrewState::Running),
    ];
    let crew = Crew::new(vec![run], members);
    let files = [(crew.members[0].id.clone(), "/c/agent-a.jsonl".to_owned())];
    fx.store.crew_save(&t, &crew, &files).await.unwrap();
    (fx, t)
}

fn ids(crew: &Crew) -> Vec<String> {
    let members = crew.members.iter().map(|member| {
        let index = member.id.index.map(|index| format!("/{index}"));
        format!("{}{}", member.id.row, index.unwrap_or_default())
    });
    let runs = crew.runs.iter().map(|run| format!("run {}", run.row));
    runs.chain(members).collect()
}

#[tokio::test]
async fn who_was_followed_is_kept_and_a_row_alone_tells_what_it_knows() {
    let (fx, t) = crowd().await;
    let crew = fx.store.crew(&t).await.unwrap();
    assert_eq!(ids(&crew), ["run w", "w/0", "w/1", "s", "n"]);
    let alone = &crew.members[2];
    assert_eq!(
        (alone.state, alone.role.as_deref()),
        (CrewState::Done, Some("Explore"))
    );
    assert_eq!(crew.members[3].parent, Some("s".into()));

    let id = crew.members[0].id.clone();
    let file = async |id: &CrewId| fx.store.crew_file(&t, id).await.unwrap();
    assert_eq!(file(&id).await.as_deref(), Some("/c/agent-a.jsonl"));
    assert_eq!(file(&alone.id).await, None);
    // Another save without the file keeps it.
    let change = Crew::new(Vec::new(), vec![member("w", Some(0), CrewState::Done)]);
    fx.store.crew_save(&t, &change, &[]).await.unwrap();
    assert!(file(&id).await.is_some());
    // Nobody belongs to a row that is not there.
    let lost = Crew::new(Vec::new(), vec![member("gone", None, CrewState::Done)]);
    fx.store.crew_save(&t, &lost, &[]).await.unwrap();
    assert_eq!(fx.store.crew(&t).await.unwrap().members.len(), 4);
    assert!(fx.store.crew(&"nobody".into()).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_work_of_a_subagent_has_what_its_own_agents_did() {
    let (fx, t) = crowd().await;
    let inside = async |row: &str| {
        let items = fx.store.crew_work(&t, &row.into()).await.unwrap();
        items
            .iter()
            .map(|item| item.id.to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(inside("s").await, ["s1", "n", "n1"]);
    assert_eq!(inside("n").await, ["n1"]);
    assert!(inside("other").await.is_empty());
}

#[tokio::test]
async fn they_go_with_their_rows_and_stop_with_the_server() {
    let (fx, t) = crowd().await;
    fx.store.recover(77).await.unwrap();
    let crew = fx.store.crew(&t).await.unwrap();
    assert_eq!(
        (crew.runs[0].state, crew.runs[0].ended_at),
        (CrewState::Stopped, Some(77))
    );
    assert!(!crew.runs[0].can_stop);
    assert_eq!(crew.members[0].state, CrewState::Stopped);
    assert_eq!(crew.members[1].state, CrewState::Done);
    assert!(
        fx.store
            .crew_file(&t, &crew.members[0].id)
            .await
            .unwrap()
            .is_some()
    );

    fx.store.truncate(&t, 2, 80).await.unwrap();
    assert_eq!(
        ids(&fx.store.crew(&t).await.unwrap()),
        ["run w", "w/0", "w/1"]
    );
    fx.store.truncate(&t, 1, 80).await.unwrap();
    assert!(fx.store.crew(&t).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_copy_has_its_own() {
    let (fx, t) = crowd().await;
    let fork: ThreadId = "fork".into();
    fx.store.thread_save(&thread("fork", "p")).await.unwrap();
    fx.store.copy_history(&t, &fork, 2).await.unwrap();
    let copy = fx.store.crew(&fork).await.unwrap();
    assert_eq!((copy.runs.len(), copy.members.len()), (1, 4));
    let row = copy.runs[0].row.clone();
    assert_ne!(row.as_str(), "w");
    assert_eq!(copy.members_of(&row).count(), 2);
    let first = copy.members_of(&row).next().unwrap().id.clone();
    assert!(fx.store.crew_file(&fork, &first).await.unwrap().is_some());
    let nested = copy
        .members
        .iter()
        .find(|member| member.parent.is_some())
        .unwrap();
    assert!(
        copy.members
            .iter()
            .any(|m| Some(&m.id.row) == nested.parent.as_ref())
    );
    assert_eq!(fx.store.crew(&t).await.unwrap().members.len(), 4);
}
