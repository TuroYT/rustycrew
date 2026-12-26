//! Threads that change their project.

use super::*;

async fn without_project(world: &World) -> ThreadId {
    let project = crate::api::projects::scratch(&world.app).await.unwrap();
    let thread = world.create(NewThread {
        project_id: project.id,
        ..world.options(PermissionMode::FullAccess, Some("Remember the word violet"))
    });
    let id = thread.await.unwrap().id;
    world.settled(&id).await;
    id
}

#[tokio::test]
async fn a_thread_without_a_project_goes_on_in_one() {
    let world = World::new().await;
    let id = without_project(&world).await;
    let before = world.view(&id).await;
    let moved = world
        .app
        .engine
        .move_thread(&world.app, &id, &world.project.id);
    let moved = moved.await.unwrap();
    assert_eq!(moved.project_id, world.project.id);
    assert_eq!(moved.workspace.path, world.project.path);
    assert_eq!(moved.workspace.branch.as_deref(), Some("main"));
    assert!(
        Path::new(&before.thread.workspace.path).is_dir(),
        "files stay"
    );

    let after = world.turn(&id, "Go on").await;
    assert_eq!(after.turns.len(), before.turns.len() + 1);
    assert_eq!(after.turns.last().unwrap().status, TurnStatus::Completed);

    let again = world
        .app
        .engine
        .move_thread(&world.app, &id, &world.project.id);
    assert!(is_refused(again.await, ErrorCode::Conflict));
    let gone = "gone".into();
    let nowhere = world.app.engine.move_thread(&world.app, &id, &gone);
    assert!(is_refused(nowhere.await, ErrorCode::NotFound));
    let scratch = crate::api::projects::scratch(&world.app).await.unwrap();
    let back = world.app.engine.move_thread(&world.app, &id, &scratch.id);
    assert!(is_refused(back.await, ErrorCode::Invalid));
}

#[tokio::test]
async fn the_folder_of_a_thread_becomes_a_project() {
    let world = World::new().await;
    let id = without_project(&world).await;
    let before = world.view(&id).await.thread;
    let project = crate::api::projects::from_thread(&world.app, &id)
        .await
        .unwrap();
    assert!(!project.scratch);
    assert_eq!(project.name, before.title);
    assert_eq!(
        Path::new(&project.path).canonicalize().unwrap(),
        Path::new(&before.workspace.path).canonicalize().unwrap()
    );
    let after = world.view(&id).await.thread;
    assert_eq!(after.project_id, project.id);
    assert_eq!(after.workspace.path, before.workspace.path);
    let again = crate::api::projects::from_thread(&world.app, &id).await;
    assert!(is_refused(again, ErrorCode::Conflict));
}
