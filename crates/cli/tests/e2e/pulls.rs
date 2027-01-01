//! What a person does to a pull request, with a stand-in for `gh`: nothing here reaches GitHub.

use crate::harness::*;
use rustycrew_proto::{rpc::*, *};
use std::{fs, os::unix::fs::PermissionsExt};

/// Knows pull request 7. Merges it, keeps what it is sent and makes its branch.
fn install_gh(world: &World) {
    let folder = world.path("gh");
    fs::create_dir(&folder).unwrap();
    let folder = folder.display();
    let script = format!(
        r#"#!/bin/sh
echo "$*" >> '{folder}/log'
case "$1 $2" in
'pr view')
  state=OPEN
  [ -e '{folder}/merged' ] && state=MERGED
  echo '{{"number":7,"url":"https://github.com/a/b/pull/7","title":"Theirs é","isDraft":false,"baseRefName":"main","headRefName":"theirs","headRefOid":"abc","statusCheckRollup":null,"state":"'$state'"}}';;
'pr checkout') git switch -q -c theirs;;
'auth token') echo none;;
'api --method')
  cat > '{folder}/sent'
  case "$*" in *merge*) touch '{folder}/merged'; echo '{{"merged":true}}';; *) echo '{{}}';; esac;;
*) exit 1;;
esac
"#
    );
    let program = world.path("bin/gh");
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn a_pull_request_is_taken_reviewed_and_merged() {
    let world = World::new();
    install_gh(&world);
    world.git(&["remote", "add", "origin", "https://github.com/a/b.git"]);
    let (_server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let project_id = project.id.clone();
    let thread = client
        .call(PrThread {
            project_id,
            number: 7,
        })
        .await;
    assert_eq!(thread.title, "#7 Theirs é");
    assert_eq!(thread.workspace.kind, WorkspaceKind::Worktree);
    assert_eq!(thread.workspace.branch.as_deref(), Some("theirs"));
    assert_eq!(thread.pull_request.as_ref().unwrap().number, 7);
    assert_ne!(thread.workspace.path, project.path);
    assert_eq!(world.git(&["branch", "--show-current"]), "main");

    let sent = || fs::read_to_string(world.path("gh/sent")).unwrap();
    let (thread_id, number, head) = (thread.id.clone(), 7, String::from("abc"));
    let body = String::from("Looks é");
    client
        .call(PrCommentAdd {
            thread_id: thread_id.clone(),
            number,
            body: body.clone(),
        })
        .await;
    assert_eq!(sent(), r#"{"body":"Looks é"}"#);
    client
        .call(PrReviewAdd {
            thread_id: thread_id.clone(),
            number,
            verdict: PrVerdict::RequestChanges,
            body,
            head: head.clone(),
        })
        .await;
    assert!(sent().contains("REQUEST_CHANGES"));
    let merge = |head: &str| PrMerge {
        thread_id: thread_id.clone(),
        number,
        method: MergeMethod::Squash,
        head: head.into(),
    };
    let refused = client.refused(merge("old")).await;
    assert!(refused.message.contains("New commits"), "{refused:?}");
    client.call(merge(&head)).await;
    client
        .until("the thread to know", |state| {
            let mut threads = state.hello.threads.iter();
            let known = threads.find(|known| known.id == thread_id)?;
            let merged = known.pull_request.as_ref()?.state == PrState::Merged;
            merged.then_some(())
        })
        .await;
}

#[tokio::test]
async fn a_checkout_changes_the_branch_of_the_folder() {
    let world = World::new();
    install_gh(&world);
    world.git(&["remote", "add", "origin", "https://github.com/a/b.git"]);
    let (_server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let thread = client
        .call(thread_in(&project, ACP, PermissionMode::Supervised))
        .await;
    let checkout = || PrCheckout {
        thread_id: thread.id.clone(),
        number: 7,
    };
    fs::write(world.project().join("new.txt"), "mine").unwrap();
    let refused = client.refused(checkout()).await;
    assert!(refused.message.contains("uncommitted"), "{refused:?}");
    fs::remove_file(world.project().join("new.txt")).unwrap();
    let status = client.call(checkout()).await;
    assert_eq!(status.branch.as_deref(), Some("theirs"));
    assert_eq!(world.git(&["branch", "--show-current"]), "theirs");
}
