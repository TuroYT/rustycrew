//! Calls through the dispatcher, on a real store, engine and git.

use super::harness::*;
use crate::hub::ClientId;
use rustycrew_platform::{
    files,
    path::canonicalize,
    testing::{SHELL, link_folder},
};
use rustycrew_proto::{rpc::*, *};
use rustycrew_store::Credential;
use serde_json::json;
use std::{fs, path::Path};

fn refused<T: std::fmt::Debug>(reply: Result<T, RpcError>) -> ErrorCode {
    reply.expect_err("the call was refused").code
}

/// Adds a folder as a person does who trusts it.
fn trusted(path: &str, folder: &Path) -> ProjectAdd {
    ProjectAdd {
        path: path.into(),
        trust: Some(UntrustedFolder {
            path: folder.to_str().unwrap().into(),
            repository: None,
        }),
    }
}

fn put(folder: &Path, name: &str, text: &str) {
    let path = folder.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn agent_of(settings: &Settings, id: &str) -> AgentSettings {
    settings.agents[&AgentId::new(id)].clone()
}

#[tokio::test]
async fn settings_keep_their_secrets_hidden_and_stored() {
    let world = World::new().await;
    world
        .set(|settings| {
            let fake = settings.agents.get_mut(&AgentId::new("fake")).unwrap();
            fake.env.insert("API_KEY".into(), "s3cret".into());
        })
        .await;
    let stored = world.app.store.settings().await.unwrap();
    let mut sent = stored.for_client(Access::Full);
    sent.branch_prefix = "team/".into();
    let reply = world.save(sent).await.unwrap();
    let json = serde_json::to_string(&reply).unwrap();
    assert!(
        json.contains("API_KEY") && !json.contains("s3cret"),
        "{json}"
    );
    let stored = world.app.store.settings().await.unwrap();
    assert_eq!(stored.branch_prefix, "team/");
    assert_eq!(agent_of(&stored, "fake").env["API_KEY"], "s3cret");

    // A value typed over the hidden one wins, and is hidden in the reply too.
    let mut sent = reply.clone();
    let fake = sent.agents.get_mut(&AgentId::new("fake")).unwrap();
    fake.env.insert("API_KEY".into(), "fresh".into());
    fake.env.insert("OTHER".into(), HIDDEN.into());
    let reply = world.save(sent).await.unwrap();
    assert!(!serde_json::to_string(&reply).unwrap().contains("fresh"));
    let stored = world.app.store.settings().await.unwrap();
    let env = agent_of(&stored, "fake").env;
    assert_eq!(env["API_KEY"], "fresh");
    // A hidden value that was never stored is dropped, not saved as dots.
    assert!(!env.contains_key("OTHER"));
}

#[tokio::test]
async fn a_read_only_device_neither_sees_launch_arguments_nor_saves_settings() {
    let world = World::new().await;
    world
        .set(|settings| {
            let fake = settings.agents.get_mut(&AgentId::new("fake")).unwrap();
            fake.args = vec!["--token=abc".into()];
        })
        .await;
    let stored = world.app.store.settings().await.unwrap();
    let shown = serde_json::to_string(&stored.for_client(Access::ReadOnly)).unwrap();
    assert!(!shown.contains("abc"), "{shown}");
    let changes = SettingsPatch::between(&Settings::default(), &stored).unwrap();
    let reply = world
        .call_as(&device(Access::ReadOnly), SettingsSave { changes })
        .await;
    assert_eq!(refused(reply), ErrorCode::Forbidden);
    // What the read-only copy hid is still there.
    let after = world.app.store.settings().await.unwrap();
    assert_eq!(agent_of(&after, "fake").args, ["--token=abc"]);
    // A full device sees the arguments and may save them back.
    let reply = world.save(stored.for_client(Access::Full)).await.unwrap();
    assert_eq!(agent_of(&reply, "fake").args, ["--token=abc"]);
}

#[tokio::test]
async fn a_save_keeps_what_another_device_changed_meanwhile() {
    let world = World::new().await;
    let seen = world.app.store.settings().await.unwrap();
    let mut mine = seen.clone();
    mine.settle_after_days = 3;
    let changes = SettingsPatch::between(&seen, &mine).unwrap();
    world
        .set(|settings| settings.branch_prefix = "other/".into())
        .await;
    let saved = world.call(SettingsSave { changes }).await.unwrap();
    assert_eq!(saved.settle_after_days, 3);
    assert_eq!(saved.branch_prefix, "other/");
}

#[tokio::test]
async fn a_setting_of_a_newer_client_is_refused_and_changes_nothing() {
    let world = World::new().await;
    let before = world.app.store.settings().await.unwrap();
    let changes = json!({ "branch_prefix": "x/", "later": true });
    let changes = serde_json::from_value(changes).unwrap();
    let reply = world.call(SettingsSave { changes }).await;
    assert_eq!(refused(reply), ErrorCode::Invalid);
    assert_eq!(world.app.store.settings().await.unwrap(), before);
}

#[tokio::test]
async fn bad_settings_are_refused_and_change_nothing() {
    let world = World::new().await;
    let before = world.app.store.settings().await.unwrap();
    type Change = Box<dyn Fn(&mut Settings)>;
    let bad: Vec<Change> = vec![
        Box::new(|s| s.branch_prefix = "bad prefix/".into()),
        Box::new(|s| s.wake_bots = vec!["rabbit".into(), "two words".into()]),
        Box::new(|s| s.wake_bots = vec![String::new()]),
        Box::new(|s| s.wake_bots = vec!["a".into(); MAX_BOTS + 1]),
        Box::new(|s| s.default_config.agent = "nobody".into()),
        Box::new(|s| s.default_config.agent = "claude".into()),
        Box::new(|s| s.settle_after_days = 99_999),
        Box::new(|s| s.snooze_presets = vec![SnoozePreset::After { minutes: 0 }]),
        Box::new(|s| {
            s.snooze_presets = vec![SnoozePreset::After { minutes: 5 }; MAX_SNOOZE_PRESETS + 1];
        }),
        Box::new(|s| s.worktree_root = "relative/path".into()),
        Box::new(|s| {
            let agent = s.agents.get_mut(&AgentId::new("fake")).unwrap();
            agent.env.insert("1X".into(), "v".into());
        }),
        Box::new(|s| {
            s.writer = Some(WriterConfig {
                agent: "nobody".into(),
                model: None,
            });
        }),
    ];
    for change in bad {
        let mut sent = before.clone();
        change(&mut sent);
        let reply = world.save(sent).await;
        assert_eq!(refused(reply), ErrorCode::Invalid);
    }
    assert_eq!(world.app.store.settings().await.unwrap(), before);
}

#[tokio::test]
async fn a_change_of_agents_is_announced_and_the_catalog_refreshed() {
    let world = World::new().await;
    let (_client, mut frames) = world.app.hub.connect();
    let mut sent = world.app.store.settings().await.unwrap();
    sent.shell = SHELL.into();
    world.save(sent).await.unwrap();
    let frame = frames.recv().await.unwrap();
    let ServerFrame::Shell {
        change: ShellChange::Settings { settings },
    } = frame
    else {
        panic!("{frame:?}")
    };
    assert_eq!(settings.shell, SHELL);
}

#[test]
fn every_call_is_in_the_right_class() {
    let id = || ThreadId::new("t");
    let project = || ProjectId::new("p");
    let needs_full = |call: Call| call.needs_full_access();
    // Follow conversations and diffs.
    assert!(!needs_full(ThreadSubscribe { id: id() }.into_call()));
    assert!(!needs_full(
        ItemsBefore {
            thread_id: id(),
            ordinal: 0,
            limit: 1
        }
        .into_call()
    ));
    assert!(!needs_full(GitStatusGet { thread_id: id() }.into_call()));
    assert!(!needs_full(
        GitDiffGet {
            thread_id: id(),
            scope: DiffScope::Uncommitted,
            ignore_whitespace: false,
            base: None,
        }
        .into_call()
    ));
    assert!(!needs_full(
        GitCommits {
            thread_id: id(),
            limit: 1
        }
        .into_call()
    ));
    assert!(!needs_full(
        GitBranches {
            project_id: project(),
            query: String::new(),
            cursor: None,
            limit: 0,
        }
        .into_call()
    ));
    assert!(!needs_full(PrRefresh { thread_id: id() }.into_call()));
    assert!(!needs_full(
        UsageGet {
            since: 0,
            utc_offset_minutes: 0,
            bucket: UsageBucket::default(),
        }
        .into_call()
    ));
    // Speak on GitHub in the name of the person, or change files.
    let (number, head) = (1, String::new);
    assert!(needs_full(
        PrMerge {
            thread_id: id(),
            number,
            method: MergeMethod::Merge,
            head: head()
        }
        .into_call()
    ));
    assert!(needs_full(
        PrCommentAdd {
            thread_id: id(),
            number,
            body: String::new()
        }
        .into_call()
    ));
    assert!(needs_full(
        PrReviewAdd {
            thread_id: id(),
            number,
            verdict: PrVerdict::Approve,
            body: String::new(),
            head: head()
        }
        .into_call()
    ));
    assert!(needs_full(
        PrCheckout {
            thread_id: id(),
            number
        }
        .into_call()
    ));
    assert!(needs_full(
        PrThread {
            project_id: project(),
            number
        }
        .into_call()
    ));
    // Look around the machine.
    assert!(needs_full(FoldersBrowse { path: None }.into_call()));
    assert!(needs_full(
        FilesList {
            thread_id: id(),
            path: String::new()
        }
        .into_call()
    ));
    assert!(needs_full(
        FilesSearch {
            project_id: project(),
            thread_id: None,
            query: String::new(),
            limit: 1
        }
        .into_call()
    ));
    assert!(needs_full(
        FileRead {
            thread_id: id(),
            path: String::new()
        }
        .into_call()
    ));
    assert!(needs_full(DevicesList {}.into_call()));
    assert!(needs_full(ServerAddresses {}.into_call()));
    // Change something.
    assert!(needs_full(
        FileWrite {
            thread_id: id(),
            path: String::new(),
            text: String::new(),
            version: None
        }
        .into_call()
    ));
    assert!(needs_full(
        GitCommit {
            thread_id: id(),
            message: String::new(),
            paths: None
        }
        .into_call()
    ));
    assert!(needs_full(GitDraftMessage { thread_id: id() }.into_call()));
    assert!(needs_full(
        PrCreate {
            thread_id: id(),
            text: PrText::default(),
            draft: false
        }
        .into_call()
    ));
    assert!(needs_full(
        TerminalOpen {
            project_id: project(),
            thread_id: None,
            cols: 1,
            rows: 1,
            command: None
        }
        .into_call()
    ));
    assert!(needs_full(
        SettingsSave {
            changes: SettingsPatch::default()
        }
        .into_call()
    ));
    assert!(needs_full(AgentsRefresh {}.into_call()));
    assert!(needs_full(
        PairingCreate {
            origin: String::new(),
            access: Access::Full
        }
        .into_call()
    ));
    assert!(needs_full(DeviceRevoke { id: "d".into() }.into_call()));
}

#[tokio::test]
async fn files_are_listed_read_and_saved_inside_the_workspace() {
    let world = World::new().await;
    let thread = world.thread(PermissionMode::FullAccess, None).await;
    let id = thread.id;
    let saved = world
        .call(FileWrite {
            thread_id: id.clone(),
            path: "notes/a.txt".into(),
            text: "hi é".into(),
            version: None,
        })
        .await
        .unwrap();
    let listing = world
        .call(FilesList {
            thread_id: id.clone(),
            path: String::new(),
        })
        .await
        .unwrap();
    let names: Vec<_> = listing
        .iter()
        .map(|entry| (entry.name.as_str(), entry.is_dir))
        .collect();
    assert_eq!(names, [("notes", true), ("README.md", false)]);
    let read = world
        .call(FileRead {
            thread_id: id.clone(),
            path: "notes/a.txt".into(),
        })
        .await
        .unwrap();
    assert_eq!(
        read,
        FileContent::Text {
            text: "hi é".into(),
            version: saved.clone(),
            truncated: false
        }
    );
    let stale = FileWrite {
        thread_id: id.clone(),
        path: "notes/a.txt".into(),
        text: "x".into(),
        version: Some("0".repeat(64)),
    };
    assert_eq!(refused(world.call(stale).await), ErrorCode::Conflict);
    let next = FileWrite {
        thread_id: id.clone(),
        path: "notes/a.txt".into(),
        text: "two".into(),
        version: Some(saved),
    };
    world.call(next).await.unwrap();
    assert_eq!(
        fs::read_to_string(world.folder().join("notes/a.txt")).unwrap(),
        "two"
    );
    assert_eq!(
        refused(
            world
                .call(FileRead {
                    thread_id: "nope".into(),
                    path: String::new()
                })
                .await
        ),
        ErrorCode::NotFound
    );
}

#[tokio::test]
async fn links_and_dots_cannot_leave_the_workspace() {
    let world = World::new().await;
    let outside = tempfile::tempdir().unwrap();
    put(outside.path(), "secret.txt", "top secret");
    link_folder(outside.path(), &world.folder().join("out"));
    let id = world.thread(PermissionMode::FullAccess, None).await.id;
    for path in [
        "out/secret.txt",
        "../secret.txt",
        "notes/../../x",
        outside.path().join("secret.txt").to_str().unwrap(),
    ] {
        let read = world
            .call(FileRead {
                thread_id: id.clone(),
                path: path.into(),
            })
            .await;
        assert_eq!(refused(read), ErrorCode::Invalid, "{path}");
    }
    let list = world
        .call(FilesList {
            thread_id: id.clone(),
            path: "out".into(),
        })
        .await;
    assert_eq!(refused(list), ErrorCode::Invalid);
    let write = FileWrite {
        thread_id: id,
        path: "out/new.txt".into(),
        text: "x".into(),
        version: None,
    };
    assert_eq!(refused(world.call(write).await), ErrorCode::Invalid);
    assert!(!outside.path().join("new.txt").exists());
}

#[tokio::test]
async fn a_worktree_that_does_not_exist_yet_cannot_be_written_to() {
    let world = World::new().await;
    let new = crate::engine::NewThread {
        workspace: WorkspaceKind::Worktree,
        ..world.options(PermissionMode::FullAccess, None)
    };
    let thread = world.app.engine.create(&world.app, new).await.unwrap();
    let id = thread.id;
    let write = FileWrite {
        thread_id: id.clone(),
        path: "x.txt".into(),
        text: "x".into(),
        version: None,
    };
    assert_eq!(refused(world.call(write).await), ErrorCode::Conflict);
    assert!(!world.folder().join("x.txt").exists());
    let commit = GitCommit {
        thread_id: id.clone(),
        message: "m".into(),
        paths: None,
    };
    assert_eq!(refused(world.call(commit).await), ErrorCode::Conflict);
    let switch = GitSwitch {
        thread_id: id.clone(),
        branch: "x".into(),
        create: true,
    };
    assert_eq!(refused(world.call(switch).await), ErrorCode::Conflict);
    // Looking is harmless, and there is no pull request to find yet.
    world
        .call(FilesList {
            thread_id: id.clone(),
            path: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(world.call(PrRefresh { thread_id: id }).await.unwrap(), None);
}

#[tokio::test]
async fn files_are_found_by_a_few_letters_and_git_decides_what_exists() {
    let world = World::new().await;
    put(world.folder(), "src/api/mod.rs", "");
    put(world.folder(), "src/main.rs", "");
    put(world.folder(), "ignored/x.rs", "");
    put(world.folder(), ".gitignore", "ignored/\n");
    let search = |query: &str, thread: Option<ThreadId>| FilesSearch {
        project_id: world.project.id.clone(),
        thread_id: thread,
        query: query.into(),
        limit: 10,
    };
    assert_eq!(
        world.call(search("main", None)).await.unwrap(),
        ["src/main.rs"]
    );
    assert_eq!(
        world.call(search("api mod", None)).await.unwrap(),
        ["src/api/mod.rs"]
    );
    assert!(world.call(search("x.rs", None)).await.unwrap().is_empty());
    let id = world.thread(PermissionMode::FullAccess, None).await.id;
    assert_eq!(
        world
            .call(search("readme", Some(id.clone())))
            .await
            .unwrap(),
        ["README.md"]
    );
    let other = FilesSearch {
        project_id: "other".into(),
        ..search("", Some(id))
    };
    assert_eq!(refused(world.call(other).await), ErrorCode::Invalid);
    let unknown = FilesSearch {
        project_id: "nope".into(),
        ..search("", None)
    };
    assert_eq!(refused(world.call(unknown).await), ErrorCode::NotFound);
}

#[tokio::test]
async fn folders_are_browsed_and_projects_added_by_their_real_path() {
    let world = World::new().await;
    let dir = tempfile::tempdir().unwrap();
    let root = canonicalize(dir.path()).unwrap();
    fs::create_dir_all(root.join("beta/.git")).unwrap();
    fs::create_dir_all(root.join("alpha")).unwrap();
    fs::write(root.join("file.txt"), "x").unwrap();
    let browse = |path: Option<&Path>| FoldersBrowse {
        path: path.map(|p| p.to_str().unwrap().into()),
    };
    let listing = world.call(browse(Some(&root))).await.unwrap();
    let names: Vec<_> = listing
        .folders
        .iter()
        .map(|f| (f.name.as_str(), f.is_git))
        .collect();
    assert_eq!(names, [("alpha", false), ("beta", true)]);
    let home = world.call(browse(None)).await.unwrap();
    assert_eq!(
        home.path,
        canonicalize(std::env::home_dir().unwrap())
            .unwrap()
            .to_str()
            .unwrap()
    );
    let file = root.join("file.txt");
    assert_eq!(
        refused(world.call(browse(Some(&file))).await),
        ErrorCode::Invalid
    );
    assert_eq!(
        refused(world.call(browse(Some(&root.join("none")))).await),
        ErrorCode::NotFound
    );

    let crooked = format!("{}/alpha/../alpha", root.display());
    let added = world
        .call(trusted(&crooked, &root.join("alpha")))
        .await
        .unwrap();
    assert_eq!(added.path, root.join("alpha").to_str().unwrap());
    assert_eq!(
        (added.name.as_str(), added.is_git, added.missing),
        ("alpha", false, false)
    );
    let again = world
        .call(ProjectAdd {
            path: added.path.clone(),
            trust: None,
        })
        .await
        .unwrap();
    assert_eq!(again.id, added.id);
    assert_eq!(world.app.store.projects().await.unwrap().len(), 2);
    assert_eq!(
        refused(
            world
                .call(ProjectAdd {
                    path: file.to_str().unwrap().into(),
                    trust: None,
                })
                .await
        ),
        ErrorCode::Invalid
    );
    assert_eq!(
        refused(
            world
                .call(ProjectAdd {
                    path: "~nobody/x".into(),
                    trust: None,
                })
                .await
        ),
        ErrorCode::Invalid
    );
    assert_eq!(
        refused(
            world
                .call(ProjectAdd {
                    path: "relative".into(),
                    trust: None,
                })
                .await
        ),
        ErrorCode::Invalid
    );
    assert_eq!(
        refused(
            world
                .call(ProjectAdd {
                    path: root.join("none").to_str().unwrap().into(),
                    trust: None,
                })
                .await
        ),
        ErrorCode::NotFound
    );
}

#[tokio::test]
async fn a_project_can_be_made_from_nothing_or_cloned() {
    let world = World::new().await;
    let dir = tempfile::tempdir().unwrap();
    let parent = canonicalize(dir.path()).unwrap();
    let created = world
        .call(ProjectCreate {
            parent: parent.to_str().unwrap().into(),
            name: "new-app".into(),
        })
        .await
        .unwrap();
    assert!(created.is_git);
    assert!(parent.join("new-app/README.md").is_file());
    let again = ProjectCreate {
        parent: parent.to_str().unwrap().into(),
        name: "new-app".into(),
    };
    assert_eq!(refused(world.call(again).await), ErrorCode::Invalid);
    for name in ["", "..", "a/b"] {
        let call = ProjectCreate {
            parent: parent.to_str().unwrap().into(),
            name: name.into(),
        };
        assert_eq!(
            refused(world.call(call).await),
            ErrorCode::Invalid,
            "{name:?}"
        );
    }

    let refused_copy = world
        .call(ProjectClone {
            url: created.path.clone(),
            parent: world.dir.path().to_str().unwrap().into(),
        })
        .await
        .unwrap_err();
    let trust = refused_copy.untrusted;
    let path = trust.clone().unwrap().path;
    let cloned = world.call(ProjectAdd { path, trust }).await.unwrap();
    assert!(cloned.is_git);
    assert_eq!(
        cloned.path,
        canonicalize(world.dir.path())
            .unwrap()
            .join("new-app")
            .to_str()
            .unwrap()
    );
    for url in ["", "  ", "--upload-pack=touch /tmp/x"] {
        let call = ProjectClone {
            url: url.into(),
            parent: parent.to_str().unwrap().into(),
        };
        assert_eq!(
            refused(world.call(call).await),
            ErrorCode::Invalid,
            "{url:?}"
        );
    }
}

/// What a damaged row says is not known, so nothing that depends on it is done.
#[tokio::test]
async fn nothing_is_removed_or_cloned_while_a_thread_or_a_project_cannot_be_read() {
    let world = World::new().await;
    let id = world.thread(PermissionMode::FullAccess, None).await.id;
    let database = || rusqlite::Connection::open(world.app.config.database()).unwrap();
    let target = tempfile::tempdir().unwrap();
    let remove = || ProjectRemove {
        id: world.project.id.clone(),
    };
    for (table, archived_at) in [("threads", None), ("threads", Some(1)), ("projects", None)] {
        let archive = "UPDATE threads SET archived_at = ?1";
        database().execute(archive, [archived_at]).unwrap();
        let read = format!("SELECT data FROM {table}");
        let write = format!("UPDATE {table} SET data = ?1");
        let data: String = database().query_row(&read, [], |row| row.get(0)).unwrap();
        database().execute(&write, ["{"]).unwrap();
        let clone = ProjectClone {
            url: world.project.path.clone(),
            parent: target.path().to_str().unwrap().into(),
        };
        let cloned = refused(world.call(clone).await);
        assert_eq!(cloned, ErrorCode::Conflict, "{table} {archived_at:?}");
        if table == "threads" {
            let removed = refused(world.call(remove()).await);
            assert_eq!(removed, ErrorCode::Conflict, "{archived_at:?}");
            assert_eq!(world.app.store.projects().await.unwrap().len(), 1);
        }
        database().execute(&write, [&*data]).unwrap();
    }
    assert_eq!(std::fs::read_dir(target.path()).unwrap().count(), 0);
    world.call(remove()).await.unwrap();
    assert!(world.app.store.thread(&id).await.unwrap().is_none());
}

#[tokio::test]
async fn a_project_keeps_its_folder_when_it_is_edited() {
    let world = World::new().await;
    let mut sent = world.project.clone();
    sent.name = "  Renamed  ".into();
    sent.path = "/somewhere/else".into();
    sent.position = 42;
    sent.actions = vec![ProjectAction {
        name: "Test".into(),
        command: " cargo test ".into(),
        on_worktree: true,
        ..ProjectAction::default()
    }];
    sent.default_workspace = Some(WorkspaceKind::Worktree);
    let saved = world
        .call(ProjectUpdate {
            project: sent.clone(),
        })
        .await
        .unwrap();
    assert_eq!(saved.name, "Renamed");
    assert_eq!(
        (saved.path.as_str(), saved.position),
        (world.project.path.as_str(), 0)
    );
    assert_eq!(saved.actions[0].command, "cargo test");
    assert_eq!(
        world.app.store.project(&saved.id).await.unwrap().unwrap(),
        saved
    );
    sent.name = "   ".into();
    assert_eq!(
        refused(
            world
                .call(ProjectUpdate {
                    project: sent.clone()
                })
                .await
        ),
        ErrorCode::Invalid
    );
    sent.name = "x".into();
    sent.default_config = Some(config_for("nobody"));
    assert_eq!(
        refused(
            world
                .call(ProjectUpdate {
                    project: sent.clone()
                })
                .await
        ),
        ErrorCode::Invalid
    );
    sent.default_config = Some(config_for("fake"));
    world
        .call(ProjectUpdate {
            project: sent.clone(),
        })
        .await
        .unwrap();
    sent.id = "gone".into();
    assert_eq!(
        refused(world.call(ProjectUpdate { project: sent }).await),
        ErrorCode::NotFound
    );
}

fn config_for(agent: &str) -> RunConfig {
    RunConfig {
        agent: agent.into(),
        ..config(PermissionMode::Supervised)
    }
}

#[tokio::test]
async fn a_client_that_does_not_know_a_setting_of_a_project_keeps_it() {
    let world = World::new().await;
    let mut project = world.project.clone();
    project.agent_browser = Some(AgentBrowser::Off);
    let update = |project| world.call(ProjectUpdate { project });
    let stored = update(project).await.unwrap();
    assert_eq!(stored.agent_browser, Some(AgentBrowser::Off));

    // What version 0.1.1 sends back when the name is changed.
    let mut sent = serde_json::to_value(&stored).unwrap();
    sent.as_object_mut().unwrap().remove("agent_browser");
    sent["name"] = "Renamed".into();
    let stored = update(serde_json::from_value(sent.clone()).unwrap())
        .await
        .unwrap();
    assert_eq!(stored.name, "Renamed");
    assert_eq!(stored.agent_browser, Some(AgentBrowser::Off));

    // From a newer one, a choice that this server does not know.
    sent["agent_browser"] = "ask".into();
    let stored = update(serde_json::from_value(sent.clone()).unwrap())
        .await
        .unwrap();
    assert_eq!(stored.agent_browser, Some(AgentBrowser::Off));

    sent["agent_browser"] = "general".into();
    let stored = update(serde_json::from_value(sent).unwrap()).await.unwrap();
    assert_eq!(stored.agent_browser, Some(AgentBrowser::General));
}

#[tokio::test]
async fn projects_are_ordered_as_asked() {
    let world = World::new().await;
    let dir = tempfile::tempdir().unwrap();
    let mut ids = vec![world.project.id.clone()];
    for name in ["a", "b", "c"] {
        fs::create_dir(dir.path().join(name)).unwrap();
        let path = canonicalize(dir.path().join(name)).unwrap();
        let call = trusted(path.to_str().unwrap(), &path);
        ids.push(world.call(call).await.unwrap().id);
    }
    let order = |projects: Vec<Project>| projects.into_iter().map(|p| p.id).collect::<Vec<_>>();
    assert_eq!(order(world.app.store.projects().await.unwrap()), ids);
    let (prj, a, b, c) = (
        ids[0].clone(),
        ids[1].clone(),
        ids[2].clone(),
        ids[3].clone(),
    );
    // Unknown and repeated ids are skipped, and projects not named follow in their order.
    let asked = vec![c.clone(), "gone".into(), a.clone(), c.clone()];
    world.call(ProjectReorder { ids: asked }).await.unwrap();
    assert_eq!(
        order(world.app.store.projects().await.unwrap()),
        [c.clone(), a.clone(), prj.clone(), b.clone()]
    );
    world.call(ProjectReorder { ids: vec![] }).await.unwrap();
    assert_eq!(
        order(world.app.store.projects().await.unwrap()),
        [c, a, prj, b]
    );
}

#[tokio::test]
async fn removing_a_project_forgets_everything_about_it_but_keeps_the_folder() {
    let world = World::new().await;
    let thread = world
        .thread(PermissionMode::FullAccess, Some("hello"))
        .await;
    world.settled(&thread.id).await;
    let schedule = ScheduleSpec {
        name: "Daily".into(),
        prompt: "go".into(),
        recurrence: Recurrence::Every { minutes: 60 },
        target: ScheduleTarget::NewThread {
            project_id: world.project.id.clone(),
            config: config(PermissionMode::Supervised),
            workspace: WorkspaceKind::Local,
        },
        enabled: true,
        time_zone: None,
    };
    let schedule = world
        .call(ScheduleSave {
            id: None,
            spec: schedule,
        })
        .await
        .unwrap();
    let (_client, mut frames) = world.app.hub.connect();
    world
        .call(ProjectRemove {
            id: world.project.id.clone(),
        })
        .await
        .unwrap();
    assert!(
        world
            .app
            .store
            .project(&world.project.id)
            .await
            .unwrap()
            .is_none()
    );
    assert!(world.app.store.thread(&thread.id).await.unwrap().is_none());
    assert!(world.folder().join("README.md").is_file());
    let stored = world.app.store.schedules().await.unwrap();
    let stored = stored.iter().find(|s| s.id == schedule.id).unwrap();
    assert!(
        !stored.spec.enabled
            && stored
                .last_error
                .as_deref()
                .is_some_and(|e| e.contains("removed"))
    );
    let mut removed = false;
    while let Ok(frame) = frames.try_recv() {
        removed |= matches!(
            frame,
            ServerFrame::Shell {
                change: ShellChange::ProjectRemoved { .. }
            }
        );
    }
    assert!(removed);
    assert_eq!(
        refused(
            world
                .call(ProjectRemove {
                    id: world.project.id.clone()
                })
                .await
        ),
        ErrorCode::NotFound
    );
}

#[tokio::test]
async fn deleting_a_thread_switches_off_the_schedules_that_wrote_to_it() {
    let world = World::new().await;
    let thread = world.thread(PermissionMode::FullAccess, None).await;
    let spec = ScheduleSpec {
        name: "Nudge".into(),
        prompt: "go".into(),
        recurrence: Recurrence::Every { minutes: 60 },
        target: ScheduleTarget::Thread {
            thread_id: thread.id.clone(),
        },
        enabled: true,
        time_zone: None,
    };
    let saved = world.call(ScheduleSave { id: None, spec }).await.unwrap();
    world
        .call(ThreadDelete {
            id: thread.id.clone(),
            delete_worktree: false,
        })
        .await
        .unwrap();
    let stored = world.app.store.schedules().await.unwrap();
    let stored = stored.iter().find(|s| s.id == saved.id).unwrap();
    assert!(!stored.spec.enabled);
    assert!(
        stored
            .last_error
            .as_deref()
            .is_some_and(|e| e.contains("deleted"))
    );
}

#[tokio::test]
async fn git_shows_status_history_and_branches_and_follows_a_switch() {
    let world = World::new().await;
    let id = world.thread(PermissionMode::FullAccess, None).await.id;
    put(world.folder(), "new.txt", "x\n");
    let status = world
        .call(GitStatusGet {
            thread_id: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(status.branch.as_deref(), Some("main"));
    assert!(
        status
            .files
            .iter()
            .any(|f| f.path == "new.txt" && f.untracked)
    );
    let diff = world
        .call(GitDiffGet {
            thread_id: id.clone(),
            scope: DiffScope::Uncommitted,
            ignore_whitespace: false,
            base: None,
        })
        .await
        .unwrap();
    assert_eq!(diff.files.len(), 1);
    let commit = world
        .call(GitCommit {
            thread_id: id.clone(),
            message: "  Add new  ".into(),
            paths: None,
        })
        .await
        .unwrap();
    assert_eq!(commit.subject, "Add new");
    let commits = world
        .call(GitCommits {
            thread_id: id.clone(),
            limit: 0,
        })
        .await
        .unwrap();
    assert_eq!(commits.len(), 1, "a limit of 0 still shows one commit");
    let commits = world
        .call(GitCommits {
            thread_id: id.clone(),
            limit: 10,
        })
        .await
        .unwrap();
    assert_eq!(commits.len(), 2);
    // The thread works on the default branch: none of them is its own.
    let watching = GitCommits {
        thread_id: id.clone(),
        limit: 10,
    };
    let seen = world.call_as(&device(Access::ReadOnly), watching).await;
    assert_eq!(seen.unwrap(), []);
    for (message, paths) in [("   ", None), ("m", Some(vec![]))] {
        let call = GitCommit {
            thread_id: id.clone(),
            message: message.into(),
            paths,
        };
        assert_eq!(refused(world.call(call).await), ErrorCode::Invalid);
    }

    let switched = world
        .call(GitSwitch {
            thread_id: id.clone(),
            branch: " feature/x ".into(),
            create: true,
        })
        .await
        .unwrap();
    assert_eq!(switched.branch.as_deref(), Some("feature/x"));
    assert_eq!(
        world.stored(&id).await.workspace.branch.as_deref(),
        Some("feature/x")
    );
    let branches = world
        .call(GitBranches {
            project_id: world.project.id.clone(),
            query: String::new(),
            cursor: None,
            limit: 0,
        })
        .await
        .unwrap();
    assert!(
        branches
            .branches
            .iter()
            .any(|b| b.name == "feature/x" && b.current)
    );
    for bad in ["", "  ", "-f", "a\nb"] {
        let call = GitSwitch {
            thread_id: id.clone(),
            branch: bad.into(),
            create: false,
        };
        assert_eq!(
            refused(world.call(call).await),
            ErrorCode::Invalid,
            "{bad:?}"
        );
    }
    let missing = GitSwitch {
        thread_id: id.clone(),
        branch: "nowhere".into(),
        create: false,
    };
    assert!(world.call(missing).await.is_err());
}

#[tokio::test]
async fn threads_that_share_a_folder_all_learn_of_a_switch() {
    let world = World::new().await;
    let first = world.thread(PermissionMode::FullAccess, None).await.id;
    let second = world.thread(PermissionMode::FullAccess, None).await.id;
    world
        .call(GitSwitch {
            thread_id: first.clone(),
            branch: "topic".into(),
            create: true,
        })
        .await
        .unwrap();
    for id in [&first, &second] {
        assert_eq!(
            world.stored(id).await.workspace.branch.as_deref(),
            Some("topic")
        );
    }
}

#[tokio::test]
async fn the_diff_of_a_turn_needs_a_measured_turn() {
    let world = World::new().await;
    let thread = world
        .thread(PermissionMode::FullAccess, Some("edit notes.md"))
        .await;
    world.settled(&thread.id).await;
    let turns = world.app.store.turns(&thread.id).await.unwrap();
    let turn = turns.last().unwrap().clone();
    let scope = |turn_id: &str| DiffScope::Turn {
        turn_id: turn_id.into(),
    };
    let diff = |scope| GitDiffGet {
        thread_id: thread.id.clone(),
        scope,
        ignore_whitespace: false,
        base: None,
    };
    world
        .eventually("the turn is measured", || async {
            let turns = world.app.store.turns(&thread.id).await.unwrap();
            matches!(
                turns.last().map(|t| t.checkpoint.clone()),
                Some(Checkpoint::Ready { .. })
            )
        })
        .await;
    let shown = world.call(diff(scope(turn.id.as_str()))).await.unwrap();
    assert!(
        shown.files.iter().any(|f| f.path == "notes.md"),
        "{shown:?}"
    );
    assert_eq!(
        refused(world.call(diff(scope("nope"))).await),
        ErrorCode::NotFound
    );
    let branch = world.call(diff(DiffScope::Branch)).await.unwrap();
    assert!(branch.files.iter().any(|f| f.path == "notes.md"));
}

#[tokio::test]
async fn nothing_changes_through_git_while_an_agent_works_in_the_folder() {
    let world = World::new().await;
    let id = world.thread(PermissionMode::FullAccess, None).await.id;
    let busy = world
        .thread(PermissionMode::FullAccess, Some("endless"))
        .await;
    world
        .eventually("the turn runs", || async {
            world.stored(&busy.id).await.status.is_busy()
        })
        .await;
    put(world.folder(), "more.txt", "x");
    let refused_calls = [
        refused(
            world
                .call(GitCommit {
                    thread_id: id.clone(),
                    message: "m".into(),
                    paths: None,
                })
                .await,
        ),
        refused(
            world
                .call(GitSwitch {
                    thread_id: id.clone(),
                    branch: "x".into(),
                    create: true,
                })
                .await,
        ),
        refused(
            world
                .call(GitPush {
                    thread_id: id.clone(),
                })
                .await,
        ),
        refused(
            world
                .call(GitPull {
                    thread_id: id.clone(),
                })
                .await,
        ),
        refused(
            world
                .call(GitDiscard {
                    thread_id: id.clone(),
                    paths: vec!["more.txt".into()],
                })
                .await,
        ),
        refused(
            world
                .call(PrCreate {
                    thread_id: id.clone(),
                    text: PrText {
                        title: "t".into(),
                        body: String::new(),
                    },
                    draft: false,
                })
                .await,
        ),
    ];
    assert!(
        refused_calls
            .iter()
            .all(|code| *code == ErrorCode::Conflict),
        "{refused_calls:?}"
    );
    // Reading and drafting change nothing, and editing a file is the user's own business.
    world
        .call(GitStatusGet {
            thread_id: id.clone(),
        })
        .await
        .unwrap();
    world
        .call(GitDraftMessage {
            thread_id: id.clone(),
        })
        .await
        .unwrap();
    assert!(!world.stored(&id).await.status.is_busy());

    world
        .app
        .engine
        .interrupt(&world.app, &busy.id)
        .await
        .unwrap();
    world.settled(&busy.id).await;
    world
        .call(GitCommit {
            thread_id: id,
            message: "m".into(),
            paths: None,
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn drafts_fall_back_to_the_changed_files_without_a_writer() {
    let world = World::new().await;
    let id = world.thread(PermissionMode::FullAccess, None).await.id;
    assert_eq!(
        refused(
            world
                .call(GitDraftMessage {
                    thread_id: id.clone()
                })
                .await
        ),
        ErrorCode::Invalid
    );
    put(world.folder(), "a.txt", "1");
    assert_eq!(
        world
            .call(GitDraftMessage {
                thread_id: id.clone()
            })
            .await
            .unwrap(),
        "Add a.txt"
    );
    put(world.folder(), "src/b.rs", "2");
    put(world.folder(), "src/c.rs", "3");
    let message = world
        .call(GitDraftMessage {
            thread_id: id.clone(),
        })
        .await
        .unwrap();
    assert!(message.starts_with("Add 3 files\n\n- "), "{message}");

    world
        .call(GitSwitch {
            thread_id: id.clone(),
            branch: "crew/fix-login".into(),
            create: true,
        })
        .await
        .unwrap();
    world
        .call(GitCommit {
            thread_id: id.clone(),
            message: "work".into(),
            paths: None,
        })
        .await
        .unwrap();
    let text = world
        .call(PrDraft {
            thread_id: id.clone(),
        })
        .await
        .unwrap();
    assert_eq!(text.title, "Fix login");
    assert!(
        text.body.contains("3 files changed") && text.body.contains("`src/b.rs`"),
        "{}",
        text.body
    );
}

#[tokio::test]
async fn a_writer_that_is_missing_never_fails_a_draft() {
    let world = World::new().await;
    world
        .set(|settings| {
            settings.writer = Some(WriterConfig {
                agent: "other-gone".into(),
                model: None,
            });
            settings.commit_instructions = "Use French.".into();
        })
        .await;
    let id = world.thread(PermissionMode::FullAccess, None).await.id;
    put(world.folder(), "a.txt", "1");
    assert_eq!(
        world.call(GitDraftMessage { thread_id: id }).await.unwrap(),
        "Add a.txt"
    );
}

#[tokio::test]
async fn discarding_restores_files_and_a_repository_without_a_remote_says_so() {
    let world = World::new().await;
    let id = world.thread(PermissionMode::FullAccess, None).await.id;
    put(world.folder(), "README.md", "changed\n");
    let status = world
        .call(GitDiscard {
            thread_id: id.clone(),
            paths: vec!["README.md".into()],
        })
        .await
        .unwrap();
    assert!(status.files.is_empty());
    assert_eq!(
        fs::read_to_string(world.folder().join("README.md")).unwrap(),
        "# Test\n"
    );
    assert_eq!(
        refused(
            world
                .call(GitDiscard {
                    thread_id: id.clone(),
                    paths: vec![]
                })
                .await
        ),
        ErrorCode::Invalid
    );
    assert!(
        world
            .call(GitPush {
                thread_id: id.clone()
            })
            .await
            .is_err()
    );
    assert_eq!(
        world
            .call(PrRefresh {
                thread_id: id.clone()
            })
            .await
            .unwrap(),
        None
    );
    let create = PrCreate {
        thread_id: id.clone(),
        text: PrText {
            title: "  ".into(),
            body: String::new(),
        },
        draft: false,
    };
    assert_eq!(refused(world.call(create).await), ErrorCode::Invalid);
}

#[tokio::test]
async fn a_folder_that_is_not_a_repository_has_no_git_state() {
    let world = World::new().await;
    let plain = tempfile::tempdir().unwrap();
    let path = canonicalize(plain.path()).unwrap();
    let project = world
        .call(trusted(path.to_str().unwrap(), &path))
        .await
        .unwrap();
    let new = crate::engine::NewThread {
        project_id: project.id.clone(),
        ..world.options(PermissionMode::FullAccess, None)
    };
    let id = world.app.engine.create(&world.app, new).await.unwrap().id;
    assert_eq!(
        world
            .call(GitStatusGet {
                thread_id: id.clone()
            })
            .await
            .unwrap(),
        GitStatus::default()
    );
    assert!(
        world
            .call(GitCommits {
                thread_id: id.clone(),
                limit: 5
            })
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        world
            .call(GitBranches {
                project_id: project.id,
                query: String::new(),
                cursor: None,
                limit: 0,
            })
            .await
            .unwrap()
            .branches
            .is_empty()
    );
    let diff = GitDiffGet {
        thread_id: id.clone(),
        scope: DiffScope::Uncommitted,
        ignore_whitespace: false,
        base: None,
    };
    assert!(world.call(diff).await.unwrap().files.is_empty());
    assert_eq!(
        refused(
            world
                .call(GitCommit {
                    thread_id: id,
                    message: "m".into(),
                    paths: None
                })
                .await
        ),
        ErrorCode::Invalid
    );
}

#[tokio::test]
async fn addresses_name_the_port_the_server_listens_on() {
    let world = World::new().await;
    assert_eq!(
        world.call(ServerAddresses {}).await.unwrap(),
        ["http://127.0.0.1:4577"]
    );
}

#[tokio::test]
async fn devices_are_listed_paired_and_revoked() {
    let world = World::new().await;
    let me = Device {
        id: "d1".into(),
        name: "Laptop".into(),
        access: Access::Full,
        created_at: 1,
        last_seen_at: 2,
        current: false,
        client: ClientKind::Browser,
        approved_by: None,
    };
    let other = Device {
        id: "d2".into(),
        name: "Phone".into(),
        ..me.clone()
    };
    world
        .app
        .store
        .device_add(&me, Credential::Token("h1".into()))
        .await
        .unwrap();
    world
        .app
        .store
        .device_add(&other, Credential::Token("h2".into()))
        .await
        .unwrap();
    let listed = world.call_as(&me, DevicesList {}).await.unwrap();
    let current: Vec<_> = listed
        .iter()
        .filter(|d| d.current)
        .map(|d| d.id.as_str())
        .collect();
    assert_eq!((listed.len(), current), (2, vec!["d1"]));

    // A code goes with the device that made it, so that device has to be known.
    let invite = PairingCreate {
        origin: "http://127.0.0.1:4577/".into(),
        access: Access::ReadOnly,
    };
    let pairing = world.call_as(&me, invite).await.unwrap();
    assert!(
        pairing.url.starts_with("http://127.0.0.1:4577/#pair="),
        "{}",
        pairing.url
    );
    // No phone could open it.
    assert!(pairing.qr.is_empty());
    let reachable = PairingCreate {
        origin: "http://192.168.1.4:4577".into(),
        access: Access::Full,
    };
    // Refused unless the server listens there, so the QR itself is checked in `auth`.
    let _ = world.call_as(&me, reachable).await;
    let bad = PairingCreate {
        origin: "not an address".into(),
        access: Access::Full,
    };
    assert_eq!(refused(world.call(bad).await), ErrorCode::Invalid);

    world.call(DeviceRevoke { id: "d2".into() }).await.unwrap();
    assert_eq!(world.call_as(&me, DevicesList {}).await.unwrap().len(), 1);
    assert_eq!(
        refused(world.call(DeviceRevoke { id: "d2".into() }).await),
        ErrorCode::NotFound
    );
}

#[tokio::test]
async fn usage_refuses_an_impossible_time_zone() {
    let world = World::new().await;
    for offset in [14 * 60 + 1, -(14 * 60 + 1), i32::MIN] {
        assert_eq!(
            refused(
                world
                    .call(UsageGet {
                        since: 0,
                        utc_offset_minutes: offset,
                        bucket: UsageBucket::default(),
                    })
                    .await
            ),
            ErrorCode::Invalid
        );
    }
    let report = world
        .call(UsageGet {
            since: 0,
            utc_offset_minutes: 14 * 60,
            bucket: UsageBucket::default(),
        })
        .await
        .unwrap();
    assert!(report.rows.is_empty());
}

#[tokio::test]
async fn threads_are_subscribed_searched_and_paged() {
    let world = World::new().await;
    let new = crate::engine::NewThread {
        title: Some("Zebra stripes".into()),
        ..world.options(PermissionMode::FullAccess, Some("hello"))
    };
    let thread = world.app.engine.create(&world.app, new).await.unwrap();
    world.settled(&thread.id).await;
    let (client, _frames) = world.app.hub.connect();
    let view = world
        .call_from(
            client,
            &device(Access::Full),
            ThreadSubscribe {
                id: thread.id.clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(view.thread.id, thread.id);
    world
        .call_from(
            client,
            &device(Access::Full),
            ThreadUnsubscribe {
                id: thread.id.clone(),
            },
        )
        .await
        .unwrap();
    let hits = world
        .call(ThreadsSearch {
            query: "zebra".into(),
            limit: 0,
        })
        .await
        .unwrap();
    assert_eq!(hits.len(), 1, "a limit of 0 still finds one");
    assert!(
        world
            .call(ThreadsSearch {
                query: "  ".into(),
                limit: 5
            })
            .await
            .unwrap()
            .is_empty()
    );
    let all = world
        .call(ItemsBefore {
            thread_id: thread.id.clone(),
            ordinal: i64::MAX,
            limit: 1_000_000,
        })
        .await
        .unwrap();
    assert!(!all.has_older && all.items.len() >= 2);
    let first = all.items[0].ordinal;
    let page = world
        .call(ItemsBefore {
            thread_id: thread.id.clone(),
            ordinal: first,
            limit: 5,
        })
        .await
        .unwrap();
    assert!(page.items.is_empty() && !page.has_older);
    assert_eq!(
        refused(
            world
                .call(ItemsBefore {
                    thread_id: "nope".into(),
                    ordinal: 0,
                    limit: 5
                })
                .await
        ),
        ErrorCode::NotFound
    );
    assert!(world.call(ThreadsArchived {}).await.unwrap().is_empty());
}

#[tokio::test]
async fn long_rows_come_in_pages_that_a_connection_can_carry() {
    const ROWS: i64 = 200;
    let world = World::new().await;
    let thread = world.thread(PermissionMode::FullAccess, None).await;
    let rows = (0..ROWS).map(|at| Item {
        id: format!("row{at}").into(),
        turn_id: None,
        parent_id: None,
        ordinal: 1_000 + at,
        created_at: 0,
        ended_at: Some(0),
        body: ItemBody::Assistant {
            text: "é".repeat(30_000),
            streaming: false,
        },
    });
    let store = &world.app.store;
    store.items_save(&thread.id, rows.collect()).await.unwrap();

    let (client, _frames) = world.app.hub.connect();
    let id = thread.id.clone();
    let device = device(Access::Full);
    let view = world.call_from(client, &device, ThreadSubscribe { id });
    let view = view.await.unwrap();
    let sent = serde_json::to_vec(&view).unwrap().len();
    assert!(sent < rustycrew_peer::MAX_MESSAGE, "{sent} bytes");
    let mut has_older = view.has_older;
    let mut seen: Vec<i64> = view.items.iter().map(|item| item.ordinal).collect();
    assert!(has_older && *seen.last().unwrap() == 1_000 + ROWS - 1);
    while has_older {
        let page = world.call(ItemsBefore {
            thread_id: thread.id.clone(),
            ordinal: seen[0],
            limit: 500,
        });
        let page = page.await.unwrap();
        assert!(serde_json::to_vec(&page).unwrap().len() < rustycrew_peer::MAX_MESSAGE);
        assert!(!page.items.is_empty());
        seen.splice(..0, page.items.iter().map(|item| item.ordinal));
        has_older = page.has_older;
    }
    seen.retain(|ordinal| *ordinal >= 1_000);
    assert!(seen.into_iter().eq(1_000..1_000 + ROWS), "none is missing");
}

#[tokio::test]
async fn calls_pass_through_to_the_engine() {
    let world = World::new().await;
    let created = world
        .call(ThreadCreate {
            project_id: world.project.id.clone(),
            config: config(PermissionMode::FullAccess),
            workspace: WorkspaceKind::Local,
            base_branch: None,
            start_from_remote: false,
            message: Some(text("hello")),
        })
        .await
        .unwrap();
    world.settled(&created.id).await;
    world
        .call(MessageSend {
            thread_id: created.id.clone(),
            client_key: "k1".into(),
            message: text("again"),
            delivery: Delivery::Queue,
        })
        .await
        .unwrap();
    world.settled(&created.id).await;
    assert_eq!(world.written(&created.id).await, ["hello", "again"]);
    let renamed = world
        .call(ThreadUpdate {
            id: created.id.clone(),
            patch: ThreadPatch {
                title: Some("Named".into()),
                pinned: Some(true),
                ..ThreadPatch::default()
            },
        })
        .await
        .unwrap();
    assert_eq!((renamed.title.as_str(), renamed.pinned), ("Named", true));
    world
        .call(ThreadUpdate {
            id: created.id.clone(),
            patch: ThreadPatch {
                archived: Some(true),
                ..ThreadPatch::default()
            },
        })
        .await
        .unwrap();
    assert_eq!(world.call(ThreadsArchived {}).await.unwrap().len(), 1);
}

#[tokio::test]
async fn terminals_open_attach_and_close_through_the_dispatcher() {
    let world = World::new().await;
    let (client, _frames) = world.app.hub.connect();
    let info = world
        .call_from(
            client,
            &device(Access::Full),
            TerminalOpen {
                project_id: world.project.id.clone(),
                thread_id: None,
                cols: 80,
                rows: 24,
                command: Some("echo hi".into()),
            },
        )
        .await
        .unwrap();
    let replay = world
        .call_from(
            client,
            &device(Access::Full),
            TerminalAttach {
                id: info.id.clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(replay.info.id, info.id);
    world
        .call_from(
            client,
            &device(Access::Full),
            TerminalResize {
                id: info.id.clone(),
                cols: 100,
                rows: 30,
            },
        )
        .await
        .unwrap();
    world
        .call_from(
            client,
            &device(Access::Full),
            TerminalDetach {
                id: info.id.clone(),
            },
        )
        .await
        .unwrap();
    world
        .call_from(
            client,
            &device(Access::Full),
            TerminalClose {
                id: info.id.clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        refused(world.call(TerminalClose { id: info.id }).await),
        ErrorCode::NotFound
    );
}

#[tokio::test]
async fn a_client_that_called_is_found_while_it_stays_connected() {
    let world = World::new().await;
    let (client, frames) = world.app.hub.connect();
    world
        .call_from(client, &device(Access::Full), Ping {})
        .await
        .unwrap();
    assert!(super::watch::somebody_looks(&world.app));
    drop(frames);
    world.app.hub.disconnect(client);
    assert!(!super::watch::somebody_looks(&world.app));
    // The command line has no connection to look at.
    world
        .call_from(ClientId(0), &device(Access::Full), Ping {})
        .await
        .unwrap();
    assert!(!super::watch::somebody_looks(&world.app));
}

fn start_in(project: &ProjectId, workspace: WorkspaceKind) -> ThreadCreate {
    ThreadCreate {
        project_id: project.clone(),
        config: config(PermissionMode::FullAccess),
        workspace,
        base_branch: None,
        start_from_remote: false,
        message: Some(text("hello")),
    }
}

#[tokio::test]
async fn threads_without_a_project_have_a_folder_each() {
    let world = World::new().await;
    let project = world.call(ProjectScratch {}).await.unwrap();
    assert!(project.scratch && !project.is_git);
    let again = world.call(ProjectScratch {}).await.unwrap();
    assert_eq!(again, project, "made once");

    let start = || world.call(start_in(&project.id, WorkspaceKind::Local));
    let (one, two) = (start().await.unwrap(), start().await.unwrap());
    let folder = |thread: &Thread| std::path::PathBuf::from(&thread.workspace.path);
    assert!(folder(&one).ends_with("scratch/hello"));
    assert!(folder(&two).ends_with("scratch/hello-2"));
    for thread in [&one, &two] {
        assert!(folder(thread).starts_with(&project.path) && folder(thread).is_dir());
        world.settled(&thread.id).await;
    }
    let tree = start_in(&project.id, WorkspaceKind::Worktree);
    assert_eq!(refused(world.call(tree).await), ErrorCode::Invalid);

    // Windows keeps the folder that an agent works in.
    world.kill_agents();
    files::remove_dir_all(Path::new(&project.path)).unwrap();
    let back = world.call(ProjectScratch {}).await.unwrap();
    assert!(back == project && Path::new(&back.path).is_dir());
}

#[tokio::test]
async fn threads_without_a_project_leave_a_repository_around_the_data_folder_alone() {
    let world = World::new().await;
    let home = &world.app.config.home;
    git(home, &["init", "-q"]);
    let project = world.call(ProjectScratch {}).await.unwrap();
    let thread = world
        .call(start_in(&project.id, WorkspaceKind::Local))
        .await
        .unwrap();
    let thread = world.settled(&thread.id).await;
    let folder = Path::new(&thread.workspace.path);
    let top = git(folder, &["rev-parse", "--show-toplevel"]);
    assert_eq!(Path::new(&top), canonicalize(folder).unwrap());
    assert_eq!(git(home, &["for-each-ref"]), "");

    // One that cannot begin leaves nothing behind.
    let before = fs::read_dir(&project.path).unwrap().count();
    world.app.engine.shutdown(&world.app).await;
    let late = world.call(start_in(&project.id, WorkspaceKind::Local));
    assert_eq!(refused(late.await), ErrorCode::Conflict);
    assert_eq!(fs::read_dir(&project.path).unwrap().count(), before);
}

#[tokio::test]
async fn a_thread_goes_on_in_the_worktree_of_another() {
    let world = World::new().await;
    let create = |workspace| world.call(start_in(&world.project.id, workspace));
    let local = create(WorkspaceKind::Local).await.unwrap();
    let tree = create(WorkspaceKind::Worktree).await.unwrap();
    world.settled(&local.id).await;
    let tree = world.settled(&tree.id).await;
    let beside = |id: &ThreadId| {
        world.call(ThreadCreateBeside {
            worktree_of: id.clone(),
            config: config(PermissionMode::FullAccess),
            message: Some(text("hello")),
        })
    };
    let second = beside(&tree.id).await.unwrap();
    let second = world.settled(&second.id).await;
    assert_eq!(second.workspace, tree.workspace);
    assert_eq!(second.project_id, tree.project_id);

    assert_eq!(refused(beside(&local.id).await), ErrorCode::Invalid);
    assert_eq!(refused(beside(&"nope".into()).await), ErrorCode::NotFound);
    // Windows keeps the folder that an agent works in.
    world.kill_agents();
    // A killed program lets go of its folder a moment later.
    let started = std::time::Instant::now();
    while let Err(error) = files::remove_dir_all(Path::new(&tree.workspace.path)) {
        assert!(started.elapsed().as_secs() < 30, "{error}");
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(refused(beside(&tree.id).await), ErrorCode::Invalid);
}

#[tokio::test]
async fn a_message_can_name_so_many_files_and_no_more() {
    let world = World::new().await;
    let created = world.call(start_in(&world.project.id, WorkspaceKind::Local));
    let id = created.await.unwrap().id;
    world.settled(&id).await;
    let ask = |count: usize| FilesResolve {
        thread_id: id.clone(),
        paths: vec!["README.md".into(); count],
    };
    let found = world.call(ask(RESOLVE_LIMIT)).await.unwrap();
    assert_eq!(found.len(), RESOLVE_LIMIT);
    assert_eq!(found[0].as_deref(), Some("README.md"));
    assert!(world.call(ask(0)).await.unwrap().is_empty());
    assert_eq!(
        refused(world.call(ask(RESOLVE_LIMIT + 1)).await),
        ErrorCode::Invalid
    );
    assert!(Call::FilesResolve(ask(1)).needs_full_access());
}
