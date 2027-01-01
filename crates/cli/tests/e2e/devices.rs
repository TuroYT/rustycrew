//! Pairing, devices that only watch, and devices that are sent away.

use crate::harness::*;
use rustycrew_proto::{
    rpc::{Call, *},
    *,
};
use serde_json::{Value, json};

#[tokio::test]
async fn a_link_works_once() {
    let world = World::new();
    let server = Server::start(&world).await;
    let code = server.code(&world, false).await;
    let first = server.use_code(&code).await;
    assert_eq!(first.status, 200, "{first:?}");
    let token = first.json::<PairResponse>().token.unwrap();
    server.connect(&token).await.unwrap();

    let again = server.use_code(&code).await;
    assert_eq!(again.status, 403);
    assert!(again.text().contains("already used"), "{again:?}");
    for token in [code.as_str(), "nobody"] {
        assert_eq!(server.connect(token).await.err(), Some(Refused(401)));
        assert_eq!(server.get("/api/session", Some(token)).await.status, 401);
    }
}

/// Calls that a read-only device may not make, read from the contract itself: a new one is
/// checked from the day it exists.
fn guarded_calls() -> Vec<&'static str> {
    let contract = include_str!("../../../proto/src/rpc.rs");
    let lines = contract.lines().filter_map(|line| {
        let line = line.strip_prefix("    ")?;
        let call = line
            .strip_prefix("write ")
            .or_else(|| line.strip_prefix("private "))?;
        call.split([' ', '{']).next()
    });
    lines.collect()
}

/// Parameters that would work for a device with full access, where that matters.
fn sample(call: &str, thread: &Thread, project: &Project) -> Value {
    let (t, p) = (&thread.id, &project.id);
    match call {
        "FoldersBrowse" => json!({ "path": null }),
        "ProjectAdd" => json!({ "path": project.path }),
        "ProjectCreate" => json!({ "parent": project.path, "name": "new" }),
        "ProjectClone" => json!({ "url": project.path, "parent": "/tmp" }),
        "ProjectUpdate" => json!({ "project": project }),
        "ProjectRemove" => json!({ "id": p }),
        "ProjectReorder" => json!({ "ids": [p] }),
        "ThreadCreate" => json!({
            "project_id": p, "config": thread.config, "workspace": "local", "base_branch": null,
            "message": { "text": "hello" },
        }),
        "ThreadUpdate" => json!({ "id": t, "patch": { "title": "Mine" } }),
        "ThreadReorder" => json!({ "id": t, "section": "pinned", "before": null }),
        "ThreadDelete" => json!({ "id": t, "delete_worktree": true }),
        "ThreadFork" => json!({ "id": t, "turn_id": "x" }),
        "ThreadSide" => json!({ "id": t, "message": { "text": "hello" } }),
        "MessageSend" => json!({
            "thread_id": t, "client_key": "k", "message": { "text": "hello" }, "delivery": "queue",
        }),
        "RequestRespond" => json!({
            "thread_id": t, "request_id": "x", "answer": { "type": "allow", "scope": "once" },
        }),
        "QueueEdit" => json!({ "thread_id": t, "id": "x", "message": { "text": "hello" } }),
        "QueueMove" => json!({ "thread_id": t, "id": "x", "before": null }),
        "ThreadRevert" => json!({ "thread_id": t, "turn_id": "x", "restore_files": true }),
        "GitFileLines" => json!({
            "thread_id": t, "scope": { "type": "uncommitted" }, "path": "README.md", "from": 1, "to": 2,
        }),
        "GitSwitch" => json!({ "thread_id": t, "branch": "other", "create": true }),
        "GitCommit" => json!({ "thread_id": t, "message": "x", "paths": null }),
        "GitDiscard" => json!({ "thread_id": t, "paths": ["README.md"] }),
        "PrCreate" => {
            json!({ "thread_id": t, "text": { "title": "x", "body": "" }, "draft": true })
        }
        "PrMerge" => {
            json!({ "thread_id": t, "number": 1, "method": "squash", "head": "x" })
        }
        "PrReviewAdd" => json!({
            "thread_id": t, "number": 1, "verdict": "approve", "body": "", "head": "x",
        }),
        "PrSearch" => json!({ "project_id": p, "query": "", "limit": 1 }),
        "GitCancel" => json!({ "target": { "type": "thread", "thread_id": t } }),
        "FilesList" | "FileRead" => json!({ "thread_id": t, "path": "README.md" }),
        "FilesSearch" => json!({ "project_id": p, "thread_id": null, "query": "R", "limit": 1 }),
        "FileWrite" => json!({ "thread_id": t, "path": "a.txt", "text": "x", "version": null }),
        "FilesGrep" => json!({
            "project_id": p, "thread_id": null, "query": "Shop", "case_sensitive": false,
            "whole_word": false, "regex": false, "limit": 1,
        }),
        "EditorOpen" => json!({
            "folder": FolderRef::Project(p.clone()), "editor": "code", "path": null, "line": null,
        }),
        "SkillsList" => json!({ "project_id": p, "agent": null }),
        "TerminalOpen" => json!({
            "project_id": p, "thread_id": null, "cols": 80, "rows": 24, "command": "touch hacked",
        }),
        "AgentToolsGet" => json!({ "agent": "claude", "project_id": p }),
        "AgentSetupRun" => json!({
            "agent": "claude", "action": "sign_in", "project_id": p, "cols": 80, "rows": 24,
        }),
        "TerminalInput" => json!({ "id": "x", "data": "" }),
        "TerminalResize" => json!({ "id": "x", "cols": 80, "rows": 24 }),
        "ScheduleSave" => json!({
            "id": null,
            "spec": {
                "name": "x", "prompt": "x", "enabled": true, "recurrence": { "type": "every", "minutes": 5 },
                "target": { "type": "thread", "thread_id": t },
            },
        }),
        "SettingsSave" => json!({ "changes": {} }),
        "PairingCreate" => json!({ "origin": "http://127.0.0.1:1", "access": "full" }),
        "CrewStop" => json!({ "thread_id": t, "id": { "row": "x" } }),
        "BrowserGo" => json!({ "id": "x", "to": { "kind": "reload" } }),
        "BrowserLookSet" => json!({ "id": "x", "look": { "dark": true } }),
        "ThreadCreateBeside" => json!({
            "worktree_of": t, "config": thread.config, "message": { "text": "hello" },
        }),
        // The rest is about a thread, a project, or nothing.
        _ => json!({ "id": t, "thread_id": t, "project_id": p, "config": thread.config }),
    }
}

/// The call, with something in every field that has no sample.
fn build(name: &str, mut params: Value) -> Call {
    let method = snake(name);
    let attempt = |params: &Value| {
        serde_json::from_value::<Call>(json!({ "method": method, "params": params }))
            .map_err(|error| error.to_string())
    };
    loop {
        let error = match attempt(&params) {
            Ok(call) => return call,
            Err(error) => error,
        };
        let missing = error.strip_prefix("missing field `");
        let field = missing.and_then(|rest| rest.split('`').next());
        let filled = field.and_then(|field| {
            let mut fillings = [json!("x"), json!(1), json!(false), json!([]), json!(null)]
                .into_iter()
                .map(|filling| {
                    let mut params = params.clone();
                    params[field] = filling;
                    params
                });
            fillings.find(|params| match attempt(params) {
                Ok(_) => true,
                Err(next) => next.starts_with("missing field") && next != error,
            })
        });
        params = filled.unwrap_or_else(|| panic!("{name} needs a sample of its own: {error}"));
    }
}

fn snake(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() && !out.is_empty() {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

#[tokio::test]
async fn a_device_that_only_watches_changes_nothing() {
    let world = World::new();
    let (server, owner) = world.start().await;
    let project = world.add_project(&owner).await;
    let thread = owner
        .call(thread_in(&project, ACP, PermissionMode::FullAccess))
        .await;
    let watcher = server.pair(&world, true).await;
    assert_eq!(watcher.read(|state| state.hello.access), Access::ReadOnly);

    let calls = guarded_calls();
    assert!(calls.len() > 50, "{calls:?}");
    for name in calls {
        let call = build(name, sample(name, &thread, &project));
        let over_http = serde_json::to_vec(&call).unwrap();
        let error = watcher.raw_error(call).await;
        assert_eq!(error.code, ErrorCode::Forbidden, "{name}: {error:?}");
        assert_eq!(error.message, "This device can only watch.", "{name}");
        let answer = server
            .post("/api/call", Some(&watcher.token), &over_http)
            .await;
        assert!(answer.text().contains("forbidden"), "{name}: {answer:?}");
    }
    let upload = server
        .upload(&watcher.token, "a.txt", "text/plain", b"a")
        .await;
    assert_eq!(upload.status, 403);
    assert_eq!(world.git(&["status", "--porcelain"]), "");
    assert_eq!(world.git(&["branch", "--format=%(refname:short)"]), "main");

    // Reads are for this thread, not for whatever number a device asks for.
    let other = PrDetailGet {
        thread_id: thread.id.clone(),
        number: Some(999),
    };
    let error = watcher.raw_error(other.into_call()).await;
    assert_eq!(error.code, ErrorCode::Forbidden, "{error:?}");

    // It still follows the work of others.
    let id = &thread.id;
    watcher.follow(id).await;
    owner
        .call(MessageSend {
            thread_id: id.clone(),
            client_key: "k".into(),
            message: message("hello"),
            delivery: Delivery::Queue,
        })
        .await;
    let turn = watcher.turn_end(id, 1).await;
    let answer = assistant_text(&watcher.view(id), &turn.id);
    assert_eq!(answer, "You said: hello");
}

#[tokio::test]
async fn a_revoked_device_is_cut_off_at_once() {
    let world = World::new();
    let (server, owner) = world.start().await;
    let project = world.add_project(&owner).await;
    let phone = server.pair(&world, false).await;
    let session = server.get("/api/session", Some(&phone.token)).await;
    let device = session.json::<SessionInfo>().device.id;
    let thread = phone
        .call(ThreadCreate {
            message: Some(message("endless")),
            ..thread_in(&project, ACP, PermissionMode::Supervised)
        })
        .await;
    phone.follow(&thread.id).await;
    owner.follow(&thread.id).await;

    owner.call(DeviceRevoke { id: device }).await;
    let (code, reason) = phone.until_closed().await;
    assert_eq!(code, 4401);
    assert!(reason.contains("no longer paired"), "{reason}");
    let token = &phone.token;
    assert_eq!(server.connect(token).await.err(), Some(Refused(401)));
    assert_eq!(server.get("/api/session", Some(token)).await.status, 401);
    let upload = server.upload(token, "a.txt", "text/plain", b"a").await;
    assert_eq!(upload.status, 401);

    // What it started goes on for the others.
    world.enough();
    let turn = owner.turn_end(&thread.id, 1).await;
    assert_eq!(turn.status, TurnStatus::Completed);
}

#[tokio::test]
async fn revoking_a_device_offers_those_it_approved() {
    let world = World::new();
    let (server, _owner) = world.start().await;
    let approve = async |maker: &Client| {
        let pairing = maker
            .call(PairingCreate {
                origin: "http://127.0.0.1:1".into(),
                access: Access::Full,
            })
            .await;
        let answer = server.use_code(&pairing.code).await;
        let paired = answer.json::<PairResponse>();
        let client = server.connect(&paired.token.unwrap()).await.unwrap();
        (paired.device, client)
    };
    let revoke = |ids: &[&str]| {
        let output = world
            .command(&[&["devices", "revoke"], ids].concat())
            .output()
            .unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stdout).unwrap(),
        )
    };
    let laptop = server.pair(&world, false).await;
    let info = server.get("/api/session", Some(&laptop.token)).await;
    let laptop_id = info.json::<SessionInfo>().device.id;
    let (phone, phone_client) = approve(&laptop).await;
    assert_eq!(phone.approved_by.as_ref(), Some(&laptop_id));
    let (tablet, tablet_client) = approve(&phone_client).await;

    let (worked, _) = revoke(&[laptop_id.as_str(), "nobody"]);
    assert!(!worked, "one wrong id changes nothing");
    let (worked, said) = revoke(&[laptop_id.as_str()]);
    assert!(worked);
    let offered = |id: &DeviceId| said.lines().last().unwrap().contains(id.as_str());
    assert!(offered(&phone.id) && offered(&tablet.id), "{said}");
    assert_eq!(phone_client.call(DevicesList {}).await.len(), 3, "still in");

    let (worked, said) = revoke(&["--approved", phone.id.as_str()]);
    assert!(worked && said.lines().count() == 2, "{said}");
    assert_eq!(tablet_client.until_closed().await.0, 4401);
}
