use super::*;
use crate::api::harness::World;
use rustycrew_agents::Launch;
use rustycrew_proto::Driver;
use serde_json::json;
use std::{fs, io::Write, path::Path};

fn line(id: usize, output: u64, at: &str) -> String {
    json!({"type": "assistant", "sessionId": "s", "timestamp": at,
        "message": {"id": format!("m{id}"), "model": "claude-unknown-99", "stop_reason": "end_turn",
            "usage": {"input_tokens": 1, "output_tokens": output}}})
    .to_string()
}

fn append(path: &Path, lines: impl Iterator<Item = String>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let file = fs::OpenOptions::new().create(true).append(true).open(path);
    let mut file = std::io::BufWriter::new(file.unwrap());
    for line in lines {
        writeln!(file, "{line}").unwrap();
    }
}

fn claude_at(root: &Path) -> Vec<(AgentId, Source)> {
    let mut launch = Launch {
        driver: Driver::Claude,
        command: "claude".into(),
        args: Vec::new(),
        env: Default::default(),
    };
    let root = root.to_str().unwrap().to_owned();
    launch.env.insert("CLAUDE_CONFIG_DIR".into(), root);
    vec![("claude".into(), Source::of(&launch).unwrap())]
}

#[tokio::test(start_paused = true)]
async fn files_are_counted_once_and_then_only_what_is_new() {
    let world = World::new().await;
    let app = &world.app;
    let home = world.dir.path().join("claude");
    let path = home.join("projects/p/s.jsonl");
    let at = "2026-12-20T10:00:00Z";
    // More than one batch, each request written twice, and one dated in a future year.
    let many = (0..BATCH * 2 + 1).flat_map(|n| [line(n, 1, at), line(n, 2, at)]);
    append(
        &path,
        many.chain([line(999_999, 5, "2999-01-01T00:00:00Z")]),
    );
    let total = async || {
        let rows = app.store.usage(0, 0).await.unwrap();
        let turns: u32 = rows.iter().map(|row| row.turns).sum();
        (rows.iter().map(|row| row.usage.output).sum::<u64>(), turns)
    };
    let requests = (BATCH * 2 + 1) as u64;
    read(app, claude_at(&home)).await.unwrap();
    assert_eq!(total().await, (requests * 2, requests as u32));
    let done = app.counting.progress().unwrap();
    assert_eq!(done.done_bytes, done.total_bytes);
    assert_eq!(done.total_bytes, fs::metadata(&path).unwrap().len());

    app.counting.set(None);
    read(app, claude_at(&home)).await.unwrap();
    assert_eq!(app.counting.progress(), None, "nothing changed");

    append(&path, [line(1_000_000, 10, at)].into_iter());
    read(app, claude_at(&home)).await.unwrap();
    let added = app.counting.progress().unwrap().total_bytes;
    assert!(added < 400, "only the new line: {added}");
    assert_eq!(total().await, (requests * 2 + 10, requests as u32 + 1));

    // Pruned by the agent: what was counted stays.
    fs::write(&path, line(2_000_000, 1, at) + "\n").unwrap();
    read(app, claude_at(&home)).await.unwrap();
    assert_eq!(total().await.0, requests * 2 + 11);
    fs::remove_file(&path).unwrap();
    read(app, claude_at(&home)).await.unwrap();
    assert_eq!(total().await.0, requests * 2 + 11);
}
