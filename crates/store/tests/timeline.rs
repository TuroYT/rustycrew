mod common;

use common::*;
use rustycrew_proto::*;

#[tokio::test]
async fn projects_round_trip_in_position_order_and_reject_a_duplicate_path() {
    let fx = fixture();
    let (mut a, mut b) = (project("a", "/work/a"), project("b", "/work/b"));
    a.position = 2;
    b.position = 1;
    fx.store.project_save(&a).await.unwrap();
    fx.store.project_save(&b).await.unwrap();

    let all = fx.store.projects().await.unwrap();
    assert_eq!(all, vec![b.clone(), a.clone()]);
    assert_eq!(
        fx.store.project(&"a".into()).await.unwrap(),
        Some(a.clone())
    );
    assert_eq!(fx.store.project_by_path("/work/b").await.unwrap(), Some(b));
    assert_eq!(fx.store.project(&"nope".into()).await.unwrap(), None);
    assert_eq!(fx.store.project_by_path("/work/nope").await.unwrap(), None);

    a.name = "renamed".into();
    a.actions.clear();
    fx.store.project_save(&a).await.unwrap();
    assert_eq!(fx.store.project(&"a".into()).await.unwrap(), Some(a));

    let clash = project("c", "/work/a");
    assert!(fx.store.project_save(&clash).await.is_err());
    assert_eq!(fx.store.projects().await.unwrap().len(), 2);
}

#[tokio::test]
async fn saving_a_thread_again_keeps_its_history_and_session() {
    let fx = with_thread().await;
    let thread_id: ThreadId = "t".into();
    fx.store.turn_save(&turn("t", "u1", 1)).await.unwrap();
    fx.store
        .items_save(&thread_id, vec![user("i1", Some("u1"), 1, "hello")])
        .await
        .unwrap();
    let session = rustycrew_store::NativeSession {
        agent: "claude".into(),
        native_id: "native-1".into(),
    };
    fx.store
        .session_set(&thread_id, Some(session.clone()))
        .await
        .unwrap();

    let mut changed = thread("t", "p");
    changed.title = "New title".into();
    changed.status = ThreadStatus::Running;
    changed.workspace.branch = Some("crew/x".into());
    changed.pull_request = Some(PullRequest {
        number: 4,
        url: "https://example.test/4".into(),
        title: "A change".into(),
        state: PrState::Open,
        checks: CheckState::Pending,
        base: "main".into(),
        head: "crew/x".into(),
    });
    changed.context = Some(ContextUsage {
        used: 10,
        window: Some(100),
        auto_compact_at: Some(80),
    });
    changed.reason = Some(StatusReason::UsageLimited {
        resets_at: Some(77),
    });
    changed.pinned = true;
    changed.pin_order_key = Some("n".into());
    changed.active_order_key = Some("b".into());
    changed.active_order_at = Some(1);
    changed.settled_at = Some(2);
    changed.unsettled_at = Some(3);
    changed.auto_settle = false;
    changed.watch_pull_request = Some(false);
    changed.snoozed_until = Some(SNOOZE_FOREVER);
    changed.snoozed_at = Some(4);
    changed.woke_at = Some(5);
    changed.last_visited_at = Some(6);
    changed.last_user_message_at = Some(7);
    changed.turn_started_at = Some(8);
    changed.last_turn_ended_at = Some(9);
    changed.last_turn_outcome = Some(TurnOutcome::Failed);
    changed.origin = Some(ThreadOrigin {
        kind: OriginKind::Fork,
        thread_id: Some("other".into()),
    });
    fx.store.thread_save(&changed).await.unwrap();

    assert_eq!(fx.store.thread(&thread_id).await.unwrap(), Some(changed));
    assert_eq!(fx.store.turns(&thread_id).await.unwrap().len(), 1);
    assert_eq!(fx.store.last_ordinal(&thread_id).await.unwrap(), 1);
    assert_eq!(fx.store.session(&thread_id).await.unwrap(), Some(session));

    fx.store.session_set(&thread_id, None).await.unwrap();
    assert_eq!(fx.store.session(&thread_id).await.unwrap(), None);
    fx.store.session_set(&thread_id, None).await.unwrap();
}

#[tokio::test]
async fn threads_come_newest_first_and_archived_ones_are_apart() {
    let fx = fixture();
    fx.store
        .project_save(&project("p", "/work/p"))
        .await
        .unwrap();
    for (id, at) in [
        ("old", 10),
        ("new", 30),
        ("mid", 20),
        ("tie-b", 20),
        ("tie-a", 20),
    ] {
        let mut t = thread(id, "p");
        t.last_activity_at = at;
        fx.store.thread_save(&t).await.unwrap();
    }
    let mut hidden = thread("hidden", "p");
    hidden.archived_at = Some(99);
    hidden.last_activity_at = 99;
    fx.store.thread_save(&hidden).await.unwrap();

    let live: Vec<_> = fx
        .store
        .threads(false)
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.id.to_string())
        .collect();
    assert_eq!(live, ["new", "mid", "tie-a", "tie-b", "old"]);
    let archived = fx.store.threads(true).await.unwrap();
    assert_eq!(archived.len(), 1);
    assert_eq!(archived[0].id.as_str(), "hidden");

    let mut back = hidden.clone();
    back.archived_at = None;
    fx.store.thread_save(&back).await.unwrap();
    assert!(fx.store.threads(true).await.unwrap().is_empty());
    assert_eq!(fx.store.threads(false).await.unwrap().len(), 6);
}

#[tokio::test]
async fn deleting_a_thread_or_project_removes_everything_under_it() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    fx.store.thread_save(&thread("t2", "p")).await.unwrap();
    fx.store.turn_save(&turn("t", "u1", 1)).await.unwrap();
    fx.store
        .items_save(&t, vec![user("i1", Some("u1"), 1, "needle")])
        .await
        .unwrap();
    fx.store.claim_key(&t, "k", 5).await.unwrap();
    fx.store
        .session_set(
            &t,
            Some(rustycrew_store::NativeSession {
                agent: "c".into(),
                native_id: "n".into(),
            }),
        )
        .await
        .unwrap();

    fx.store.thread_delete(&t).await.unwrap();
    fx.store.thread_delete(&t).await.unwrap();
    assert_eq!(fx.store.thread(&t).await.unwrap(), None);
    assert!(fx.store.turns(&t).await.unwrap().is_empty());
    assert!(fx.store.messages(&t).await.unwrap().is_empty());
    assert_eq!(fx.store.session(&t).await.unwrap(), None);
    assert!(fx.store.search("needle", 5).await.unwrap().is_empty());
    assert!(
        fx.store.claim_key(&t, "k", 6).await.is_err(),
        "the thread is gone"
    );

    let gone = fx.store.project_delete(&"p".into()).await.unwrap();
    assert_eq!(gone, vec![ThreadId::from("t2")]);
    assert!(fx.store.projects().await.unwrap().is_empty());
    assert!(fx.store.threads(false).await.unwrap().is_empty());
    assert!(
        fx.store
            .project_delete(&"p".into())
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn items_for_an_unknown_thread_are_refused() {
    let fx = fixture();
    let err = fx
        .store
        .items_save(&"ghost".into(), vec![user("i", None, 1, "x")])
        .await
        .unwrap_err();
    assert!(err.to_string().contains("FOREIGN KEY"), "{err}");
}

#[tokio::test]
async fn items_page_backwards_with_exact_edges() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    let all: Vec<Item> = (1..=5)
        .map(|n| user(&format!("i{n}"), None, n * 10, "x"))
        .collect();
    fx.store.items_save(&t, all).await.unwrap();

    let (page, more) = fx.store.items_before(&t, None, 2).await.unwrap();
    assert_eq!((ids(&page), more), (vec!["i4", "i5"], true));
    let (page, more) = fx.store.items_before(&t, Some(40), 2).await.unwrap();
    assert_eq!((ids(&page), more), (vec!["i2", "i3"], true));
    let (page, more) = fx.store.items_before(&t, Some(30), 2).await.unwrap();
    assert_eq!(
        (ids(&page), more),
        (vec!["i1", "i2"], false),
        "exactly the rest: nothing older"
    );
    let (page, more) = fx.store.items_before(&t, None, 5).await.unwrap();
    assert_eq!((page.len(), more), (5, false), "limit equal to the count");
    let (page, more) = fx.store.items_before(&t, None, 4).await.unwrap();
    assert_eq!((page.len(), more), (4, true), "one under the count");
    let (page, more) = fx.store.items_before(&t, None, u32::MAX).await.unwrap();
    assert_eq!((page.len(), more), (5, false));
    let (page, more) = fx.store.items_before(&t, None, 0).await.unwrap();
    assert_eq!((page.len(), more), (0, true));
    let (page, more) = fx.store.items_before(&t, Some(10), 3).await.unwrap();
    assert_eq!((page.len(), more), (0, false), "before the first item");
    let (page, more) = fx.store.items_before(&t, Some(i64::MIN), 3).await.unwrap();
    assert_eq!((page.len(), more), (0, false));
    let (page, more) = fx
        .store
        .items_before(&"other".into(), None, 3)
        .await
        .unwrap();
    assert_eq!((page.len(), more), (0, false));
}

#[tokio::test]
async fn a_single_item_pages_and_empty_threads_have_ordinal_zero() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    assert_eq!(fx.store.last_ordinal(&t).await.unwrap(), 0);
    fx.store.items_save(&t, Vec::new()).await.unwrap();
    fx.store
        .items_save(&t, vec![user("only", None, 7, "x")])
        .await
        .unwrap();
    assert_eq!(fx.store.last_ordinal(&t).await.unwrap(), 7);
    let (page, more) = fx.store.items_before(&t, None, 1).await.unwrap();
    assert_eq!((ids(&page), more), (vec!["only"], false));
}

#[tokio::test]
async fn every_kind_of_item_round_trips() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    let bodies = vec![
        ItemBody::User {
            text: "héllo 🎉".into(),
            attachments: vec![attachment("a1")],
            comments: vec![ReviewComment {
                path: "a.rs".into(),
                start_line: 1,
                end_line: 2,
                excerpt: "x".into(),
                text: "y".into(),
            }],
            fresh: false,
            state: MessageState::Read,
        },
        ItemBody::Assistant {
            text: "answer".into(),
            streaming: false,
        },
        ItemBody::Reasoning {
            text: "hmm".into(),
            streaming: true,
        },
        ItemBody::Todo {
            steps: vec![PlanStep {
                text: "a".into(),
                status: StepStatus::Active,
            }],
        },
        ItemBody::Plan {
            markdown: "# plan".into(),
        },
        ItemBody::Notice {
            level: NoticeLevel::Warning,
            text: "careful".into(),
        },
        compacted(),
        ItemBody::Answered {
            questions: vec![Question {
                id: "q".into(),
                header: "Where".into(),
                text: "Which folder?".into(),
                options: Vec::new(),
                multiple: false,
                allow_other: true,
            }],
            answers: [("q".to_owned(), vec!["src".to_owned()])].into(),
        },
        ItemBody::Setup {
            steps: vec![SetupStep {
                label: "Check out files".into(),
                state: SetupState::Done,
                started_at: Some(1),
                ended_at: Some(2),
            }],
            output: "ok".into(),
        },
    ];
    let mut items: Vec<Item> = bodies
        .into_iter()
        .enumerate()
        .map(|(n, b)| item(&format!("i{n}"), None, n as i64 + 1, b))
        .collect();
    let mut call = tool("tool", None, 10, ToolStatus::Completed);
    call.parent_id = Some("i0".into());
    if let ItemBody::Tool(c) = &mut call.body {
        c.exit_code = Some(2);
        c.output_truncated = true;
        c.changes = vec![FileChange {
            path: "a".into(),
            kind: ChangeKind::Added,
            patch: Some("+x".into()),
        }];
        c.ended_at = Some(9);
        c.background = true;
        c.agent = Some(SubagentInfo {
            title: "Explore".into(),
            model: Some("m".into()),
            tokens: Some(5),
            ..SubagentInfo::default()
        });
    }
    items.push(call);
    fx.store.items_save(&t, items.clone()).await.unwrap();
    let (back, _) = fx.store.items_before(&t, None, 100).await.unwrap();
    assert_eq!(back, items);
}

#[tokio::test]
async fn messages_are_user_and_assistant_text_in_order() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    fx.store
        .items_save(
            &t,
            vec![
                tool("tool", None, 2, ToolStatus::Completed),
                assistant("a", None, 3, "answer", false),
                user("u", None, 1, "question"),
                item("n", None, 4, compacted()),
            ],
        )
        .await
        .unwrap();
    let messages = fx.store.messages(&t).await.unwrap();
    assert_eq!(ids(&messages), ["u", "a"]);
    assert!(fx.store.messages(&"other".into()).await.unwrap().is_empty());
}

#[tokio::test]
async fn saving_an_item_replaces_it_and_can_move_it() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    fx.store
        .items_save(&t, vec![assistant("a", Some("u1"), 1, "one", true)])
        .await
        .unwrap();
    fx.store
        .items_save(&t, vec![assistant("a", Some("u1"), 1, "one two", true)])
        .await
        .unwrap();
    let mut moved = assistant("a", Some("u2"), 5, "final", false);
    moved.parent_id = Some("p".into());
    fx.store.items_save(&t, vec![moved.clone()]).await.unwrap();
    let (page, _) = fx.store.items_before(&t, None, 10).await.unwrap();
    assert_eq!(page, vec![moved]);
    assert_eq!(fx.store.last_ordinal(&t).await.unwrap(), 5);
}

#[tokio::test]
async fn two_items_cannot_share_an_ordinal_and_a_failed_batch_changes_nothing() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    fx.store
        .items_save(&t, vec![user("a", None, 1, "x")])
        .await
        .unwrap();
    let err = fx
        .store
        .items_save(&t, vec![user("b", None, 2, "x"), user("c", None, 1, "x")])
        .await
        .unwrap_err();
    assert!(err.to_string().contains("UNIQUE"), "{err}");
    let (page, _) = fx.store.items_before(&t, None, 10).await.unwrap();
    assert_eq!(ids(&page), ["a"], "b was rolled back with c");
}

#[tokio::test]
async fn turns_round_trip_with_every_checkpoint() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    let mut a = turn("t", "u2", 2);
    a.checkpoint = Checkpoint::Ready {
        files: 3,
        additions: 40,
        deletions: 5,
    };
    a.usage = Some(TokenUsage {
        input: 1,
        output: 2,
        cache_read: 3,
        cache_write: 4,
        cost_usd: Some(0.5),
    });
    a.status = TurnStatus::Failed;
    a.error = Some("boom".into());
    let mut b = turn("t", "u1", 1);
    b.checkpoint = Checkpoint::Pending;
    b.ended_at = None;
    b.status = TurnStatus::Running;
    fx.store.turn_save(&a).await.unwrap();
    fx.store.turn_save(&b).await.unwrap();
    assert_eq!(fx.store.turns(&t).await.unwrap(), vec![b.clone(), a]);

    b.status = TurnStatus::Completed;
    b.checkpoint = Checkpoint::Unavailable;
    fx.store.turn_save(&b).await.unwrap();
    assert_eq!(fx.store.turns(&t).await.unwrap()[0], b);
    assert!(
        fx.store.turn_save(&turn("t", "dup", 1)).await.is_err(),
        "ordinal 1 is taken"
    );
}

async fn three_turns(fx: &Fixture) {
    let t: ThreadId = "t".into();
    for n in 1..=3u32 {
        fx.store
            .turn_save(&turn("t", &format!("u{n}"), n))
            .await
            .unwrap();
    }
    let mut items = vec![item(
        "note",
        None,
        1,
        ItemBody::Notice {
            level: NoticeLevel::Info,
            text: "before".into(),
        },
    )];
    for n in 1..=3i64 {
        let turn = format!("u{n}");
        items.push(user(
            &format!("q{n}"),
            Some(&turn),
            n * 10,
            &format!("question {n}"),
        ));
        let mut sub = tool(
            &format!("s{n}"),
            Some(&turn),
            n * 10 + 1,
            ToolStatus::Completed,
        );
        sub.parent_id = Some(format!("q{n}").into());
        items.push(sub);
        items.push(assistant(
            &format!("a{n}"),
            Some(&turn),
            n * 10 + 2,
            &format!("answer {n}"),
            false,
        ));
    }
    // A note between turn 2 and 3 that belongs to no turn.
    items.push(item("late", None, 25, compacted()));
    fx.store.items_save(&t, items).await.unwrap();
}

#[tokio::test]
async fn truncate_removes_the_turn_the_later_ones_and_their_items() {
    let fx = with_thread().await;
    three_turns(&fx).await;
    let t: ThreadId = "t".into();
    fx.store
        .request_save(&Request {
            id: "r2".into(),
            thread_id: "t".into(),
            turn_id: "u2".into(),
            item_id: None,
            created_at: 1,
            body: RequestBody::Plan {
                markdown: "m".into(),
            },
        })
        .await
        .unwrap();
    fx.store
        .request_save(&Request {
            id: "r1".into(),
            thread_id: "t".into(),
            turn_id: "u1".into(),
            item_id: None,
            created_at: 1,
            body: RequestBody::Plan {
                markdown: "m".into(),
            },
        })
        .await
        .unwrap();

    let (turns, items) = fx.store.truncate(&t, 2, 9).await.unwrap();
    assert_eq!(turns, vec![TurnId::from("u2"), TurnId::from("u3")]);
    let items: Vec<_> = items.iter().map(ItemId::as_str).collect();
    assert_eq!(items, ["q2", "s2", "a2", "late", "q3", "s3", "a3"]);

    assert_eq!(fx.store.turns(&t).await.unwrap().len(), 1);
    let (left, more) = fx.store.items_before(&t, None, 50).await.unwrap();
    assert_eq!(ids(&left), ["note", "q1", "s1", "a1"]);
    assert!(!more);
    assert_eq!(
        fx.store.requests(&t).await.unwrap().len(),
        1,
        "only the request of turn 1 stays"
    );
    assert!(fx.store.search("question", 9).await.unwrap().len() == 1);
    assert!(fx.store.search("answer", 9).await.unwrap().len() == 1);
    for removed in ["2", "3"] {
        assert!(
            fx.store.search(removed, 9).await.unwrap().is_empty(),
            "text {removed} is out of the index"
        );
    }
}

#[tokio::test]
async fn truncate_edges() {
    let fx = with_thread().await;
    three_turns(&fx).await;
    let t: ThreadId = "t".into();
    let (turns, items) = fx.store.truncate(&t, 4, 9).await.unwrap();
    assert!(turns.is_empty() && items.is_empty(), "past the last turn");
    assert_eq!(fx.store.turns(&t).await.unwrap().len(), 3);
    let (turns, items) = fx.store.truncate(&"other".into(), 1, 9).await.unwrap();
    assert!(turns.is_empty() && items.is_empty());

    let (turns, items) = fx.store.truncate(&t, 3, 9).await.unwrap();
    assert_eq!((turns.len(), items.len()), (1, 3), "the last turn alone");
    let (turns, items) = fx.store.truncate(&t, 0, 9).await.unwrap();
    assert_eq!(turns.len(), 2);
    assert_eq!(items.len(), 7, "everything from the first removed item on");
    let (left, _) = fx.store.items_before(&t, None, 50).await.unwrap();
    assert_eq!(ids(&left), ["note"], "a note before the first turn stays");
    assert_eq!(fx.store.last_ordinal(&t).await.unwrap(), 1);
}

#[tokio::test]
async fn copy_history_copies_turns_and_items_under_fresh_ids() {
    let fx = with_thread().await;
    three_turns(&fx).await;
    fx.store.thread_save(&thread("fork", "p")).await.unwrap();
    let (from, to): (ThreadId, ThreadId) = ("t".into(), "fork".into());

    fx.store.copy_history(&from, &to, 2).await.unwrap();
    let turns = fx.store.turns(&to).await.unwrap();
    assert_eq!(turns.iter().map(|t| t.ordinal).collect::<Vec<_>>(), [1, 2]);
    let original = fx.store.turns(&from).await.unwrap();
    assert!(
        turns.iter().all(|t| original.iter().all(|o| o.id != t.id)),
        "fresh turn ids"
    );
    assert!(turns.iter().all(|t| t.thread_id.as_str() == "fork"));

    let (copied, _) = fx.store.items_before(&to, None, 50).await.unwrap();
    assert_eq!(copied.len(), 7, "the note and two turns of three items");
    let (source, _) = fx.store.items_before(&from, None, 50).await.unwrap();
    assert!(
        copied.iter().all(|c| source.iter().all(|s| s.id != c.id)),
        "fresh item ids"
    );
    let ordinals: Vec<_> = copied.iter().map(|i| i.ordinal).collect();
    assert_eq!(
        ordinals,
        [1, 10, 11, 12, 20, 21, 22],
        "the late note comes after the cut"
    );
    let turn_ids: Vec<_> = turns.iter().map(|t| t.id.clone()).collect();
    for c in &copied {
        if let Some(turn) = &c.turn_id {
            assert!(turn_ids.contains(turn), "items point at the copied turns");
        }
    }
    let sub = copied
        .iter()
        .find(|i| matches!(i.body, ItemBody::Tool(_)) && i.ordinal == 11)
        .unwrap();
    let parent = copied.iter().find(|i| i.ordinal == 10).unwrap();
    assert_eq!(
        sub.parent_id.as_ref(),
        Some(&parent.id),
        "parent links follow the copy"
    );
    assert_eq!(fx.store.messages(&to).await.unwrap().len(), 4);
    assert_eq!(
        fx.store.search("question", 9).await.unwrap().len(),
        2,
        "both threads are searchable"
    );
    assert_eq!(
        fx.store.turns(&from).await.unwrap().len(),
        3,
        "the source is untouched"
    );
}

#[tokio::test]
async fn copy_history_edges() {
    let fx = with_thread().await;
    three_turns(&fx).await;
    fx.store.thread_save(&thread("fork", "p")).await.unwrap();
    let (from, to): (ThreadId, ThreadId) = ("t".into(), "fork".into());

    fx.store.copy_history(&from, &to, 0).await.unwrap();
    assert!(fx.store.turns(&to).await.unwrap().is_empty());
    fx.store
        .copy_history(&"nobody".into(), &to, 3)
        .await
        .unwrap();
    assert!(fx.store.turns(&to).await.unwrap().is_empty());

    assert!(
        fx.store
            .copy_history(&from, &"ghost".into(), 1)
            .await
            .is_err()
    );
    assert!(fx.store.turns(&"ghost".into()).await.unwrap().is_empty());

    fx.store.copy_history(&from, &to, 99).await.unwrap();
    assert_eq!(fx.store.turns(&to).await.unwrap().len(), 3);
    assert!(
        fx.store.copy_history(&from, &to, 1).await.is_err(),
        "ordinals already used"
    );
    assert_eq!(
        fx.store.turns(&to).await.unwrap().len(),
        3,
        "the failed copy left nothing behind"
    );
}

#[tokio::test]
async fn files_of_a_removed_message_live_as_long_as_a_new_upload() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    for (n, file) in [(1, "kept"), (2, "freed")] {
        fx.store
            .attachment_add(&attachment(file), 10)
            .await
            .unwrap();
        let turn_id = format!("u{n}");
        fx.store.turn_save(&turn("t", &turn_id, n)).await.unwrap();
        let body = ItemBody::User {
            text: "see".into(),
            attachments: vec![attachment(file)],
            comments: vec![],
            fresh: false,
            state: MessageState::Sent,
        };
        let row = item(file, Some(&turn_id), i64::from(n), body);
        fx.store.items_save(&t, vec![row]).await.unwrap();
    }
    fx.store.truncate(&t, 2, 500).await.unwrap();
    assert!(fx.store.attachments_prune(500).await.unwrap().is_empty());
    assert_eq!(
        fx.store.attachments_prune(501).await.unwrap(),
        vec![AttachmentId::from("freed")]
    );
}

#[tokio::test]
async fn copied_user_messages_keep_their_attachments_alive() {
    let fx = with_thread().await;
    let t: ThreadId = "t".into();
    fx.store.thread_save(&thread("fork", "p")).await.unwrap();
    fx.store.turn_save(&turn("t", "u1", 1)).await.unwrap();
    fx.store
        .attachment_add(&attachment("pic"), 10)
        .await
        .unwrap();
    let body = ItemBody::User {
        text: "see".into(),
        attachments: vec![attachment("pic")],
        comments: vec![],
        fresh: false,
        state: MessageState::Sent,
    };
    fx.store
        .items_save(&t, vec![item("q", Some("u1"), 1, body)])
        .await
        .unwrap();
    fx.store.copy_history(&t, &"fork".into(), 1).await.unwrap();
    fx.store.thread_delete(&t).await.unwrap();
    assert!(
        fx.store.attachments_prune(1_000).await.unwrap().is_empty(),
        "the fork still uses it"
    );
    fx.store.thread_delete(&"fork".into()).await.unwrap();
    assert_eq!(
        fx.store.attachments_prune(1_000).await.unwrap(),
        vec![AttachmentId::from("pic")]
    );
}

fn setup(states: [SetupState; 3]) -> ItemBody {
    let step = |state| SetupStep {
        label: "step".into(),
        state,
        started_at: None,
        ended_at: None,
    };
    ItemBody::Setup {
        steps: states.map(step).into(),
        output: String::new(),
    }
}

fn states(body: &ItemBody) -> Vec<SetupState> {
    match body {
        ItemBody::Setup { steps, .. } => steps.iter().map(|step| step.state).collect(),
        other => panic!("not a setup: {other:?}"),
    }
}

#[tokio::test]
async fn recover_closes_what_a_crash_left_open() {
    let fx = fixture();
    let s = &fx.store;
    s.project_save(&project("p", "/work/p")).await.unwrap();
    for id in ["busy", "asks", "failed", "calm", "queued", "done"] {
        s.thread_save(&thread(id, "p")).await.unwrap();
    }
    let status = |id: &str, status| {
        let mut t = thread(id, "p");
        t.status = status;
        t
    };
    s.thread_save(&status("busy", ThreadStatus::Running))
        .await
        .unwrap();
    s.thread_save(&status("asks", ThreadStatus::NeedsApproval))
        .await
        .unwrap();
    s.thread_save(&status("failed", ThreadStatus::Failed))
        .await
        .unwrap();

    let mut running = turn("busy", "u1", 1);
    running.status = TurnStatus::Running;
    running.ended_at = None;
    running.checkpoint = Checkpoint::Pending;
    s.turn_save(&running).await.unwrap();
    let mut running2 = turn("asks", "u1", 1);
    running2.status = TurnStatus::Running;
    running2.ended_at = None;
    s.turn_save(&running2).await.unwrap();
    let mut ended = turn("done", "u1", 1);
    ended.checkpoint = Checkpoint::Pending;
    s.turn_save(&ended).await.unwrap();
    let mut ready = turn("calm", "u1", 1);
    ready.checkpoint = Checkpoint::Ready {
        files: 1,
        additions: 2,
        deletions: 3,
    };
    s.turn_save(&ready).await.unwrap();

    s.items_save(
        &"busy".into(),
        vec![
            assistant("stream", Some("u1"), 1, "partial answer", true),
            item(
                "think",
                Some("u1"),
                2,
                ItemBody::Reasoning {
                    text: "thinking".into(),
                    streaming: true,
                },
            ),
            tool("running", Some("u1"), 3, ToolStatus::Running),
            item(
                "compact",
                Some("u1"),
                5,
                ItemBody::Compacted {
                    state: CompactState::Running,
                    before: Some(9),
                    after: None,
                    reason: None,
                },
            ),
            item(
                "setup",
                None,
                6,
                setup([SetupState::Done, SetupState::Running, SetupState::Pending]),
            ),
            tool("finished", Some("u1"), 4, ToolStatus::Completed),
        ],
    )
    .await
    .unwrap();
    s.request_save(&Request {
        id: "r".into(),
        thread_id: "asks".into(),
        turn_id: "u1".into(),
        item_id: None,
        created_at: 1,
        body: RequestBody::Plan {
            markdown: "m".into(),
        },
    })
    .await
    .unwrap();
    // What was left behind by a finished turn, and a limit that has not ended.
    for (id, reason) in [
        (
            "done",
            StatusReason::Background {
                count: 1,
                quiet: false,
            },
        ),
        ("calm", StatusReason::UsageLimited { resets_at: Some(7) }),
    ] {
        let mut resting = thread(id, "p");
        resting.reason = Some(reason);
        resting.subagent_count = 1;
        s.thread_save(&resting).await.unwrap();
        assert_eq!(s.thread(&id.into()).await.unwrap(), Some(resting));
        s.items_save(&id.into(), vec![tool("left", None, 1, ToolStatus::Running)])
            .await
            .unwrap();
    }
    let queued = |id: &str| QueuedMessage {
        id: id.into(),
        text: "later".into(),
        attachments: vec![],
        comments: vec![],
        fresh: false,
        created_at: 1,
    };
    s.queue_set(&"queued".into(), vec![queued("q1")])
        .await
        .unwrap();
    s.queue_set(&"busy".into(), vec![queued("q2")])
        .await
        .unwrap();

    assert!(
        s.search("partial", 5).await.unwrap().is_empty(),
        "streaming text is not indexed yet"
    );
    let recovery = s.recover(9_000).await.unwrap();
    assert_eq!(
        recovery.interrupted,
        vec![ThreadId::from("asks"), ThreadId::from("busy")]
    );

    for (id, reason) in [
        ("done", None),
        (
            "calm",
            Some(StatusReason::UsageLimited { resets_at: Some(7) }),
        ),
    ] {
        let resting = s.thread(&id.into()).await.unwrap().unwrap();
        assert_eq!(
            (resting.reason, resting.subagent_count),
            (reason, 0),
            "{id}"
        );
    }

    let stopped = s.thread(&"busy".into()).await.unwrap().unwrap();
    assert_eq!(stopped.last_turn_ended_at, Some(9_000));
    assert_eq!(stopped.last_turn_outcome, Some(TurnOutcome::Interrupted));
    let (rows, _) = s.items_before(&"busy".into(), None, 10).await.unwrap();
    assert!(rows.iter().all(|row| row.ended_at.is_some()));
    let body = |id: &str| rows.iter().find(|row| row.id.as_str() == id).unwrap();
    assert!(matches!(
        &body("compact").body,
        ItemBody::Compacted {
            state: CompactState::Stopped,
            before: Some(9),
            reason: None,
            ..
        }
    ));
    let ended = [SetupState::Done, SetupState::Failed, SetupState::Skipped];
    assert_eq!(states(&body("setup").body), ended);

    let turns = s.turns(&"busy".into()).await.unwrap();
    assert_eq!(turns[0].status, TurnStatus::Interrupted);
    assert_eq!(turns[0].ended_at, Some(9_000));
    assert_eq!(turns[0].checkpoint, Checkpoint::Unavailable);
    assert_eq!(
        s.turns(&"done".into()).await.unwrap()[0].checkpoint,
        Checkpoint::Unavailable
    );
    assert_eq!(
        s.turns(&"calm".into()).await.unwrap()[0].checkpoint,
        ready.checkpoint,
        "a ready snapshot stays"
    );
    assert_eq!(
        s.turns(&"calm".into()).await.unwrap()[0].status,
        TurnStatus::Completed
    );

    let (items, _) = s.items_before(&"busy".into(), None, 10).await.unwrap();
    assert!(
        matches!(&items[0].body, ItemBody::Assistant { streaming: false, text } if text == "partial answer")
    );
    assert!(matches!(
        &items[1].body,
        ItemBody::Reasoning {
            streaming: false,
            ..
        }
    ));
    match &items[2].body {
        ItemBody::Tool(c) => {
            assert_eq!((c.status, c.ended_at), (ToolStatus::Cancelled, Some(9_000)))
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(&items[3].body, ItemBody::Tool(c) if c.status == ToolStatus::Completed));
    assert_eq!(
        s.search("partial", 5).await.unwrap().len(),
        1,
        "closed text becomes searchable"
    );

    assert!(s.requests(&"asks".into()).await.unwrap().is_empty());
    let statuses: Vec<_> = s
        .threads(false)
        .await
        .unwrap()
        .into_iter()
        .map(|t| (t.id.to_string(), t.status, t.queue_paused))
        .collect();
    for (id, status, paused) in statuses {
        let expected = if id == "failed" {
            ThreadStatus::Failed
        } else {
            ThreadStatus::Idle
        };
        assert_eq!(status, expected, "{id}");
        assert_eq!(paused, id == "queued" || id == "busy", "{id}");
    }

    let again = s.recover(9_500).await.unwrap();
    assert!(again.interrupted.is_empty(), "nothing is left to close");
    assert_eq!(
        s.turns(&"busy".into()).await.unwrap()[0].ended_at,
        Some(9_000)
    );
}

#[tokio::test]
async fn recover_queues_what_the_agent_had_not_read() {
    let fx = fixture();
    let s = &fx.store;
    s.project_save(&project("p", "/work/p")).await.unwrap();
    let message = |id: &str, turn: &str, ordinal, state| {
        let body = ItemBody::User {
            text: format!("text of {id}"),
            attachments: vec![],
            comments: vec![],
            fresh: false,
            state,
        };
        item(id, Some(turn), ordinal, body)
    };
    for id in ["crashed", "ended"] {
        s.thread_save(&thread(id, "p")).await.unwrap();
        let mut last = turn(id, "t", 1);
        if id == "crashed" {
            last.status = TurnStatus::Running;
            last.ended_at = None;
        }
        s.turn_save(&last).await.unwrap();
        let rows = [
            ("first", 1, MessageState::Sent),
            ("read", 2, MessageState::Read),
            ("one", 3, MessageState::Pending),
            ("two", 4, MessageState::Pending),
        ];
        let rows = rows.map(|(name, at, state)| message(&format!("{id}-{name}"), "t", at, state));
        s.items_save(&id.into(), rows.into()).await.unwrap();
        let waiting = QueuedMessage {
            id: format!("{id}-waiting").into(),
            text: "later".into(),
            attachments: vec![],
            comments: vec![],
            fresh: false,
            created_at: 1,
        };
        s.queue_set(&id.into(), vec![waiting]).await.unwrap();
    }
    for _ in 0..2 {
        s.recover(9_000).await.unwrap();
        let queue = s.queue(&"crashed".into()).await.unwrap();
        let texts: Vec<_> = queue.iter().map(|message| &*message.text).collect();
        assert_eq!(
            texts,
            ["text of crashed-one", "text of crashed-two", "later"]
        );
    }
    let crashed = s.thread(&"crashed".into()).await.unwrap().unwrap();
    assert!(crashed.queue_paused);
    let (items, _) = s.items_before(&"crashed".into(), None, 10).await.unwrap();
    let states: Vec<_> = items
        .iter()
        .map(|item| match &item.body {
            ItemBody::User { state, .. } => *state,
            other => panic!("{other:?}"),
        })
        .collect();
    use MessageState::*;
    assert_eq!(states, [Sent, Read, Cancelled, Cancelled]);
    assert_eq!(s.queue(&"ended".into()).await.unwrap().len(), 1);
}

#[tokio::test]
async fn recover_on_an_empty_database_is_fine() {
    let fx = fixture();
    assert!(fx.store.recover(1).await.unwrap().interrupted.is_empty());
}
