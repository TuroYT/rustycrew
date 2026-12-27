use super::*;
use rustycrew_proto::Driver;
use serde_json::{Value, json};
use std::io::Write;

fn source(driver: Driver, root: &Path) -> Source {
    Source {
        driver,
        root: root.to_owned(),
    }
}

fn write(path: &Path, lines: &[String]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut file = fs::File::create(path).unwrap();
    for line in lines {
        writeln!(file, "{line}").unwrap();
    }
}

fn read(source: &Source, path: &Path) -> Vec<Spent> {
    let mut cursor = Cursor::default();
    let (found, more) = source.usage(path, &mut cursor, usize::MAX).unwrap();
    assert!(!more);
    found
}

fn assistant(id: &str, output: u64, stop: Value) -> Value {
    json!({
        "type": "assistant", "sessionId": "s1", "requestId": "r", "isSidechain": false,
        "timestamp": "2026-12-20T10:00:00Z",
        "message": {
            "id": id, "model": "claude-invented-9", "stop_reason": stop,
            "content": [{"type": "text", "text": "never kept"}],
            "usage": {"input_tokens": 3, "output_tokens": output,
                "cache_read_input_tokens": 100, "cache_creation_input_tokens": 7},
        },
    })
}

#[test]
fn claude_lines_that_are_broken_partial_or_not_requests_are_passed_over() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("projects/p/s1.jsonl");
    let mut synthetic = assistant("m9", 5, json!("end_turn"));
    synthetic["message"]["model"] = json!("<synthetic>");
    let mut old = assistant("m8", 5, Value::Null);
    old["timestamp"] = json!("1970-01-01T00:00:00Z");
    let mut huge = assistant("m7", 5, Value::Null);
    huge["message"]["usage"]["input_tokens"] = json!(u64::MAX);
    write(
        &path,
        &[
            "{\"usage\" broken".into(),
            String::new(),
            json!({"type": "user", "message": {"content": "\"usage\""}}).to_string(),
            assistant("m1", 2, Value::Null).to_string(),
            assistant("m1", 90, json!("end_turn")).to_string(),
            synthetic.to_string(),
            old.to_string(),
            huge.to_string(),
        ],
    );
    let claude = source(Driver::Claude, dir.path());
    let found = read(&claude, &path);
    let keys: Vec<_> = found.iter().map(|spent| spent.key.as_str()).collect();
    assert_eq!(keys, ["m1", "m1", "m7"]);
    assert_eq!(found[1].usage.output, 90);
    assert_eq!(found[1].model, "claude-invented-9");
    assert!(found[1].turn && !found[0].turn);
    assert_eq!(found[2].usage.input, MOST_TOKENS);
}

#[test]
fn an_advisor_counts_under_its_own_model() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("projects/p/s1.jsonl");
    let mut line = assistant("m1", 4, json!("tool_use"));
    line["message"]["usage"]["iterations"] = json!([
        {"type": "message", "input_tokens": 3, "output_tokens": 4},
        {"type": "advisor_message", "model": "claude-wise-1", "input_tokens": 50,
            "output_tokens": 60},
    ]);
    write(&path, &[line.to_string()]);
    let found = read(&source(Driver::Claude, dir.path()), &path);
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].key, "m1:advisor:1");
    assert_eq!(
        (found[0].model.as_str(), found[0].usage.total()),
        ("claude-wise-1", 110)
    );
    assert_eq!(found[1].usage.total(), 114);
}

#[test]
fn a_half_written_line_waits_and_reading_goes_on_where_it_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("projects/p/s1.jsonl");
    let line = |id: &str| assistant(id, 1, Value::Null).to_string();
    let half = line("m3");
    let text = format!(
        "{}\n{}\n{}",
        line("m1"),
        line("m2"),
        &half[..half.len() - 9]
    );
    write(&path, &[]);
    fs::write(&path, &text).unwrap();
    let claude = source(Driver::Claude, dir.path());
    let mut cursor = Cursor::default();
    let (first, more) = claude.usage(&path, &mut cursor, 1).unwrap();
    assert_eq!((first.len(), more), (1, true));
    let (second, more) = claude.usage(&path, &mut cursor, 9).unwrap();
    assert_eq!((second.len(), more), (1, false));
    assert_eq!(
        cursor.offset,
        (line("m1").len() + line("m2").len() + 2) as u64
    );
    fs::write(&path, format!("{}\n{}\n{half}\n", line("m1"), line("m2"))).unwrap();
    let (third, _) = claude.usage(&path, &mut cursor, 9).unwrap();
    assert_eq!(third.len(), 1);
    assert_eq!(third[0].key, "m3");
}

#[test]
fn a_line_longer_than_the_limit_does_not_stop_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("projects/p/s1.jsonl");
    let long = format!("{{\"usage\":\"{}\"}}", "x".repeat(33 * 1024 * 1024));
    write(&path, &[long, assistant("m1", 1, Value::Null).to_string()]);
    let found = read(&source(Driver::Claude, dir.path()), &path);
    assert_eq!(found.len(), 1);
}

#[test]
fn files_of_subagents_and_workflows_are_found_and_links_are_not() {
    let dir = tempfile::tempdir().unwrap();
    let projects = dir.path().join("projects");
    for name in [
        "p/s1.jsonl",
        "p/s1/subagents/agent-a.jsonl",
        "p/s1/subagents/workflows/w/agent-b.jsonl",
        "p/notes.txt",
    ] {
        write(&projects.join(name), &["{}".into()]);
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(&projects, projects.join("p/loop")).unwrap();
    let files = source(Driver::Claude, dir.path()).usage_files();
    assert_eq!(files.len(), 3);
    assert!(
        source(Driver::Claude, &dir.path().join("none"))
            .usage_files()
            .is_empty()
    );
}

fn codex_line(at: &str, kind: &str, payload: Value) -> String {
    json!({"timestamp": format!("2026-12-20T10:{at}Z"), "type": kind, "payload": payload})
        .to_string()
}

fn count(at: &str, total: u64, last: u64) -> String {
    let counts = |input: u64| {
        json!({"input_tokens": input, "cached_input_tokens": input / 2,
            "output_tokens": input / 10, "total_tokens": input + input / 10})
    };
    let info = json!({"total_token_usage": counts(total), "last_token_usage": counts(last)});
    codex_line(
        at,
        "event_msg",
        json!({"type": "token_count", "info": info}),
    )
}

fn meta(at: &str, id: &str, forked: bool) -> String {
    let mut payload = json!({"id": id});
    if forked {
        payload["forked_from_id"] = json!("parent");
    }
    codex_line(at, "session_meta", payload)
}

fn context(at: &str) -> String {
    codex_line(at, "turn_context", json!({"model": "gpt-invented"}))
}

#[test]
fn codex_counts_each_request_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sessions/2026/12/20/rollout-a.jsonl");
    write(
        &path,
        &[
            meta("00:00", "c1", false),
            count("00:01", 100, 100),
            context("00:02"),
            count("00:03", 100, 100),
            // Said again, then the next request.
            count("00:04", 100, 100),
            count("00:05", 300, 200),
            // Another process went on: its counter starts again, and is said twice.
            count("00:06", 40, 40),
            "garbage token_count".into(),
        ],
    );
    let codex = source(Driver::Codex, dir.path());
    let found = read(&codex, &path);
    let inputs: Vec<_> = found
        .iter()
        .map(|s| s.usage.input + s.usage.cache_read)
        .collect();
    assert_eq!(inputs, [100, 200, 40]);
    assert_eq!(found[0].usage.cache_read, 50);
    assert_eq!(found[0].session, "c1");
    assert_eq!(found[0].model, "gpt-invented");
    assert_eq!(
        found.iter().filter(|spent| spent.turn).count(),
        1,
        "one turn_context"
    );
    // Cut in two, the second half knows what the first said.
    let mut cursor = Cursor::default();
    let (mut first, more) = codex.usage(&path, &mut cursor, 1).unwrap();
    assert!(more);
    let saved = serde_json::to_string(&cursor).unwrap();
    let mut cursor: Cursor = serde_json::from_str(&saved).unwrap();
    let (rest, _) = codex.usage(&path, &mut cursor, 9).unwrap();
    first.extend(rest);
    assert_eq!(first, found);
    assert_eq!(codex.usage_files().len(), 1);
}

#[test]
fn a_forked_codex_conversation_leaves_the_copy_of_its_parent_out() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sessions/rollout-b.jsonl");
    write(
        &path,
        &[
            meta("00:00.000", "c2", true),
            context("00:00.010"),
            count("00:00.020", 100, 100),
            count("00:00.030", 300, 200),
            count("00:09.000", 350, 50),
        ],
    );
    let found = read(&source(Driver::Codex, dir.path()), &path);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].usage.input + found[0].usage.cache_read, 50);
}

#[test]
fn a_compressed_rollout_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("archived_sessions/rollout-c.jsonl.zst");
    let text = [
        meta("00:00", "c3", false),
        context("00:01"),
        count("00:02", 10, 10),
    ]
    .join("\n")
        + "\n";
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        ruzstd::encoding::compress_to_vec(
            text.as_bytes(),
            ruzstd::encoding::CompressionLevel::Fastest,
        ),
    )
    .unwrap();
    let codex = source(Driver::Codex, dir.path());
    assert_eq!(codex.usage_files().len(), 1);
    assert_eq!(read(&codex, &path).len(), 1);
}
