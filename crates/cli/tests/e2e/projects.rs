//! Folders the user brings in.

use crate::harness::*;
use rustycrew_proto::rpc::*;

#[tokio::test]
async fn a_folder_that_became_a_repository_is_one_once_added_again() {
    let world = World::new();
    let (_server, client) = world.start().await;
    let folder = world.path("plain é");
    std::fs::create_dir(&folder).unwrap();
    let path = folder.to_str().unwrap().to_owned();
    let plain = client.call(ProjectAdd { path: path.clone() }).await;
    assert!(!plain.is_git);

    git(&folder, &world.path("user"), &["init", "-q"]);
    let again = client.call(ProjectAdd { path: path.clone() }).await;
    assert!(again.is_git);
    assert_eq!(again.id, plain.id);
    client
        .until("everyone to know", |state| {
            let mut projects = state.hello.projects.iter();
            projects.find(|known| known.is_git).map(|_| ())
        })
        .await;
    let error = client
        .refused(ProjectAdd {
            path: format!("{path}/nowhere"),
        })
        .await;
    assert!(error.message.contains("nowhere"), "{error:?}");
}
