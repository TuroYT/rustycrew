use super::*;
use crate::api::harness::{World, text};
use rustycrew_platform::path::canonicalize;
use serde_json::{Value, json};
use std::{fs, time::Duration};

const FIRST: &str = "11111111-1111-4111-8111-111111111111";
const SECOND: &str = "22222222-2222-4222-8222-222222222222";
const HOUR: &str = "2026-12-01T10";

/// A server whose agent has made-up sessions on disk.
struct Sessions {
    world: World,
    root: PathBuf,
}

fn said(kind: &str, folder: &Path, minute: u32, content: Value) -> Value {
    json!({"type": kind, "cwd": folder, "gitBranch": "main",
        "timestamp": format!("{HOUR}:{minute:02}:00.000Z"),
        "message": {"role": kind, "model": "test-model", "content": content}})
}

fn asked(folder: &Path, minute: u32, text: &str) -> Value {
    said("user", folder, minute, json!(text))
}

fn answered(folder: &Path, minute: u32, text: &str) -> Value {
    said(
        "assistant",
        folder,
        minute,
        json!([{"type": "text", "text": text}]),
    )
}

impl Sessions {
    async fn new() -> Self {
        let world = World::new().await;
        let root = world.dir.path().join("claude");
        fs::create_dir_all(root.join("projects")).unwrap();
        let variable = root.to_str().unwrap().to_owned();
        world
            .set(|settings| {
                let fake = settings.agents.get_mut(&"fake".into()).unwrap();
                fake.env.insert("CLAUDE_CONFIG_DIR".into(), variable);
            })
            .await;
        world.app.catalog.refresh(&world.app).await;
        Self { world, root }
    }

    fn project(&self) -> PathBuf {
        canonicalize(self.world.folder()).unwrap()
    }

    fn file(&self, folder: &Path, id: &str) -> PathBuf {
        let name: String = folder
            .to_str()
            .unwrap()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let file = self.root.join("projects").join(name);
        file.join(format!("{id}.jsonl"))
    }

    fn write(&self, folder: &Path, id: &str, records: &[Value]) {
        let file = self.file(folder, id);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let text: String = records.iter().map(|record| format!("{record}\n")).collect();
        let mut all = fs::read_to_string(&file).unwrap_or_default();
        all.push_str(&text);
        fs::write(file, all).unwrap();
    }

    async fn list(&self) -> SessionList {
        self.world.call(SessionsList {}).await.unwrap()
    }

    /// The only session there is.
    async fn only(&self) -> (SessionFolder, PastSession) {
        let mut list = self.list().await;
        assert_eq!(list.folders.len(), 1, "{list:#?}");
        let folder = list.folders.remove(0);
        assert_eq!(folder.sessions.len(), 1, "{folder:#?}");
        (folder.clone(), folder.sessions[0].clone())
    }

    async fn import(&self, id: &str, project_id: Option<ProjectId>) -> Reply<Thread> {
        let call = SessionImport {
            agent: "fake".into(),
            id: id.into(),
            project_id,
        };
        self.world.call(call).await
    }

    async fn view(&self, id: &ThreadId) -> ThreadView {
        let app = &self.world.app;
        app.engine.view(app, id, None).await.unwrap()
    }

    async fn send(&self, id: &ThreadId, message: &str) -> ThreadView {
        let app = &self.world.app;
        let key = new_id("key");
        let sent = app
            .engine
            .send(app, id, &key, text(message), Delivery::Queue)
            .await;
        sent.unwrap();
        self.world.settled(id).await;
        self.view(id).await
    }
}

fn texts(view: &ThreadView) -> Vec<String> {
    let text = |item: &Item| match &item.body {
        ItemBody::User { text, .. } => Some(format!("> {text}")),
        ItemBody::Assistant { text, .. } | ItemBody::Notice { text, .. } => Some(text.clone()),
        _ => None,
    };
    view.items.iter().filter_map(text).collect()
}

#[tokio::test]
async fn a_session_becomes_a_settled_thread_that_goes_on() {
    let sessions = Sessions::new().await;
    let folder = sessions.project();
    let records = [
        asked(&folder, 1, "Fix the door"),
        answered(&folder, 2, "Fixed"),
        asked(&folder, 3, "And the window"),
        answered(&folder, 4, "Also"),
    ];
    sessions.write(&folder, FIRST, &records);
    let (listed, session) = sessions.only().await;
    assert_eq!(listed.project_id.as_ref(), Some(&sessions.world.project.id));
    assert_eq!(session.title, "Fix the door");
    assert_eq!((session.thread_id, session.behind), (None, false));

    let thread = sessions.import(FIRST, None).await.unwrap();
    assert_eq!(thread.project_id, sessions.world.project.id);
    assert_eq!(thread.title, "Fix the door");
    assert!(thread.settled_at.is_some() && !thread.is_unread());
    let view = sessions.view(&thread.id).await;
    assert_eq!(view.turns.len(), 2);
    assert_eq!(
        texts(&view),
        ["> Fix the door", "Fixed", "> And the window", "Also"]
    );

    // Neither listed as new nor imported twice.
    let (_, session) = sessions.only().await;
    assert_eq!(session.thread_id.as_ref(), Some(&thread.id));
    assert!(!session.behind);
    let again = sessions.import(FIRST, None).await.unwrap();
    assert_eq!(again.id, thread.id);
    let app = &sessions.world.app;
    assert_eq!(app.store.threads(false).await.unwrap().len(), 1);

    let view = sessions.send(&thread.id, "history").await;
    assert!(texts(&view).last().unwrap().contains("And the window"));
    assert_eq!(view.thread.settled_at, None);
    let native = app.store.session(&thread.id).await.unwrap().unwrap();
    assert_eq!(native.native_id, FIRST, "the same conversation went on");
}

#[tokio::test]
async fn what_was_said_elsewhere_is_added_once() {
    let sessions = Sessions::new().await;
    let folder = sessions.project();
    sessions.write(&folder, FIRST, &[asked(&folder, 1, "One")]);
    let thread = sessions.import(FIRST, None).await.unwrap();
    let more = [
        answered(&folder, 5, "Late"),
        asked(&folder, 6, "Two"),
        answered(&folder, 7, "Done"),
    ];
    sessions.write(&folder, FIRST, &more);
    assert!(sessions.only().await.1.behind);
    for _ in 0..2 {
        let same = sessions.import(FIRST, None).await.unwrap();
        assert_eq!(same.id, thread.id);
        let view = sessions.view(&thread.id).await;
        assert_eq!(texts(&view), ["> One", "Late", "> Two", "Done"]);
        let ordinals: Vec<u32> = view.turns.iter().map(|turn| turn.ordinal).collect();
        assert_eq!(ordinals, [1, 2]);
        assert!(!view.thread.is_unread());
    }
    assert!(!sessions.only().await.1.behind);

    // It went on here, then elsewhere again.
    sessions.send(&thread.id, "Here").await;
    let mut later = asked(&folder, 8, "There");
    later["timestamp"] = json!("2999-01-01T00:00:00Z");
    sessions.write(&folder, FIRST, &[later]);
    assert!(sessions.only().await.1.behind);
    sessions.import(FIRST, None).await.unwrap();
    let view = sessions.view(&thread.id).await;
    let said = texts(&view);
    assert_eq!(said[..5], ["> One", "Late", "> Two", "Done", "> Here"]);
    assert_eq!(said.last().unwrap(), "> There");
    assert_eq!(said.iter().filter(|text| *text == "> One").count(), 1);
}

#[tokio::test]
async fn a_deleted_thread_can_be_imported_again() {
    let sessions = Sessions::new().await;
    let folder = sessions.project();
    sessions.write(&folder, FIRST, &[asked(&folder, 1, "One")]);
    let thread = sessions.import(FIRST, None).await.unwrap();
    let app = &sessions.world.app;
    app.engine.delete(app, &thread.id, false).await.unwrap();
    assert_eq!(sessions.only().await.1.thread_id, None);
    let again = sessions.import(FIRST, None).await.unwrap();
    assert_ne!(again.id, thread.id);
}

#[tokio::test]
async fn sessions_of_other_folders_make_a_project_or_need_one() {
    let sessions = Sessions::new().await;
    let root = canonicalize(sessions.world.dir.path()).unwrap();
    let (other, gone) = (root.join("other"), root.join("gone"));
    fs::create_dir(&other).unwrap();
    sessions.write(&other, FIRST, &[asked(&other, 1, "One")]);
    sessions.write(&gone, SECOND, &[asked(&gone, 2, "Two")]);
    let list = sessions.list().await;
    let shown: Vec<_> = list
        .folders
        .iter()
        .map(|folder| (folder.name.as_str(), folder.missing))
        .collect();
    assert_eq!(shown, [("gone", true), ("other", false)]);

    let thread = sessions.import(FIRST, None).await.unwrap();
    assert_eq!(thread.workspace.path, other.to_str().unwrap());
    let refused = sessions.import(SECOND, None).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::Conflict);
    let project = sessions.world.project.id.clone();
    let thread = sessions.import(SECOND, Some(project)).await.unwrap();
    // Claude Code only looks in the folder it runs in: the thread knows better.
    let view = sessions.send(&thread.id, "history").await;
    assert!(texts(&view).last().unwrap().contains("Two"));
    let native = sessions.world.app.store.session(&thread.id).await;
    assert_eq!(native.unwrap().unwrap().native_id, SECOND);
}

#[tokio::test]
async fn worktrees_keep_their_folder_and_branch() {
    let sessions = Sessions::new().await;
    let project = sessions.project();
    let tree = canonicalize(sessions.world.dir.path())
        .unwrap()
        .join("tree");
    let add = ["worktree", "add", "-q", "-b", "fix", tree.to_str().unwrap()];
    crate::api::harness::git(&project, &add);
    sessions.write(&tree, FIRST, &[asked(&tree, 1, "One")]);
    let (folder, session) = sessions.only().await;
    assert_eq!(folder.project_id.as_ref(), Some(&sessions.world.project.id));
    assert_eq!(session.ran_in.as_deref(), tree.to_str());
    let thread = sessions.import(FIRST, None).await.unwrap();
    assert_eq!(thread.workspace.kind, WorkspaceKind::Worktree);
    assert_eq!(thread.workspace.path, tree.to_str().unwrap());
    assert_eq!(thread.workspace.branch.as_deref(), Some("fix"));
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_session_open_in_a_terminal_goes_on_as_a_copy() {
    let sessions = Sessions::new().await;
    let folder = sessions.project();
    sessions.write(&folder, FIRST, &[asked(&folder, 1, "One")]);
    let process = json!({"pid": std::process::id(), "sessionId": FIRST, "entrypoint": "cli"});
    fs::create_dir(sessions.root.join("sessions")).unwrap();
    fs::write(sessions.root.join("sessions/1.json"), process.to_string()).unwrap();
    let (_, session) = sessions.only().await;
    assert_eq!(session.open_in, Some(SessionHolder::Terminal));
    let thread = sessions.import(FIRST, None).await.unwrap();
    let view = sessions.send(&thread.id, "Hello").await;
    let said = texts(&view);
    assert!(
        said.iter().any(|text| text.contains("open in a terminal")),
        "{said:?}"
    );
    let store = &sessions.world.app.store;
    let native = store.session(&thread.id).await.unwrap().unwrap();
    assert_ne!(native.native_id, FIRST);
    // The two have parted: nothing more is taken from there.
    sessions.write(&folder, FIRST, &[asked(&folder, 9, "Elsewhere")]);
    assert!(!sessions.only().await.1.behind);
}

#[tokio::test]
async fn messages_are_counted_in_the_background_and_again_when_the_file_grows() {
    let sessions = Sessions::new().await;
    let folder = sessions.project();
    sessions.write(&folder, FIRST, &[asked(&folder, 1, "One")]);
    let counted = async |wanted| {
        for _ in 0..500 {
            let list = sessions.list().await;
            if !list.counting && list.folders[0].sessions[0].messages == Some(wanted) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never counted {wanted}");
    };
    counted(1).await;
    sessions.write(&folder, FIRST, &[answered(&folder, 2, "Two")]);
    counted(2).await;
}

#[tokio::test]
async fn what_this_server_wrote_and_what_is_unknown_is_refused() {
    let sessions = Sessions::new().await;
    let own = canonicalize(&sessions.world.app.config.home).unwrap();
    sessions.write(&own, FIRST, &[asked(&own, 1, "A title, please")]);
    let folder = sessions.project();
    let prompt = drafts::commit_prompt("", &[], "");
    sessions.write(&folder, SECOND, &[asked(&folder, 1, &prompt)]);
    assert!(sessions.list().await.folders.is_empty());
    let unknown = sessions.import("../../etc/passwd", None).await.unwrap_err();
    assert_eq!(unknown.code, ErrorCode::NotFound);
    let call = SessionImport {
        agent: "nobody".into(),
        id: FIRST.into(),
        project_id: None,
    };
    let refused = sessions.world.call(call).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::Invalid);
}

#[tokio::test]
async fn agents_with_the_same_files_count_as_one_and_the_installed_one_goes_on() {
    let sessions = Sessions::new().await;
    let folder = sessions.project();
    let records = [
        asked(&folder, 1, "Fix the door"),
        answered(&folder, 2, "Done."),
    ];
    sessions.write(&folder, FIRST, &records);
    let set_program = async |id: &str, program: Option<&str>| {
        sessions
            .world
            .set(|settings| {
                let mut other = settings.agents[&"fake".into()].clone();
                if let Some(program) = program {
                    other.command = program.into();
                }
                settings.agents.insert(id.into(), other);
            })
            .await;
        sessions
            .world
            .app
            .catalog
            .refresh(&sessions.world.app)
            .await;
    };
    // Its name comes first, but it is not installed.
    set_program("aa-gone", Some("/nowhere/claude")).await;
    let (_, session) = sessions.only().await;
    assert_eq!(session.agent.as_str(), "fake");
    let thread = sessions.import(FIRST, None).await.unwrap();
    // Now it is, which makes nothing new of the session.
    set_program("aa-gone", None).await;
    let (_, session) = sessions.only().await;
    assert_eq!(session.thread_id.as_ref(), Some(&thread.id));
    let call = SessionImport {
        agent: "aa-gone".into(),
        id: FIRST.into(),
        project_id: None,
    };
    assert_eq!(sessions.world.call(call).await.unwrap().id, thread.id);
}
