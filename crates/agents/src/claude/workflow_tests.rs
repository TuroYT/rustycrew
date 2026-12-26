use super::*;
use serde_json::json;

const NOW: Millis = 1_000_000;

fn entry(index: u32, more: Value) -> Value {
    let mut entry = json!({
        "type": "workflow_agent", "index": index, "label": format!("agent {index}"),
        "phaseIndex": 1, "phaseTitle": "Look", "state": "start", "queuedAt": NOW + 1,
    });
    let fields = entry.as_object_mut().unwrap();
    fields.extend(more.as_object().unwrap().clone());
    entry
}

struct Run(Workflows);

impl Run {
    fn new() -> Self {
        let mut flows = Workflows::default();
        let start =
            json!({ "task_id": "t", "workflow_name": "review", "description": "All of it" });
        flows.note("row", &start, NOW);
        Self(flows)
    }

    fn tell(&mut self, entries: Value) {
        let frame = json!({ "workflow_progress": entries });
        self.0.progress("row", &frame, NOW + 50);
    }

    fn end(&mut self, status: &str) {
        let frame = json!({ "status": status, "summary": "It ended" });
        self.0.ended("row", &frame, NOW + 99);
    }

    fn member(&self, index: u32) -> &CrewMember {
        &self.0.runs[0].members[&index].shown
    }

    fn states(&self) -> Vec<CrewState> {
        let members = self.0.runs[0].members.values();
        members.map(|member| member.shown.state).collect()
    }
}

use CrewState::*;

#[test]
fn who_waits_for_a_place_is_told_from_who_works() {
    let mut run = Run::new();
    run.tell(json!([
        { "type": "workflow_phase", "index": 2, "title": "Fix" },
        entry(1, json!({ "startedAt": NOW + 2, "agentId": "a1" })),
        entry(2, json!({})),
        entry(3, json!({ "state": "progress", "startedAt": NOW + 3, "tokens": 10,
            "toolCalls": 2, "lastToolName": "Read", "lastToolSummary": "src/main.rs" })),
    ]));
    assert_eq!(run.states(), [Running, Queued, Running]);
    assert_eq!(run.member(2).started_at, None);
    assert_eq!(run.member(3).now.as_deref(), Some("Read src/main.rs"));
    let shown = &run.0.runs[0].run;
    let phases: Vec<_> = shown.phases.iter().map(|phase| phase.index).collect();
    assert_eq!(phases, [1, 2]);
    assert_eq!((shown.tokens, shown.tool_calls), (Some(10), Some(2)));
    assert_eq!((shown.name.as_str(), shown.can_stop), ("review", true));
}

#[test]
fn only_what_changed_is_told() {
    let mut run = Run::new();
    run.tell(json!([entry(1, json!({})), entry(2, json!({}))]));
    let all = run.0.take().unwrap();
    assert_eq!((all.crew.runs.len(), all.crew.members.len()), (1, 2));
    assert!(run.0.take().is_none());
    run.tell(json!([
        entry(1, json!({})),
        entry(2, json!({ "startedAt": NOW + 9 }))
    ]));
    let some = run.0.take().unwrap();
    assert_eq!((some.crew.runs.len(), some.crew.members.len()), (0, 1));
    assert_eq!(some.crew.members[0].id.index, Some(2));
}

#[test]
fn a_late_report_takes_nothing_back() {
    let mut run = Run::new();
    let done = json!({ "state": "done", "startedAt": NOW + 2, "durationMs": 5, "tokens": 70,
        "resultPreview": "All good" });
    run.tell(json!([entry(1, done)]));
    run.tell(json!([entry(
        1,
        json!({ "state": "progress", "startedAt": NOW + 2, "tokens": 60 })
    )]));
    run.tell(json!([entry(1, json!({}))]));
    run.tell(json!([entry(
        1,
        json!({ "state": "error", "error": "late" })
    )]));
    let member = run.member(1);
    assert_eq!((member.state, member.tokens), (Done, Some(70)));
    assert_eq!(member.ended_at, Some(NOW + 7));
    assert!(member.now.is_none());

    run.tell(json!([entry(2, json!({ "startedAt": NOW + 2 }))]));
    run.tell(json!([entry(2, json!({}))]));
    assert_eq!(
        run.member(2).state,
        Running,
        "nobody goes back into the queue"
    );
}

#[test]
fn a_new_attempt_starts_afresh_and_an_old_one_is_not_heard() {
    let mut run = Run::new();
    run.tell(json!([entry(
        1,
        json!({ "attempt": 1, "state": "error", "startedAt": NOW + 2,
        "error": "overloaded", "agentId": "a1", "tokens": 90 })
    )]));
    assert_eq!(run.member(1).state, Failed);
    run.tell(json!([entry(
        1,
        json!({ "attempt": 2, "startedAt": NOW + 20, "agentId": "a2" })
    )]));
    let member = run.member(1);
    assert_eq!((member.state, member.attempt), (Running, 2));
    assert_eq!((member.tokens, member.result.as_ref()), (None, None));
    assert_eq!((member.created_at, member.ended_at), (NOW + 1, None));
    run.tell(json!([entry(1, json!({ "attempt": 1, "state": "error" }))]));
    assert_eq!(run.member(1).state, Running);
}

#[test]
fn stopped_is_not_failed() {
    let mut run = Run::new();
    run.tell(json!([
        entry(
            1,
            json!({ "state": "error", "startedAt": NOW, "error": "broke" })
        ),
        entry(
            2,
            json!({ "state": "error", "skipped": true, "error": "skipped" })
        ),
        entry(3, json!({ "state": "error", "endedWithRun": "stopped" })),
        entry(4, json!({ "startedAt": NOW + 2 })),
        entry(5, json!({})),
        entry(6, json!({ "startedAt": NOW + 2 })),
    ]));
    assert_eq!(run.states()[..3], [Failed, Stopped, Stopped]);
    assert_eq!(run.member(2).result, None);
    run.0.stopping("row");
    run.tell(json!([entry(
        4,
        json!({ "state": "error", "error": "aborted" })
    )]));
    run.end("failed");
    assert_eq!(
        run.states(),
        [Failed, Stopped, Stopped, Stopped, Stopped, Stopped]
    );
    assert_eq!(run.0.runs[0].run.state, Stopped);
    assert!(!run.0.runs[0].run.can_stop && run.0.task_of("row").is_none());
    // The last word of a member can come after the one of its run.
    run.tell(json!([
        entry(6, json!({ "state": "done" })),
        entry(5, json!({ "state": "progress" }))
    ]));
    assert_eq!((run.member(6).state, run.member(5).state), (Done, Stopped));
}

#[test]
fn the_end_of_a_run() {
    for (status, state) in [
        ("completed", Done),
        ("failed", Failed),
        ("stopped", Stopped),
        ("killed", Stopped),
    ] {
        let mut run = Run::new();
        run.tell(json!([
            entry(1, json!({ "state": "done" })),
            entry(2, json!({}))
        ]));
        run.end(status);
        assert_eq!(run.0.runs[0].run.state, state, "{status}");
        assert_eq!(run.states(), [Done, Stopped]);
        run.0.stop_all(NOW + 200);
        assert_eq!(run.0.runs[0].run.ended_at, Some(NOW + 99));
        run.0.reopen("row");
        assert_eq!(run.0.runs[0].run.state, Running);
    }
}

#[test]
fn a_member_that_asks_waits_until_it_is_answered() {
    let mut run = Run::new();
    let works = json!({ "state": "progress", "startedAt": NOW + 2, "agentId": "a1" });
    run.tell(json!([entry(1, works.clone())]));
    assert_eq!(run.0.row_with("a1"), Some("row"));
    run.0.asked("a1", "req");
    run.0.asked("nobody", "other");
    run.tell(json!([entry(1, works)]));
    assert_eq!(
        (run.member(1).state, &run.member(1).request),
        (Waiting, &Some("req".into()))
    );
    run.0.answered("other");
    assert_eq!(run.member(1).state, Waiting);
    run.0.answered("req");
    assert_eq!(
        (run.member(1).state, &run.member(1).request),
        (Running, &None)
    );
}

#[test]
fn transcripts_are_named_only_inside_their_folder() {
    let mut run = Run::new();
    run.tell(json!([
        entry(1, json!({ "agentId": "a1-b_2" })),
        entry(2, json!({ "agentId": "../secret" })),
        entry(3, json!({ "agentId": "x".repeat(129) })),
    ]));
    assert!(run.0.take().unwrap().files.is_empty(), "no folder yet");
    run.0.note("row", &json!({ "transcriptDir": "/c/wf" }), NOW);
    let changes = run.0.take().unwrap();
    let files: Vec<_> = changes
        .files
        .iter()
        .map(|(_, file)| file.as_path())
        .collect();
    assert_eq!(files, [Path::new("/c/wf").join("agent-a1-b_2.jsonl")]);
    let open: Vec<bool> = changes.crew.members.iter().map(|m| m.can_open).collect();
    assert_eq!(open, [true, false, false]);
}

#[test]
fn what_is_kept_has_a_limit() {
    let mut run = Run::new();
    for step in 0..20 {
        run.tell(json!([entry(
            1,
            json!({ "state": "progress", "startedAt": NOW,
            "lastToolName": "Bash", "lastToolSummary": format!("make {step}"),
            "promptPreview": "é".repeat(5_000) })
        )]));
    }
    let member = run.member(1);
    assert_eq!(member.actions.len(), CREW_ACTIONS);
    assert_eq!(member.actions[CREW_ACTIONS - 1].text, "Run make 19");
    assert!(member.actions[0].ended_at.is_some());
    assert_eq!(
        member.prompt.as_ref().unwrap().chars().count(),
        CREW_PREVIEW_CHARS
    );

    let many: Vec<Value> = (0..1_200).map(|index| entry(index, json!({}))).collect();
    run.tell(many.into());
    assert_eq!(run.0.runs[0].members.len(), MAX_MEMBERS);
    for run_number in 0..80 {
        let row = format!("r{run_number}");
        run.0.note(&row, &json!({ "task_id": row }), NOW);
        run.0.stop(&row, NOW);
        run.0.take();
    }
    assert!(
        run.0.runs.len() <= MAX_RUNS && run.0.knows("row"),
        "what runs is kept"
    );
}

#[test]
fn entries_that_make_no_sense_are_passed_over() {
    let mut run = Run::new();
    run.tell(json!(null));
    run.tell(
        json!([1, {}, { "type": "workflow_agent" }, { "type": "workflow_agent", "index": -1 },
        { "type": "workflow_phase", "index": 1 }, entry(7, json!({ "state": "dreaming" }))]),
    );
    assert_eq!(run.states(), [Running]);
    run.0.progress("nowhere", &json!({}), NOW);
    run.0.ended("nowhere", &json!({}), NOW);
}
