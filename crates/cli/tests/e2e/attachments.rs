//! Files sent along with a message.

use crate::harness::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use rustycrew_proto::{rpc::*, *};

/// One transparent pixel.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

#[tokio::test]
async fn uploads_reach_the_agent_and_come_back_unchanged() {
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let png = STANDARD.decode(PNG).unwrap();
    let picture = server
        .attach(&client.token, "pixel.png", "image/png", &png)
        .await;
    assert!(picture.is_image() && picture.size == png.len() as u64);
    let text = server
        .attach(
            &client.token,
            "r%C3%A9sum%C3%A9.txt",
            "text/plain",
            b"hello",
        )
        .await;
    assert_eq!(text.name, "résumé.txt");

    let mut message = message("look at these");
    message.attachments = vec![picture.id.clone(), text.id.clone()];
    let thread = client
        .call(ThreadCreate {
            message: Some(message),
            ..thread_in(&project, ACP, PermissionMode::Supervised)
        })
        .await;
    let id = &thread.id;
    client.follow(id).await;
    let turn = client.turn_end(id, 1).await;
    let answer = assistant_text(&client.view(id), &turn.id);
    let image = format!("[image image/png {} chars]", PNG.len());
    assert!(answer.contains(&image), "{answer}");
    let path = world.home().join("attachments").join(text.id.as_str());
    assert!(answer.contains(path.to_str().unwrap()), "{answer}");

    let download = server
        .get(
            &format!("/api/attachments/{}", picture.id),
            Some(&client.token),
        )
        .await;
    assert!(download.head.contains("nosniff"), "{}", download.head);
    assert_eq!((download.status, download.body), (200, png));
}

#[tokio::test]
async fn unusable_uploads_say_why() {
    let world = World::new();
    let (server, client) = world.start().await;
    let project = world.add_project(&client).await;
    let empty = server
        .upload(&client.token, "a.txt", "text/plain", b"")
        .await;
    assert_eq!(empty.status, 400);
    assert!(empty.text().contains("empty"), "{empty:?}");

    let most = vec![b'a'; MAX_ATTACHMENT_BYTES];
    let full = server
        .upload(&client.token, "full.bin", "text/plain", &most)
        .await;
    assert_eq!(full.status, 200, "{full:?}");
    let more = vec![b'a'; MAX_ATTACHMENT_BYTES + 1];
    let over = server
        .upload(&client.token, "over.bin", "text/plain", &more)
        .await;
    assert_eq!(over.status, 413);
    assert!(over.text().contains("20 MB"), "{over:?}");

    let unpaired = server.upload("nobody", "a.txt", "text/plain", b"a").await;
    assert_eq!(unpaired.status, 401);

    let mut lost = message("look");
    lost.attachments = vec!["att_gone".into()];
    let error = client
        .refused(ThreadCreate {
            message: Some(lost),
            ..thread_in(&project, ACP, PermissionMode::Supervised)
        })
        .await;
    assert!(error.message.contains("attach it again"), "{error:?}");
}
