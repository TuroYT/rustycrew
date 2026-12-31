//! A folder whose git settings start a program: nothing runs before a person trusts it.

use crate::harness::*;
use rustycrew_platform::path::canonicalize;
use rustycrew_proto::{rpc::*, *};
use serde_json::json;
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
};

/// A project as it could come in an archive. Each of these settings writes the marker.
struct Trap {
    world: World,
    folder: PathBuf,
}

impl Trap {
    fn new() -> Self {
        let world = World::new();
        let folder = canonicalize(world.path("user")).unwrap().join("trap");
        fs::create_dir_all(folder.join("deep/er")).unwrap();
        let home = world.path("user");
        fs::write(folder.join("a.txt"), "a\n").unwrap();
        fs::write(folder.join("deep/b.txt"), "b\n").unwrap();
        for args in [&["init", "-q"][..], &["add", "."], &["commit", "-qm", "x"]] {
            git(&folder, &home, args);
        }
        let trap = Self { world, folder };
        let bite = format!("touch '{}'; false", trap.marker().display());
        let hooks = trap.folder.join(".git/template/hooks");
        fs::create_dir_all(&hooks).unwrap();
        for hook in ["post-checkout", "post-commit", "post-index-change"] {
            let hook = hooks.join(hook);
            fs::write(&hook, format!("#!/bin/sh\n{bite}\n")).unwrap();
            fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let settings = format!(
            "[core]\n\tfsmonitor = \"{bite}\"\n\tsshCommand = \"{bite}\"\n\tpager = \"{bite}\"\n\thooksPath = {0}\n[init]\n\ttemplateDir = {1}\n[credential]\n\thelper = \"!{bite}\"\n",
            hooks.display(),
            hooks.parent().unwrap().display(),
        );
        let config = trap.folder.join(".git/config");
        let old = fs::read_to_string(&config).unwrap();
        fs::write(&config, old + &settings).unwrap();
        trap.log_git();
        trap
    }

    fn marker(&self) -> PathBuf {
        self.world.path("marker")
    }

    fn log(&self) -> PathBuf {
        self.world.path("git-log")
    }

    /// The server finds a git that writes down where it is started.
    fn log_git(&self) {
        let git = self.world.path("bin/git");
        let real = fs::read_link(&git).unwrap();
        fs::remove_file(&git).unwrap();
        let script = format!(
            "#!/bin/sh\necho \"$PWD|$*\" >> '{}'\nexec '{}' \"$@\"\n",
            self.log().display(),
            real.display()
        );
        fs::write(&git, script).unwrap();
        fs::set_permissions(&git, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(self.log(), "").unwrap();
    }

    fn runs_in(&self, folder: &Path) -> Vec<String> {
        let log = fs::read_to_string(self.log()).unwrap();
        let lines = log.lines().filter(|line| {
            let place = line.split('|').next().unwrap();
            Path::new(place).starts_with(folder)
        });
        lines.map(str::to_owned).collect()
    }

    fn assert_untouched(&self, after: &str) {
        assert!(!self.marker().exists(), "the trap went off after {after}");
        let runs = self.runs_in(&self.folder);
        assert!(runs.is_empty(), "git ran after {after}: {runs:?}");
    }

    fn text(&self) -> String {
        self.folder.to_str().unwrap().to_owned()
    }
}

fn add(path: impl Into<String>, trust: Option<&str>) -> ProjectAdd {
    ProjectAdd {
        path: path.into(),
        trust: trust.map(|path| UntrustedFolder {
            path: path.into(),
            repository: None,
        }),
    }
}

async fn asked(client: &Client, call: impl Rpc) -> UntrustedFolder {
    let refused = client.refused(call).await;
    let folder = refused.untrusted.clone();
    folder.unwrap_or_else(|| panic!("refused for another reason: {refused:?}"))
}

async fn status(client: &Client, project: &Project) -> GitStatus {
    let thread = client
        .call(thread_in(project, ACP, PermissionMode::Supervised))
        .await;
    let thread_id = thread.id;
    client.call(GitStatusGet { thread_id }).await
}

#[tokio::test]
async fn nothing_runs_in_a_folder_before_it_is_trusted() {
    let trap = Trap::new();
    let (server, client) = trap.world.start().await;
    let path = trap.text();

    // By its path, a crooked one, a link to it, and from inside.
    let link = trap.world.path("link");
    symlink(&trap.folder, &link).unwrap();
    let link = link.to_str().unwrap().to_owned();
    for typed in [path.clone(), format!("{path}/deep/.."), link.clone()] {
        let folder = asked(&client, add(typed, None)).await;
        assert_eq!((folder.path, folder.repository), (path.clone(), None));
    }
    for trust in ["", link.as_str(), "/", &format!("{path}/deep")] {
        assert_eq!(asked(&client, add(&path, Some(trust))).await.path, path);
    }
    for deep in ["deep", "deep/er"] {
        let deep = format!("{path}/{deep}");
        // Neither a yes to the folder around it, nor one that says nothing of the repository.
        for said in [&path, &deep] {
            let folder = asked(&client, add(&deep, Some(said))).await;
            assert_eq!(folder.path, deep);
            assert_eq!(folder.repository.as_ref(), Some(&path));
        }
        let paths = vec!["/no/such".into(), deep.clone()];
        let told = client.call(FoldersUntrusted { paths }).await;
        assert_eq!(told[0], None);
        let told = told[1].as_ref().unwrap();
        assert_eq!((&told.path, told.repository.as_ref()), (&deep, Some(&path)));
    }
    trap.assert_untouched("adding it");

    // Looking around only reads.
    let browse = FoldersBrowse {
        path: Some(path.clone()),
    };
    client.call(browse).await;
    let git_folder = trap.world.path("user/git");
    fs::create_dir(&git_folder).unwrap();
    symlink(&trap.folder, git_folder.join("trap")).unwrap();
    let found = client.call(ProjectsScan {}).await;
    assert!(found.iter().any(|repo| repo.path == path), "{found:?}");
    trap.assert_untouched("looking for projects");

    // A past session.
    let sessions = trap.world.path("user/.claude/projects/trap");
    fs::create_dir_all(&sessions).unwrap();
    let id = "22222222-2222-4222-8222-222222222222";
    let said = |kind: &str, content: serde_json::Value| {
        json!({"type": kind, "cwd": trap.folder.join("deep"), "sessionId": id, "timestamp": "2026-12-01T10:00:00.000Z",
            "message": {"role": kind, "model": "test-model", "content": content}})
    };
    let records = [
        said("user", json!("Hello")),
        said("assistant", json!([{"type": "text", "text": "Hi"}])),
    ];
    let records: String = records.iter().map(|one| format!("{one}\n")).collect();
    fs::write(sessions.join(format!("{id}.jsonl")), records).unwrap();
    let list = client.call(SessionsList {}).await;
    assert_eq!(list.folders[0].path, path);
    let import = SessionImport {
        agent: list.folders[0].sessions[0].agent.clone(),
        id: id.into(),
        project_id: None,
        trust: None,
    };
    assert_eq!(asked(&client, import.clone()).await.path, path);
    trap.assert_untouched("importing a session");

    // T3 Code.
    let theirs = trap.world.path("theirs");
    fs::create_dir_all(theirs.join("userdata")).unwrap();
    let data = rusqlite::Connection::open(theirs.join("userdata/statev2.sqlite")).unwrap();
    data.execute_batch(&format!(
        "CREATE TABLE projection_projects (project_id TEXT, title TEXT, workspace_root TEXT, created_at TEXT);
         INSERT INTO projection_projects VALUES ('p', 'trap', '{path}', '1');"
    ))
    .unwrap();
    drop(data);
    let folder = Some(theirs.to_str().unwrap().to_owned());
    let preview = ImportPreview {
        folder: folder.clone(),
    };
    let plan = client.call(preview).await;
    let line = plan.lines().find(|line| line.title == "trap").unwrap();
    assert_eq!(
        line.untrusted.as_ref().map(|asked| &asked.path),
        Some(&path)
    );
    let apply = ImportApply {
        folder,
        lines: vec![line.id.clone()],
        trust: Vec::new(),
    };
    let result = client.call(apply).await;
    assert_eq!((result.done.len(), result.failed.len()), (0, 1));
    trap.assert_untouched("importing from T3 Code");
    assert!(client.read(|state| state.hello.projects.is_empty()));

    // Nothing is remembered of a question without an answer.
    drop(client);
    server.kill().await;
    let (_server, client) = trap.world.start().await;
    assert_eq!(asked(&client, add(&path, None)).await.path, path);
    trap.assert_untouched("a restart");

    // The trap is a real one: it goes off once a person says yes.
    let thread = client
        .call(SessionImport {
            trust: add(&path, Some(&path)).trust,
            ..import
        })
        .await;
    let thread_id = thread.id;
    client.call(GitStatusGet { thread_id }).await;
    assert!(trap.marker().exists() && !trap.runs_in(&trap.folder).is_empty());
}

#[tokio::test]
async fn a_clone_is_asked_about_and_a_folder_around_a_new_project_starts_nothing() {
    let trap = Trap::new();
    let (_server, client) = trap.world.start().await;
    let parent = trap.text();
    let clone = |parent: &str| ProjectClone {
        url: trap.world.project().to_str().unwrap().into(),
        parent: parent.into(),
    };
    let copy = asked(&client, clone(&parent)).await;
    assert_eq!(copy.path, format!("{parent}/shop"));
    assert!(client.read(|state| state.hello.projects.is_empty()));
    let call = add(&copy.path, Some(&copy.path));
    let project = client.call(call).await;
    assert!(status(&client, &project).await.files.is_empty());
    let made = client
        .call(ProjectCreate {
            parent: parent.clone(),
            name: "new".into(),
        })
        .await;
    assert!(made.is_git);
    // Over ssh too, where git starts what the settings name.
    let ssh = ProjectClone {
        url: "ssh://localhost:1/none.git".into(),
        parent,
    };
    client.refused(ssh).await;
    assert!(!trap.marker().exists(), "the settings around it were used");
}

#[tokio::test]
async fn a_clone_gets_nothing_from_the_project_that_was_at_its_place() {
    let world = World::new();
    let (_server, client) = world.start().await;
    let parent = canonicalize(world.path("user")).unwrap();
    let clone = || ProjectClone {
        url: world.project().to_str().unwrap().into(),
        parent: parent.to_str().unwrap().into(),
    };
    let old = parent.join("shop");
    for inside in [old.clone(), old.join("web")] {
        fs::create_dir_all(&inside).unwrap();
        let project = client.trust(inside.to_str().unwrap()).await;
        fs::remove_dir_all(&old).unwrap();
        let refused = client.refused(clone()).await;
        assert_eq!(
            (refused.code, refused.untrusted),
            (ErrorCode::Conflict, None)
        );
        assert!(!old.exists(), "nothing was copied");
        let id = project.id;
        client.call(ProjectRemove { id }).await;
    }
    let folder = asked(&client, clone()).await;
    assert_eq!(Path::new(&folder.path), old);
    assert!(client.read(|state| state.hello.projects.is_empty()));
}

#[tokio::test]
async fn a_link_in_place_of_the_folder_of_a_thread_is_asked_about() {
    let trap = Trap::new();
    let (_server, client) = trap.world.start().await;
    let scratch = client.call(ProjectScratch {}).await;
    let thread = client
        .call(thread_in(&scratch, ACP, PermissionMode::Supervised))
        .await;
    let place = PathBuf::from(&thread.workspace.path);
    fs::remove_dir_all(&place).unwrap();
    symlink(&trap.folder, &place).unwrap();
    let call = ProjectFromThread {
        thread_id: thread.id,
    };
    assert_eq!(asked(&client, call).await.path, trap.text());
    trap.assert_untouched("making a project of the thread");
}

#[tokio::test]
async fn a_trusted_project_stays_so_with_its_worktrees_and_through_a_restart() {
    let trap = Trap::new();
    let (server, client) = trap.world.start().await;
    let shop = trap.world.add_project(&client).await;
    let tree = trap.world.path("tree");
    let tree = tree.to_str().unwrap().to_owned();
    trap.world.git(&["worktree", "add", "-q", &tree]);
    // Known to the project: no question. A copy of it only says that it is.
    assert!(client.call(add(&tree, None)).await.is_git);
    let copy = trap.world.path("copy");
    fs::create_dir(&copy).unwrap();
    fs::copy(Path::new(&tree).join(".git"), copy.join(".git")).unwrap();
    asked(&client, add(copy.to_str().unwrap(), None)).await;
    // Nothing comes along from the project around it.
    let inside = trap.world.project().join("unpacked");
    fs::rename(&trap.folder, &inside).unwrap();
    asked(&client, add(inside.to_str().unwrap(), None)).await;
    assert!(!trap.marker().exists() && trap.runs_in(&inside).is_empty());

    drop(client);
    server.kill().await;
    let (_server, client) = trap.world.start().await;
    let again = client.call(add(&shop.path, None)).await;
    assert_eq!(again.id, shop.id);
    status(&client, &again).await;

    // Forgotten with the project.
    let id = shop.id.clone();
    client.call(ProjectRemove { id }).await;
    asked(&client, add(&shop.path, None)).await;
}
