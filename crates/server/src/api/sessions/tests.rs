use super::*;
use crate::api::harness::{World, text};
use rustycrew_platform::path::canonicalize;
use rustycrew_store::NativeSession;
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
            trust: None,
        };
        let reply = self.world.call(call.clone()).await;
        let Err(RpcError {
            untrusted: Some(folder),
            ..
        }) = reply
        else {
            return reply;
        };
        let trust = Some(folder);
        self.world.call(SessionImport { trust, ..call }).await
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
    // Not one that the agent lists, and still the one this conversation ran with.
    assert_eq!(thread.config.model.as_deref(), Some("test-model"));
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
async fn an_imported_thread_has_the_model_of_its_session() {
    let sessions = Sessions::new().await;
    let app = &sessions.world.app;
    let own = |model: Option<&str>, effort: &str| RunConfig {
        model: model.map(str::to_owned),
        effort: Some(effort.into()),
        ..crate::api::harness::config(PermissionMode::Supervised)
    };
    let of = |model: Option<&str>, default: RunConfig| {
        let config = config(app, &"fake".into(), model, default);
        (config.model, config.effort)
    };
    let known = || Some("claude-fake-small".to_owned());
    let high = || Some("high".to_owned());
    assert_eq!(of(Some("small"), own(None, "high")), (known(), None));
    let same = own(Some("claude-fake-small"), "high");
    assert_eq!(of(Some("small"), same.clone()), (known(), high()));
    let gone = Some("claude-opus-4-6".to_owned());
    assert_eq!(of(gone.as_deref(), same.clone()), (gone, None));
    // The history does not say: as a new thread.
    assert_eq!(of(None, same), (known(), high()));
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
    assert_eq!(shown, [("other", false), (NOWHERE, true)]);
    let lost = &list.folders[1].sessions[0];
    assert_eq!(lost.ran_in.as_deref(), gone.to_str());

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

    // Somebody else made it, and may have unsaved work in it.
    fs::write(tree.join("unsaved.txt"), "x").unwrap();
    let app = &sessions.world.app;
    let refused = app.engine.delete(app, &thread.id, true).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::Conflict);
    assert!(refused.message.contains("did not make"), "{refused:?}");
    app.engine.delete(app, &thread.id, false).await.unwrap();
    assert!(tree.join("unsaved.txt").is_file());
}

#[tokio::test]
async fn worktrees_that_are_gone_go_to_the_repository_in_their_path() {
    let sessions = Sessions::new().await;
    let root = canonicalize(sessions.world.dir.path()).unwrap();
    let (tool, tree) = (root.join("tool"), root.join("worktrees/tool/fix"));
    fs::create_dir(&tool).unwrap();
    crate::api::harness::git(&tool, &["init", "-q"]);
    sessions.write(&tool, FIRST, &[asked(&tool, 1, "One")]);
    sessions.write(&tree, SECOND, &[asked(&tree, 2, "Two")]);
    let list = sessions.list().await;
    assert_eq!(list.folders.len(), 1, "{list:#?}");
    let folder = &list.folders[0];
    assert_eq!((folder.name.as_str(), folder.missing), ("tool", false));
    assert_eq!(folder.sessions.len(), 2);
    let thread = sessions.import(SECOND, None).await.unwrap();
    assert_eq!(thread.workspace.path, tool.to_str().unwrap());
    assert_eq!(thread.workspace.kind, WorkspaceKind::Local);
}

#[tokio::test]
async fn a_session_whose_folder_is_gone_can_do_without_a_project() {
    let sessions = Sessions::new().await;
    let gone = sessions.world.dir.path().join("scratch/idea");
    sessions.write(&gone, FIRST, &[asked(&gone, 1, "An idea")]);
    let scratch = sessions.world.call(ProjectScratch {}).await.unwrap();
    let thread = sessions.import(FIRST, Some(scratch.id.clone())).await;
    let thread = thread.unwrap();
    assert_eq!(thread.project_id, scratch.id);
    let folder = Path::new(&thread.workspace.path);
    assert!(folder.is_dir() && folder.starts_with(&scratch.path));
    let view = sessions.send(&thread.id, "history").await;
    assert!(texts(&view).last().unwrap().contains("An idea"));
}

#[tokio::test]
async fn only_the_newest_recent_sessions_stay_active() {
    let sessions = Sessions::new().await;
    let folder = sessions.project();
    let session = |number: usize, age: Millis| {
        let id = format!("{number:08}-1111-4111-8111-111111111111");
        let at = jiff::Timestamp::from_millisecond(now() - age).unwrap();
        let mut said = asked(&folder, 1, "One");
        said["timestamp"] = json!(at.to_string());
        sessions.write(&folder, &id, &[said]);
        id
    };
    let is_active = async |id: &str| {
        let thread = sessions.import(id, None).await.unwrap();
        assert!(!thread.is_unread());
        thread.settled_at.is_none()
    };
    assert!(!is_active(&session(0, FRESH + 60_000)).await);
    for number in 1..=MAX_FRESH {
        assert!(is_active(&session(number, 60_000)).await, "{number}");
    }
    let next = session(MAX_FRESH + 1, 60_000);
    assert!(!is_active(&next).await);
}

#[tokio::test]
async fn sessions_that_began_here_never_come_back_as_past_ones() {
    let sessions = Sessions::new().await;
    let app = &sessions.world.app;
    let folder = sessions.project();
    let begin = async |id: &str| {
        let new = sessions
            .world
            .thread(PermissionMode::Supervised, None)
            .await
            .id;
        let native = NativeSession {
            agent: "fake".into(),
            native_id: id.into(),
        };
        app.store.session_set(&new, Some(native)).await.unwrap();
        sessions.write(&folder, id, &[asked(&folder, 1, "Here")]);
        new
    };
    let left = begin(FIRST).await;
    let gone = begin(SECOND).await;
    assert!(sessions.list().await.folders.is_empty());
    // As going back, another agent and another project do.
    app.store.session_set(&left, None).await.unwrap();
    app.engine.delete(app, &gone, false).await.unwrap();
    assert!(sessions.list().await.folders.is_empty());
    for id in [FIRST, SECOND] {
        let refused = sessions.import(id, None).await.unwrap_err();
        assert_eq!(refused.code, ErrorCode::Conflict);
    }
}

/// Has a program hold a session, from its number.
#[cfg(target_os = "linux")]
fn hold(sessions: &Sessions, id: &str, pid: u32) {
    let process = json!({"pid": pid, "sessionId": id, "entrypoint": "cli"});
    fs::create_dir_all(sessions.root.join("sessions")).unwrap();
    fs::write(sessions.root.join("sessions/1.json"), process.to_string()).unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_running_agent_gives_way_to_a_terminal_that_opens_its_session() {
    let sessions = Sessions::new().await;
    let folder = sessions.project();
    sessions.write(&folder, FIRST, &[asked(&folder, 1, "One")]);
    let thread = sessions.import(FIRST, None).await.unwrap();
    let store = &sessions.world.app.store;
    let native = async || store.session(&thread.id).await.unwrap().unwrap().native_id;
    sessions.send(&thread.id, "Here").await;
    assert_eq!(native().await, FIRST);
    hold(&sessions, FIRST, std::process::id());
    let view = sessions.send(&thread.id, "Again").await;
    let copies = |view: &ThreadView| {
        let said = texts(view);
        let told = said
            .iter()
            .filter(|text| text.contains("open in a terminal"));
        told.count()
    };
    assert_eq!(copies(&view), 1, "{:?}", texts(&view));
    let copy = native().await;
    assert_ne!(copy, FIRST);
    // From then on it has its own.
    let view = sessions.send(&thread.id, "And again").await;
    assert_eq!((copies(&view), native().await), (1, copy));
}

#[tokio::test]
async fn what_was_said_elsewhere_comes_in_before_the_next_message() {
    let sessions = Sessions::new().await;
    let folder = sessions.project();
    let first = [asked(&folder, 1, "One"), answered(&folder, 2, "Done")];
    sessions.write(&folder, FIRST, &first);
    let thread = sessions.import(FIRST, None).await.unwrap();
    let more = [
        asked(&folder, 3, "In the terminal"),
        answered(&folder, 4, "Terminal answer"),
    ];
    sessions.write(&folder, FIRST, &more);
    let view = sessions.send(&thread.id, "Here").await;
    let said = texts(&view);
    let start = [
        "> One",
        "Done",
        "> In the terminal",
        "Terminal answer",
        "> Here",
    ];
    assert_eq!(said[..5], start);
    let ordinals: Vec<u32> = view.turns.iter().map(|turn| turn.ordinal).collect();
    assert_eq!(ordinals, [1, 2, 3]);
    // Nothing went on since: the next message adds nothing else.
    let view = sessions.send(&thread.id, "More").await;
    assert_eq!(view.turns.len(), 4);
}

/// The end of a turn that is not written yet must not be read as a turn that still runs.
#[tokio::test]
async fn nothing_comes_in_from_elsewhere_before_the_last_turn_is_written() {
    let sessions = Sessions::new().await;
    let folder = sessions.project();
    let first = [asked(&folder, 1, "One"), answered(&folder, 2, "Done")];
    sessions.write(&folder, FIRST, &first);
    let thread = sessions.import(FIRST, None).await.unwrap();
    let database = || rusqlite::Connection::open(sessions.world.app.config.database()).unwrap();
    database()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE UPDATE ON turns \
             BEGIN SELECT RAISE(ABORT, 'the disk is full'); END",
        )
        .unwrap();
    sessions.send(&thread.id, "Here").await;
    let mut later = asked(&folder, 8, "There");
    later["timestamp"] = json!("2999-01-01T00:00:00Z");
    sessions.write(&folder, FIRST, &[later]);
    let refused = sessions.import(FIRST, None).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::Internal);
    assert!(!texts(&sessions.view(&thread.id).await).contains(&"> There".to_owned()));
    database().execute_batch("DROP TRIGGER refuse").unwrap();
    sessions.import(FIRST, None).await.unwrap();
    let view = sessions.view(&thread.id).await;
    assert_eq!(texts(&view).last().unwrap(), "> There");
    let ended = |turn: &Turn| turn.status == TurnStatus::Completed || turn.ordinal == 3;
    assert!(view.turns.iter().all(ended), "{:#?}", view.turns);
}

#[tokio::test]
async fn a_long_day_elsewhere_removes_nothing() {
    let sessions = Sessions::new().await;
    let folder = sessions.project();
    let two = [asked(&folder, 1, "One"), asked(&folder, 2, "Two")];
    sessions.write(&folder, FIRST, &two);
    let thread = sessions.import(FIRST, None).await.unwrap();
    let mut more = vec![asked(&folder, 3, "Three")];
    more.extend((0..4_100).map(|_| answered(&folder, 4, "Step")));
    sessions.write(&folder, FIRST, &more);
    sessions.import(FIRST, None).await.unwrap();
    let app = &sessions.world.app;
    let turns = app.store.turns(&thread.id).await.unwrap();
    let ordinals: Vec<u32> = turns.iter().map(|turn| turn.ordinal).collect();
    assert_eq!(ordinals, [1, 2, 3]);
    let (items, _) = app
        .store
        .items_before(&thread.id, None, 9_999)
        .await
        .unwrap();
    let left_out = items.iter().filter(|item| {
        matches!(&item.body, ItemBody::Notice { text, .. } if text.contains("were not imported"))
    });
    assert_eq!(left_out.count(), 1, "it says that something is missing");
}

#[tokio::test]
async fn work_done_here_is_not_news_from_elsewhere() {
    let sessions = Sessions::new().await;
    let folder = sessions.project();
    sessions.write(&folder, FIRST, &[asked(&folder, 1, "One")]);
    let thread = sessions.import(FIRST, None).await.unwrap();
    let app = &sessions.world.app;
    let hang = app
        .engine
        .send(app, &thread.id, "key", text("hang"), Delivery::Queue);
    hang.await.unwrap();
    let mut said = asked(&folder, 1, "hang");
    said["timestamp"] = json!("2999-01-01T00:00:00Z");
    sessions.write(&folder, FIRST, &[said]);
    assert!(!sessions.only().await.1.behind);
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_session_open_in_a_terminal_goes_on_as_a_copy() {
    let sessions = Sessions::new().await;
    let folder = sessions.project();
    sessions.write(&folder, FIRST, &[asked(&folder, 1, "One")]);
    hold(&sessions, FIRST, std::process::id());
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

#[test]
fn counting_is_free_again_when_its_task_is_dropped() {
    static FLAG: AtomicBool = AtomicBool::new(false);
    let only = Only::take(&FLAG).unwrap();
    assert!(Only::take(&FLAG).is_none());
    let runtime = tokio::runtime::Builder::new_current_thread().build();
    let runtime = runtime.unwrap();
    runtime.spawn(async move {
        let _only = only;
        std::future::pending::<()>().await;
    });
    drop(runtime);
    assert!(Only::take(&FLAG).is_some());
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
        trust: None,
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
        trust: None,
    };
    assert_eq!(sessions.world.call(call).await.unwrap().id, thread.id);
}

#[tokio::test]
async fn a_session_listed_before_the_agents_answered_is_imported_with_one_that_is_there() {
    let sessions = Sessions::new().await;
    let folder = sessions.project();
    sessions.write(&folder, FIRST, &[asked(&folder, 1, "One")]);
    let app = &sessions.world.app;
    // Saved a moment ago: nobody has looked at either of them yet.
    sessions
        .world
        .set(|settings| {
            let fake = settings.agents.get_mut(&"fake".into()).unwrap();
            fake.env.insert("NEW".into(), "1".into());
            let mut gone = fake.clone();
            gone.command = "/nowhere/claude".into();
            settings.agents.insert("gone".into(), gone);
            settings.default_config.agent = "gone".into();
        })
        .await;
    let (_, session) = sessions.only().await;
    assert_eq!(
        session.agent.as_str(),
        "gone",
        "nothing is known against it"
    );
    let call = SessionImport {
        agent: session.agent,
        id: FIRST.into(),
        project_id: None,
        trust: None,
    };
    let import = sessions.world.call(call);
    let look = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        app.catalog.refresh(app).await
    };
    let (thread, _) = tokio::join!(import, look);
    let thread = thread.unwrap();
    assert_eq!(thread.config.agent.as_str(), "fake");
    let view = sessions.send(&thread.id, "history").await;
    assert!(texts(&view).last().unwrap().contains("One"));
    // Known by now, whatever was listed.
    assert_eq!(sessions.only().await.1.agent.as_str(), "fake");
}

#[tokio::test]
async fn a_folder_that_only_claims_to_be_a_worktree_is_not_worked_in() {
    let sessions = Sessions::new().await;
    let project = sessions.project();
    let root = canonicalize(sessions.world.dir.path()).unwrap();
    let tree = root.join("tree");
    let add = ["worktree", "add", "-q", "-b", "fix", tree.to_str().unwrap()];
    crate::api::harness::git(&project, &add);
    let copy = root.join("copy");
    fs::create_dir(&copy).unwrap();
    fs::copy(tree.join(".git"), copy.join(".git")).unwrap();
    let records = [asked(&copy, 1, "Fix it"), answered(&copy, 2, "Fixed")];
    sessions.write(&copy, FIRST, &records);
    let thread = sessions.import(FIRST, None).await.unwrap();
    assert_eq!(thread.project_id, sessions.world.project.id);
    assert_eq!(Path::new(&thread.workspace.path), project);
    assert!(!thread.workspace.borrowed);
}

#[tokio::test]
async fn nothing_starts_in_what_took_the_place_of_a_borrowed_worktree() {
    let sessions = Sessions::new().await;
    let world = &sessions.world;
    let project = sessions.project();
    let root = canonicalize(world.dir.path()).unwrap();
    let tree = root.join("place").join("tree");
    let place = tree.to_str().unwrap().to_owned();
    fs::create_dir(root.join("place")).unwrap();
    let git = crate::api::harness::git;
    git(&project, &["worktree", "add", "-q", "-b", "fix", &place]);
    let records = [asked(&tree, 1, "Fix it"), answered(&tree, 2, "Fixed")];
    sessions.write(&tree, FIRST, &records);
    let thread = sessions.import(FIRST, None).await.unwrap();
    assert!(thread.workspace.borrowed);
    let id = &thread.id;
    let status = || GitStatusGet {
        thread_id: id.clone(),
    };
    world.call(status()).await.unwrap();
    let view = sessions.send(id, "Go on").await;
    let turn = view.turns.last().unwrap().clone();
    assert_eq!(turn.status, TurnStatus::Completed, "{turn:?}");

    // Its folder is gone: a clone may not take its place, nor that of a folder around it.
    let thread_id = id.clone();
    // Windows keeps a folder that a program works in.
    world.call(SessionRestart { thread_id }).await.unwrap();
    rustycrew_platform::files::remove_dir_all(&tree).unwrap();
    let source = |name: &str| {
        let source = root.join("sources").join(name);
        fs::create_dir_all(&source).unwrap();
        git(&source, &["init", "-q", "-b", "main"]);
        fs::write(source.join("a.txt"), "a").unwrap();
        git(&source, &["add", "."]);
        git(&source, &["commit", "-q", "--allow-empty", "-m", "first"]);
        source.to_str().unwrap().to_owned()
    };
    let clone = |name: &str, parent: &Path| ProjectClone {
        url: source(name),
        parent: parent.to_str().unwrap().into(),
    };
    let mut stored = world.app.store.thread(id).await.unwrap().unwrap();
    for archived_at in [None, Some(1)] {
        stored.archived_at = archived_at;
        world.app.store.thread_save(&stored).await.unwrap();
        let refused = world.call(clone("tree", &root.join("place"))).await;
        let refused = refused.unwrap_err();
        assert_eq!(
            (refused.code, &refused.untrusted),
            (ErrorCode::Conflict, &None)
        );
        assert!(refused.message.contains(&place), "{refused:?}");
        fs::remove_dir(root.join("place")).unwrap();
        let around = world.call(clone("place", &root)).await.unwrap_err();
        assert_eq!(
            (around.code, &around.untrusted),
            (ErrorCode::Conflict, &None)
        );
        fs::create_dir(root.join("place")).expect("nothing was copied");
    }
    let beside = world.call(clone("tre", &root.join("place"))).await;
    assert!(
        beside.unwrap_err().untrusted.is_some(),
        "a name that only starts alike"
    );
    stored.archived_at = None;
    world.app.store.thread_save(&stored).await.unwrap();

    // Something else is there, which names a program for git to start.
    fs::rename(source("other"), &tree).unwrap();
    let marker = root.join("marker");
    let bite = format!("touch '{}'; false", marker.display());
    git(&tree, &["config", "core.fsmonitor", &bite]);
    let refused = world.call(status()).await.unwrap_err();
    assert!(refused.message.contains("not a worktree"), "{refused:?}");
    let open = TerminalOpen {
        project_id: thread.project_id.clone(),
        thread_id: Some(id.clone()),
        cols: 80,
        rows: 24,
        command: None,
    };
    let refused = world.call(open).await.unwrap_err();
    assert!(refused.message.contains("not a worktree"), "{refused:?}");
    let revert = ThreadRevert {
        thread_id: id.clone(),
        turn_id: turn.id.clone(),
        restore_files: true,
    };
    let refused = world.call(revert).await.unwrap_err();
    assert!(refused.message.contains("not a worktree"), "{refused:?}");
    let view = sessions.send(id, "Go on").await;
    let turn = view.turns.last().unwrap();
    assert_eq!(turn.status, TurnStatus::Failed, "{turn:?}");
    assert!(!marker.exists(), "git started what the folder names");
}
