//! Links that make members, new passwords, disabling and deleting.

use super::link::{client, dial, list, machine};
use super::*;
use rustycrew_connect_api::{
    Members,
    link::{CLOSE_DISABLED, CLOSE_NOT_ALLOWED, STATUS_DISABLED},
};

impl Browser {
    /// The code of a link made by the owner.
    async fn invite(&mut self, member: Option<&str>) -> String {
        let answer = self
            .send("POST", "/api/invitations", Some(json!({"member": member})))
            .await;
        assert_eq!(answer.status, StatusCode::OK, "{}", answer.message());
        answer.json()["code"].as_str().unwrap().to_owned()
    }

    async fn look(&mut self, code: &str) -> Answer {
        self.send("POST", "/api/join/look", Some(json!({"code": code})))
            .await
    }

    async fn join(&mut self, code: &str, name: &str, password: &str) -> Answer {
        let form = json!({"code": code, "name": name, "password": password, "browser": "Firefox"});
        self.send("POST", "/api/join", Some(form)).await
    }

    async fn members(&mut self) -> Members {
        let answer = self.get("/api/members").await;
        serde_json::from_slice(&answer.body).unwrap_or_else(|_| panic!("{}", answer.message()))
    }
}

async fn id_of(site: &Site, name: &str) -> String {
    let account = site.app.store.account_by_name(name.into()).await;
    account.unwrap().unwrap().id
}

#[tokio::test]
async fn a_new_member_uses_a_link_once() {
    let site = Site::new().await;
    let mut ada = site.owner().await;
    let code = ada.invite(None).await;

    let mut bob = site.browser("203.0.113.7");
    assert_eq!(bob.look(&code).await.json(), json!({"for": "account"}));
    // The link is for a name and a password, not the other way round.
    let bad = bob.join(&code, "b b", PASSWORD).await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let short = bob.join(&code, "bob", "short").await;
    assert_eq!(short.status, StatusCode::BAD_REQUEST);
    // A name that is taken does not use the link up.
    let taken = bob.join(&code.to_lowercase(), "ADA", PASSWORD).await;
    assert_eq!(taken.status, StatusCode::CONFLICT);
    assert!(taken.message().contains("taken"));

    let joined = bob.join(&code.to_lowercase(), "bob", PASSWORD).await;
    assert_eq!(
        joined.status,
        StatusCode::NO_CONTENT,
        "{}",
        joined.message()
    );
    let me = bob.me().await.unwrap();
    assert_eq!((me.name.as_str(), me.role), ("bob", Role::Member));

    let mut other = site.browser("203.0.113.8");
    assert_eq!(other.look(&code).await.status, StatusCode::FORBIDDEN);
    let again = other.join(&code, "eve", PASSWORD).await;
    assert_eq!(again.status, StatusCode::FORBIDDEN);
    assert!(other.me().await.is_none());

    let people = ada.members().await;
    let names: Vec<_> = people.members.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["ada", "bob"]);
    assert!(people.invitations.is_empty());
}

#[tokio::test]
async fn only_the_owner_makes_links_and_switches_members() {
    let site = Site::new().await;
    let mut ada = site.owner().await;
    let mut bob = site.member("bob").await;
    let mut stranger = site.browser("203.0.113.9");
    let bob_id = id_of(&site, "bob").await;
    let attempts = [
        ("GET", "/api/members".to_owned(), json!(null)),
        ("POST", "/api/invitations".into(), json!({"member": null})),
        ("DELETE", "/api/invitations/1".into(), json!(null)),
        (
            "PUT",
            format!("/api/members/{bob_id}"),
            json!({"disabled": true}),
        ),
        ("DELETE", format!("/api/members/{bob_id}"), json!(null)),
    ];
    for (method, path, body) in attempts {
        let body = (!body.is_null()).then_some(body);
        let member = bob.send(method, &path, body.clone()).await;
        assert_eq!(member.status, StatusCode::FORBIDDEN, "{method} {path}");
        let nobody = stranger.send(method, &path, body).await;
        assert_eq!(nobody.status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
    assert!(bob.me().await.is_some());

    // The owner cannot be disabled, not even by the owner.
    let owner = id_of(&site, "ada").await;
    let off = json!({"disabled": true});
    let refused = ada
        .send("PUT", &format!("/api/members/{owner}"), Some(off))
        .await;
    assert_eq!(refused.status, StatusCode::NOT_FOUND);
    let unknown = ada
        .send(
            "PUT",
            "/api/members/acc_none",
            Some(json!({"disabled": true})),
        )
        .await;
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);
    // Nor deleted.
    for id in [owner.as_str(), "acc_none"] {
        let path = format!("/api/members/{id}");
        assert_eq!(ada.status("DELETE", &path).await, StatusCode::NOT_FOUND);
    }
    assert!(ada.me().await.is_some());
}

#[tokio::test]
async fn a_member_chooses_a_new_password_with_a_link() {
    let site = Site::new().await;
    let mut ada = site.owner().await;
    let mut bob = site.member("bob").await;
    let bob_id = id_of(&site, "bob").await;

    let first = ada.invite(Some(&bob_id)).await;
    let code = ada.invite(Some(&bob_id)).await;
    assert_ne!(first, code);
    let mut stranger = site.browser("203.0.113.9");
    assert_eq!(stranger.look(&first).await.status, StatusCode::FORBIDDEN);
    let looked = stranger.look(&code).await.json();
    assert_eq!(looked, json!({"for": "password", "name": "bob"}));
    assert_eq!(ada.members().await.invitations.len(), 1);

    let joined = stranger
        .join(&code, "ignored", "another long password")
        .await;
    assert_eq!(
        joined.status,
        StatusCode::NO_CONTENT,
        "{}",
        joined.message()
    );
    assert_eq!(stranger.me().await.unwrap().name, "bob");
    // The browser that had a session is signed out, and the old password is gone.
    assert!(bob.me().await.is_none());
    let mut old = site.browser("203.0.113.10");
    assert_eq!(
        old.sign_in("bob", PASSWORD).await.status,
        StatusCode::UNAUTHORIZED
    );
    let new = old.sign_in("bob", "another long password").await;
    assert_eq!(new.status, StatusCode::NO_CONTENT);
    assert_eq!(stranger.look(&code).await.status, StatusCode::FORBIDDEN);
    assert!(ada.members().await.invitations.is_empty());
}

/// Someone who knows the old password signs in again and again while Bob replaces it.
#[tokio::test]
async fn a_stolen_password_does_not_outlive_its_reset() {
    let site = Site::new().await;
    let mut ada = site.owner().await;
    let mut bob = site.member("bob").await;
    let bob_id = id_of(&site, "bob").await;
    let code = ada.invite(Some(&bob_id)).await;

    let (stop, _) = watch::channel(false);
    let thieves = ["203.0.113.61", "203.0.113.62", "203.0.113.63"].map(|address| {
        let (mut thief, stop) = (site.browser(address), stop.subscribe());
        tokio::spawn(async move {
            let mut taken = Vec::new();
            while !*stop.borrow() {
                let answer = thief.sign_in("bob", PASSWORD).await;
                if answer.status.is_success() {
                    taken.push(thief.clone());
                }
            }
            taken
        })
    });
    let joined = bob.join(&code, "", "another long password").await;
    assert_eq!(joined.status, StatusCode::NO_CONTENT);
    stop.send_replace(true);
    for thief in thieves {
        for mut session in thief.await.unwrap() {
            assert!(session.me().await.is_none());
        }
    }
    assert!(bob.me().await.is_some());
}

#[tokio::test]
async fn a_reset_ends_the_sockets_of_the_member() {
    let site = Site::new().await;
    let at = site.listen().await;
    let mut ada = site.owner().await;
    let bob = site.member("bob").await;
    let bob_id = id_of(&site, "bob").await;
    let mut socket = client(at, &bob).await.ok().unwrap();
    let code = ada.invite(Some(&bob_id)).await;
    let mut phone = site.browser("203.0.113.10");
    phone.join(&code, "", "another long password").await;
    assert_eq!(socket.close_code().await, Some(CLOSE_NOT_ALLOWED));
}

#[tokio::test]
async fn links_can_be_cancelled_and_are_few() {
    let site = Site::new().await;
    let mut ada = site.owner().await;
    let code = ada.invite(None).await;
    let waiting = ada.members().await.invitations;
    assert_eq!((waiting.len(), waiting[0].member.clone()), (1, None));
    let path = format!("/api/invitations/{}", waiting[0].id);
    assert_eq!(ada.status("DELETE", &path).await, StatusCode::NO_CONTENT);
    assert_eq!(ada.status("DELETE", &path).await, StatusCode::NOT_FOUND);
    let mut stranger = site.browser("203.0.113.9");
    assert_eq!(stranger.look(&code).await.status, StatusCode::FORBIDDEN);

    for _ in 0..crate::store::MOST_INVITATIONS {
        ada.invite(None).await;
    }
    let more = ada
        .send("POST", "/api/invitations", Some(json!({"member": null})))
        .await;
    assert_eq!(more.status, StatusCode::CONFLICT);
    assert!(more.message().contains("Cancel one"));
    let unknown = json!({"member": "acc_none"});
    let none = ada.send("POST", "/api/invitations", Some(unknown)).await;
    assert_eq!(none.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn links_are_not_guessed() {
    let site = Site::new().await;
    let mut ada = site.owner().await;
    let code = ada.invite(None).await;
    let mut guesser = site.browser("203.0.113.9");
    let mut last = StatusCode::FORBIDDEN;
    for _ in 0..60 {
        last = guesser.look("0000-0000-0000").await.status;
        if last == StatusCode::TOO_MANY_REQUESTS {
            break;
        }
        assert_eq!(last, StatusCode::FORBIDDEN);
    }
    assert_eq!(last, StatusCode::TOO_MANY_REQUESTS);
    // Not even the right code gets through while this address waits.
    assert_eq!(
        guesser.look(&code).await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn disabling_a_member_cuts_everything_at_once() {
    let site = Site::new().await;
    let at = site.listen().await;
    let mut ada = site.owner().await;
    let mut bob = site.member("bob").await;
    let bob_id = id_of(&site, "bob").await;
    let token = site.add(at, &mut bob, "desk").await;
    let mut desk = machine(at, &token, 1).await;
    let mut browser = client(at, &bob).await.ok().unwrap();
    let mut elsewhere = site.browser("203.0.113.10");
    elsewhere.sign_in("bob", PASSWORD).await;
    let reset = ada.invite(Some(&bob_id)).await;
    // The page of Bob waits for his machines while the owner decides.
    let tag = bob.get("/api/machines").await.json()["tag"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut waiting = bob.clone();
    let waits = tokio::spawn(async move {
        waiting
            .status("GET", &format!("/api/machines?known={tag}"))
            .await
    });
    // Let it wait: a request that is read at the very moment of the change may still be answered.
    tokio::time::sleep(Duration::from_millis(300)).await;

    let off = json!({"disabled": true});
    let path = format!("/api/members/{bob_id}");
    let done = ada.send("PUT", &path, Some(off.clone())).await;
    assert_eq!(done.status, StatusCode::NO_CONTENT);
    assert_eq!(desk.close_code().await, Some(CLOSE_DISABLED));
    assert_eq!(browser.close_code().await, Some(CLOSE_NOT_ALLOWED));
    assert_eq!(waits.await.unwrap(), StatusCode::UNAUTHORIZED);
    assert!(bob.me().await.is_none() && elsewhere.me().await.is_none());
    // Twice is the same as once.
    assert_eq!(
        ada.send("PUT", &path, Some(off.clone())).await.status,
        StatusCode::NO_CONTENT
    );

    let refused = bob.sign_in("bob", PASSWORD).await;
    assert!(refused.message().contains("disabled this account"));
    let bearer = format!("Bearer {token}");
    let machine_back = dial(at, "/link/machine", &[("authorization", &bearer)]).await;
    assert_eq!(machine_back.err(), Some(STATUS_DISABLED));
    assert_eq!(client(at, &bob).await.err(), Some(401));
    // The link that gave a new password is gone, and no other can be made.
    let mut stranger = site.browser("203.0.113.9");
    assert_eq!(stranger.look(&reset).await.status, StatusCode::FORBIDDEN);
    let more = ada
        .send("POST", "/api/invitations", Some(json!({"member": bob_id})))
        .await;
    assert_eq!(more.status, StatusCode::CONFLICT);
    let listed = ada.members().await;
    let bob_row = listed.members.iter().find(|m| m.id == bob_id).unwrap();
    assert!(bob_row.disabled && bob_row.machines == 1 && bob_row.last_seen_at.is_some());

    // Enabled again, Bob signs in, and his machine comes back to the same place.
    let on = json!({"disabled": false});
    assert_eq!(
        ada.send("PUT", &path, Some(on)).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        bob.sign_in("bob", PASSWORD).await.status,
        StatusCode::NO_CONTENT
    );
    let _desk = machine(at, &token, 2).await;
    assert!(list(&mut bob, "").await.machines[0].online);
}

#[tokio::test]
async fn deleting_a_member_leaves_nothing_of_them() {
    let site = Site::new().await;
    let at = site.listen().await;
    let mut ada = site.owner().await;
    let mut bob = site.member("bob").await;
    let mut eve = site.member("eve").await;
    let bob_id = id_of(&site, "bob").await;
    let token = site.add(at, &mut bob, "desk").await;
    let mut desk = machine(at, &token, 1).await;
    let mut browser = client(at, &bob).await.ok().unwrap();
    let eves = site.add(at, &mut eve, "tower").await;
    let _tower = machine(at, &eves, 2).await;
    let reset = ada.invite(Some(&bob_id)).await;
    let tag = bob.get("/api/machines").await.json()["tag"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut waiting = bob.clone();
    let waits = tokio::spawn(async move {
        waiting
            .status("GET", &format!("/api/machines?known={tag}"))
            .await
    });
    // Let it wait, as when a member is disabled.
    tokio::time::sleep(Duration::from_millis(300)).await;

    let path = format!("/api/members/{bob_id}");
    assert_eq!(ada.status("DELETE", &path).await, StatusCode::NO_CONTENT);
    assert_eq!(desk.close_code().await, Some(CLOSE_NOT_ALLOWED));
    assert_eq!(browser.close_code().await, Some(CLOSE_NOT_ALLOWED));
    assert_eq!(waits.await.unwrap(), StatusCode::UNAUTHORIZED);
    assert!(bob.me().await.is_none());
    assert_eq!(client(at, &bob).await.err(), Some(401));
    let bearer = format!("Bearer {token}");
    let machine_back = dial(at, "/link/machine", &[("authorization", &bearer)]).await;
    assert_eq!(machine_back.err(), Some(401));
    let refused = bob.sign_in("bob", PASSWORD).await;
    assert_eq!(refused.status, StatusCode::UNAUTHORIZED);
    let mut stranger = site.browser("203.0.113.9");
    assert_eq!(stranger.look(&reset).await.status, StatusCode::FORBIDDEN);
    assert_eq!(ada.status("DELETE", &path).await, StatusCode::NOT_FOUND);

    // Nobody else lost anything.
    let left = ada.members().await;
    let names: Vec<_> = left.members.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["ada", "eve"]);
    assert!(left.invitations.is_empty());
    assert!(list(&mut eve, "").await.machines[0].online);

    // The name is free, and the new account starts with nothing of the old one.
    let code = ada.invite(None).await;
    let joined = stranger.join(&code, "bob", PASSWORD).await;
    assert_eq!(joined.status, StatusCode::NO_CONTENT);
    assert_ne!(id_of(&site, "bob").await, bob_id);
    assert!(list(&mut stranger, "").await.machines.is_empty());
}

#[tokio::test]
async fn a_disabled_member_can_be_deleted() {
    let site = Site::new().await;
    let mut ada = site.owner().await;
    site.member("bob").await;
    let path = format!("/api/members/{}", id_of(&site, "bob").await);
    let off = json!({"disabled": true});
    let disabled = ada.send("PUT", &path, Some(off)).await;
    assert_eq!(disabled.status, StatusCode::NO_CONTENT);
    assert_eq!(ada.status("DELETE", &path).await, StatusCode::NO_CONTENT);
    assert_eq!(ada.members().await.members.len(), 1);
}

#[tokio::test]
async fn the_owner_has_no_link_for_a_new_password() {
    let site = Site::new().await;
    let mut ada = site.owner().await;
    let owner = id_of(&site, "ada").await;
    // The owner uses `reset-owner`, not a link.
    let answer = ada
        .send("POST", "/api/invitations", Some(json!({"member": owner})))
        .await;
    assert_eq!(answer.status, StatusCode::NOT_FOUND);
}
