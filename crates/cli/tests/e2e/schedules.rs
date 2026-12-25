//! Prompts sent by the clock, or right away with "Run now".

use crate::harness::*;
use rustycrew_proto::{rpc::*, *};

#[tokio::test]
async fn running_a_schedule_now_starts_a_thread_and_records_it() {
    let world = World::new();
    let (_server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let schedule = client
        .call(ScheduleSave {
            id: None,
            spec: ScheduleSpec {
                name: "Nightly".into(),
                prompt: "check everything é".into(),
                recurrence: Recurrence::Daily {
                    hour: 3,
                    minute: 0,
                    weekdays: Vec::new(),
                },
                target: ScheduleTarget::NewThread {
                    project_id: project.id,
                    config: run_config(ACP, PermissionMode::Supervised),
                    workspace: WorkspaceKind::Local,
                },
                enabled: true,
                time_zone: None,
            },
        })
        .await;
    assert!(schedule.next_run_at.is_some());
    let id = schedule.id.clone();
    client.call(ScheduleRunNow { id }).await;
    let done = client
        .until("the run to succeed", |state| {
            let mut schedules = state.hello.schedules.iter();
            let run = schedules.find(|known| known.id == schedule.id)?;
            assert_ne!(run.last_status, RunStatus::Failed, "{run:?}");
            (run.last_status == RunStatus::Succeeded).then(|| run.clone())
        })
        .await;
    assert_eq!(done.next_run_at, schedule.next_run_at);
    let thread = done.last_thread_id.unwrap();
    let view = client.follow(&thread).await;
    assert_eq!(view.thread.origin.unwrap().kind, OriginKind::Schedule);
    let answer = assistant_text(&client.view(&thread), &view.turns[0].id);
    assert_eq!(answer, "You said: check everything é");
}
