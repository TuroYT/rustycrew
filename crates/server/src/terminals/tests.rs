use super::*;
use crate::{App, Config, auth::Auth, catalog::Catalog, engine, hub::CLIENT_BUFFER};
use rustycrew_store::Store;
use std::sync::Arc;
use tokio::{sync::mpsc, time::timeout};

const SOON: Duration = Duration::from_secs(20);

struct Fixture {
    app: Shared,
    folder: tempfile::TempDir,
}

impl Fixture {
    async fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let config = Config::new(folder.path().to_owned(), ([127, 0, 0, 1], 0).into());
        let store = Store::open(&config.database()).unwrap();
        let settings = Settings {
            shell: rustycrew_platform::testing::SHELL.into(),
            ..Settings::default()
        };
        store.settings_save(&settings).await.unwrap();
        for (id, path) in [
            ("here", folder.path().to_str().unwrap()),
            ("gone", "/nonexistent"),
        ] {
            let project = Project {
                id: id.into(),
                name: id.into(),
                path: path.into(),
                is_git: false,
                default_branch: None,
                missing: false,
                position: 0,
                pinned: false,
                created_at: 0,
                default_config: None,
                default_workspace: None,
                actions: Vec::new(),
                scratch: false,
                agent_browser: None,
            };
            store.project_save(&project).await.unwrap();
        }
        let app = Arc::new(App {
            boot_id: String::new(),
            store,
            hub: Hub::new(),
            catalog: Catalog::new(),
            engine: engine::Engine::new(),
            terminals: Terminals::new(),
            browser: crate::browser::Browser::default(),
            auth: Auth::new(),
            connect: crate::connect::Connect::default(),
            dictation: Default::default(),
            counting: Default::default(),
            resets: Default::default(),
            awake: Default::default(),
            updates: Default::default(),
            machine: rustycrew_peer::MachineSecret::generate().unwrap(),
            config,
        });
        Self { app, folder }
    }

    async fn open(&self, project: &str, command: &str) -> Result<TerminalInfo, RpcError> {
        let call = TerminalOpen {
            project_id: project.into(),
            thread_id: None,
            cols: 0,
            rows: 5000,
            command: Some(command.into()),
        };
        self.app.terminals.open(&self.app, call).await
    }
}

async fn next(frames: &mut mpsc::Receiver<ServerFrame>) -> ServerFrame {
    timeout(SOON, frames.recv()).await.unwrap().unwrap()
}

async fn until_exit(frames: &mut mpsc::Receiver<ServerFrame>) -> i32 {
    loop {
        if let ServerFrame::Shell {
            change: ShellChange::Terminal { terminal },
        } = next(frames).await
            && let Some(code) = terminal.exit_code
        {
            return code;
        }
    }
}

#[tokio::test]
async fn an_ended_terminal_stays_readable_until_closed() {
    let fixture = Fixture::new().await;
    let (app, terminals) = (&fixture.app, &fixture.app.terminals);
    let (client, mut frames) = app.hub.connect();
    let info = fixture.open("here", " \n").await.unwrap();
    assert_eq!(
        (info.cols, info.rows, info.title.as_str()),
        (2, 1000, "Terminal 1")
    );
    assert!(!info.busy);
    assert_eq!(info.cwd, fixture.folder.path().to_str().unwrap());

    terminals.resize(app, &info.id, 100, 30).unwrap();
    assert_eq!(terminals.list()[0].cols, 100);
    let input = |text: &str| terminals.input(&info.id, &STANDARD.encode(text));
    assert_eq!(
        terminals.input(&info.id, "%").unwrap_err().code,
        ErrorCode::Invalid
    );
    input("echo o''k; exit 7\r").unwrap();
    assert_eq!(until_exit(&mut frames).await, 7);

    assert_eq!(input("x").unwrap_err().code, ErrorCode::Conflict);
    terminals.resize(app, &info.id, 90, 30).unwrap();
    assert_eq!(terminals.list()[0].cols, 100);
    let replay = terminals.attach(app, client, &info.id).unwrap();
    assert_eq!(replay.info.exit_code, Some(7));
    let text = String::from_utf8(STANDARD.decode(replay.data).unwrap()).unwrap();
    assert!(text.contains("ok\r\n"), "{text}");
    assert!(matches!(
        next(&mut frames).await,
        ServerFrame::Terminal {
            event: TerminalEvent::Exited { code: 7 },
            ..
        }
    ));

    terminals.close(app, &info.id).unwrap();
    assert!(terminals.list().is_empty());
    assert!(matches!(
        next(&mut frames).await,
        ServerFrame::Shell {
            change: ShellChange::TerminalRemoved { .. }
        }
    ));
    let gone = terminals.close(app, &info.id).unwrap_err();
    assert_eq!(gone.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn failures_to_open_are_explained() {
    let fixture = Fixture::new().await;
    let unknown = fixture.open("unknown", "").await.unwrap_err();
    assert_eq!(unknown.code, ErrorCode::NotFound);
    let gone = fixture.open("gone", "").await.unwrap_err();
    assert_eq!(gone.code, ErrorCode::External);
    assert!(gone.message.contains("/nonexistent"), "{gone}");
    assert!(fixture.app.terminals.list().is_empty());
}

#[tokio::test]
async fn detached_and_disconnected_clients_get_nothing() {
    let fixture = Fixture::new().await;
    let (app, terminals) = (&fixture.app, &fixture.app.terminals);
    let id = fixture.open("here", "").await.unwrap().id;
    let (client, mut frames) = app.hub.connect();
    terminals.attach(app, client, &id).unwrap();
    terminals.attach(app, client, &id).unwrap();
    terminals
        .input(&id, &STANDARD.encode("echo a''b\r"))
        .unwrap();
    let mut seen = Vec::new();
    while !String::from_utf8_lossy(&seen).contains("ab\r\n") {
        if let ServerFrame::Terminal {
            event: TerminalEvent::Output { data, .. },
            ..
        } = next(&mut frames).await
        {
            seen.extend(STANDARD.decode(data).unwrap());
        }
    }
    let seen = String::from_utf8_lossy(&seen);
    assert_eq!(
        seen.matches("ab\r\n").count(),
        1,
        "attached twice, delivered once: {seen}"
    );

    terminals.detach(client, &id);
    while frames.try_recv().is_ok() {}
    terminals
        .input(&id, &STANDARD.encode("echo c''d\r"))
        .unwrap();
    let silence = timeout(Duration::from_millis(300), frames.recv()).await;
    assert!(silence.is_err(), "{silence:?}");

    app.hub.disconnect(client);
    terminals.detach_all(client);
    let late = terminals.attach(app, client, &id).unwrap_err();
    assert_eq!(late.code, ErrorCode::Conflict);
    terminals.shutdown().await;
}

/// A slow client must lose old terminal output, not its other frames.
#[tokio::test]
async fn a_flood_never_makes_the_client_lag() {
    let fixture = Fixture::new().await;
    let (app, terminals) = (&fixture.app, &fixture.app.terminals);
    let (client, mut frames) = app.hub.connect();
    // The console of Windows draws its screen instead of passing on every byte.
    let size = if cfg!(windows) { 2_000_000 } else { 20_000_000 };
    let command = format!("head -c {size} /dev/zero | tr '\\0' x; echo; echo the-''end; exit 0");
    let call = TerminalOpen {
        project_id: "here".into(),
        thread_id: None,
        cols: 80,
        rows: 24,
        command: Some(command),
    };
    let id = terminals.open(app, call).await.unwrap().id;
    let replay = terminals.attach(app, client, &id).unwrap();
    let mut end = replay.offset + STANDARD.decode(replay.data).unwrap().len() as u64;
    let mut tail = Vec::new();
    loop {
        let waiting = app.hub.waiting(client).unwrap();
        assert!(waiting < CLIENT_BUFFER / 4, "{waiting}");
        match next(&mut frames).await {
            ServerFrame::Terminal {
                event: TerminalEvent::Output { offset, data },
                ..
            } => {
                assert!(offset >= end, "output is never repeated");
                let data = STANDARD.decode(data).unwrap();
                end = offset + data.len() as u64;
                tail.extend(data);
                tail.drain(..tail.len().saturating_sub(1000));
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            ServerFrame::Terminal {
                event: TerminalEvent::Exited { .. },
                ..
            } => break,
            ServerFrame::Shell { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    assert!(cfg!(windows) || end > size);
    assert!(String::from_utf8_lossy(&tail).contains("the-end"));
}

#[tokio::test]
async fn terminals_close_with_their_project_and_with_the_server() {
    let fixture = Fixture::new().await;
    let (app, terminals) = (&fixture.app, &fixture.app.terminals);
    let first = fixture.open("here", "").await.unwrap().id;
    // Ignores the hangup, so it has to be killed.
    let second = fixture
        .open("here", "trap '' HUP; sleep 60")
        .await
        .unwrap()
        .id;
    let ids: Vec<_> = terminals.list().into_iter().map(|info| info.id).collect();
    assert_eq!(ids, [first.clone(), second]);
    terminals.close_for(app, Some(&"thr".into()), Some(&"other".into()));
    terminals.close_for(app, None, None);
    assert_eq!(terminals.list().len(), 2);
    terminals.close(app, &first).unwrap();
    let started = std::time::Instant::now();
    terminals.shutdown().await;
    assert!(started.elapsed() < Duration::from_secs(4));
    fixture.open("here", "").await.unwrap();
    terminals.close_for(app, None, Some(&"here".into()));
    assert!(terminals.list().is_empty());
}

/// The title of the terminal at the first announcement with this `busy` flag.
#[cfg(any(target_os = "linux", windows))]
async fn title_when_busy(frames: &mut mpsc::Receiver<ServerFrame>, busy: bool) -> String {
    loop {
        if let ServerFrame::Shell {
            change: ShellChange::Terminal { terminal },
        } = next(frames).await
            && terminal.busy == busy
        {
            return terminal.title;
        }
    }
}

#[test]
fn a_terminal_without_a_command_gets_the_lowest_free_number() {
    let none = std::iter::empty::<&str>();
    assert_eq!(numbered(none), "Terminal 1");
    assert_eq!(
        numbered(["Terminal 1", "Terminal 3"].into_iter()),
        "Terminal 2"
    );
    assert_eq!(
        numbered(["npm run dev", "Terminal 2"].into_iter()),
        "Terminal 1"
    );
    assert_eq!(
        numbered(["Terminal 1", "Terminal 2"].into_iter()),
        "Terminal 3"
    );
}

#[test]
fn the_program_in_front_names_the_terminal_and_makes_it_busy() {
    assert_eq!(shown("Terminal 1", None), ("Terminal 1".into(), false));
    assert_eq!(shown("Terminal 1", Some("cargo")), ("cargo".into(), true));
    // The name is unknown: busy still shows, under the usual title.
    assert_eq!(shown("Terminal 1", Some("")), ("Terminal 1".into(), true));
    assert_eq!(shown("Terminal 1", Some(" ")), ("Terminal 1".into(), true));
    assert_eq!(
        shown("T", Some(&"é".repeat(61))),
        ("é".repeat(MAX_TITLE), true)
    );
}

#[tokio::test]
async fn numbers_are_per_thread_and_come_back_when_a_terminal_closes() {
    let fixture = Fixture::new().await;
    let (app, terminals) = (&fixture.app, &fixture.app.terminals);
    for id in ["a", "b"] {
        let workspace = Workspace {
            kind: WorkspaceKind::Local,
            path: fixture.folder.path().to_str().unwrap().into(),
            branch: None,
            base_branch: None,
            borrowed: false,
        };
        let config = RunConfig {
            agent: "fake".into(),
            model: None,
            effort: None,
            mode: PermissionMode::Supervised,
            plan: false,
            options: Default::default(),
        };
        let thread = Thread::new(id.into(), "here".into(), id, config, workspace, 1);
        app.store.thread_save(&thread).await.unwrap();
    }
    let open = |thread: Option<&str>| {
        let call = TerminalOpen {
            project_id: "here".into(),
            thread_id: thread.map(Into::into),
            cols: 80,
            rows: 24,
            command: None,
        };
        terminals.open(app, call)
    };
    let (a1, a2, b1, none1) = (
        open(Some("a")).await.unwrap(),
        open(Some("a")).await.unwrap(),
        open(Some("b")).await.unwrap(),
        open(None).await.unwrap(),
    );
    let titles = [&a1, &a2, &b1, &none1].map(|info| info.title.clone());
    assert_eq!(
        titles,
        ["Terminal 1", "Terminal 2", "Terminal 1", "Terminal 1"]
    );
    terminals.close(app, &a1.id).unwrap();
    assert_eq!(open(Some("a")).await.unwrap().title, "Terminal 1");
    terminals.shutdown().await;
}

#[cfg(any(target_os = "linux", windows))]
#[tokio::test]
async fn a_running_program_titles_the_terminal_until_it_ends() {
    let fixture = Fixture::new().await;
    let (app, terminals) = (&fixture.app, &fixture.app.terminals);
    let (_client, mut frames) = app.hub.connect();
    let call = TerminalOpen {
        project_id: "here".into(),
        thread_id: None,
        cols: 80,
        rows: 24,
        command: None,
    };
    let info = terminals.open(app, call).await.unwrap();
    let send = |text: &str| terminals.input(&info.id, &STANDARD.encode(text)).unwrap();
    send("sleep 30\r");
    assert_eq!(title_when_busy(&mut frames, true).await, "sleep");
    assert_eq!(terminals.list()[0].title, "sleep");
    send("\u{3}");
    assert_eq!(title_when_busy(&mut frames, false).await, "Terminal 1");
    assert!(!terminals.list()[0].busy);
    terminals.shutdown().await;
}
