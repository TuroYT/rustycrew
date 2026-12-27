//! Open registration, deleting an account, the legal notice and what the owner counts.

use super::link::{client, machine};
use super::*;
use crate::store::MOST_SESSIONS;
use rustycrew_connect_api::link::CLOSE_NOT_ALLOWED;
use rustycrew_connect_api::{Overview, Public};

fn notice() -> Value {
    json!({"publisher": "Example Org", "contact": "admin@example.com", "host": "", "log_days": 30})
}

fn registration(open: bool, max_accounts: u32) -> Value {
    json!({"open": open, "max_accounts": max_accounts})
}

impl Browser {
    async fn sign_up(&mut self, name: &str) -> Answer {
        let form = json!({"name": name, "password": PASSWORD, "browser": "Firefox"});
        self.send("POST", "/api/sign-up", Some(form)).await
    }

    async fn public(&mut self) -> Public {
        serde_json::from_slice(&self.get("/api/public").await.body).unwrap()
    }

    async fn delete_account(&mut self, password: &str) -> Answer {
        let form = json!({"password": password});
        self.send("POST", "/api/account/delete", Some(form)).await
    }

    async fn overview(&mut self) -> Overview {
        serde_json::from_slice(&self.get("/api/overview").await.body).unwrap()
    }

    async fn put(&mut self, path: &str, body: Value) -> Answer {
        self.send("PUT", path, Some(body)).await
    }
}

/// A server where anyone may create an account, and the browser of its owner.
async fn open_server(max_accounts: u32) -> (Site, Browser) {
    let site = Site::new().await;
    let mut ada = site.owner().await;
    let filled = ada.put("/api/legal", notice()).await;
    assert_eq!(filled.status, StatusCode::NO_CONTENT);
    let open = ada.put("/api/registration", registration(true, max_accounts));
    assert_eq!(open.await.status, StatusCode::NO_CONTENT);
    (site, ada)
}

#[tokio::test]
async fn a_server_is_by_invitation_until_the_owner_says_who_runs_it_and_opens_it() {
    let site = Site::new().await;
    let mut stranger = site.browser("203.0.113.9");
    // Not even before there is an owner.
    assert_eq!(stranger.sign_up("eve").await.status, StatusCode::FORBIDDEN);
    let mut ada = site.owner().await;
    assert_eq!(stranger.public().await, Public::default());
    assert_eq!(stranger.sign_up("eve").await.status, StatusCode::FORBIDDEN);

    // A notice that is not complete is kept for the owner and shown to nobody.
    let half = json!({"publisher": "Example Org", "contact": "", "host": "", "log_days": null});
    assert_eq!(
        ada.put("/api/legal", half).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        ada.get("/api/legal").await.json()["publisher"],
        "Example Org"
    );
    assert_eq!(stranger.public().await, Public::default());

    let early = ada.put("/api/registration", registration(true, 100)).await;
    assert_eq!(early.status, StatusCode::BAD_REQUEST);
    assert!(
        early.message().contains("legal notice"),
        "{}",
        early.message()
    );
    assert_eq!(
        ada.put("/api/legal", notice()).await.status,
        StatusCode::NO_CONTENT
    );
    let shown = stranger.public().await;
    assert!(!shown.sign_up);
    assert_eq!(shown.legal.unwrap().publisher, "Example Org");
    let open = ada.put("/api/registration", registration(true, 100)).await;
    assert_eq!(open.status, StatusCode::NO_CONTENT);
    assert!(stranger.public().await.sign_up);

    // The notice cannot be emptied while the door is open.
    let empty = json!({"publisher": " ", "contact": "", "host": "", "log_days": null});
    let refused = ada.put("/api/legal", empty.clone()).await;
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    assert!(stranger.public().await.legal.is_some());
    ada.put("/api/registration", registration(false, 100)).await;
    assert_eq!(
        ada.put("/api/legal", empty).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(stranger.public().await, Public::default());

    for wrong in [registration(false, 0), registration(false, 10_001)] {
        let refused = ada.put("/api/registration", wrong).await;
        assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    }
}

#[tokio::test]
async fn a_stranger_creates_an_account_and_is_a_member_only() {
    let (site, _ada) = open_server(100).await;
    let mut eve = site.browser("203.0.113.9");
    let elsewhere = eve
        .send_from(
            Some("https://evil.example"),
            "POST",
            "/api/sign-up",
            Some(json!({"name": "eve", "password": PASSWORD, "browser": "x"})),
        )
        .await;
    assert_eq!(elsewhere.status, StatusCode::FORBIDDEN);
    assert_eq!(eve.sign_up("eve").await.status, StatusCode::NO_CONTENT);
    assert_eq!(eve.me().await.unwrap().role, Role::Member);
    // Nothing of the others, and nothing of the server.
    for (method, path) in [
        ("GET", "/api/members"),
        ("GET", "/api/overview"),
        ("GET", "/api/registration"),
        ("GET", "/api/legal"),
        ("GET", "/api/settings"),
    ] {
        assert_eq!(
            eve.status(method, path).await,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    for (path, body) in [
        ("/api/registration", registration(true, 5)),
        ("/api/legal", notice()),
    ] {
        assert_eq!(eve.put(path, body).await.status, StatusCode::FORBIDDEN);
    }
    let mut taken = site.browser("203.0.113.10");
    let refused = taken.sign_up("EVE").await;
    assert_eq!(refused.status, StatusCode::CONFLICT);
    assert!(refused.message().contains("taken"));
}

#[tokio::test]
async fn one_address_gets_three_tries_and_cannot_pretend_to_be_another() {
    let (site, _ada) = open_server(100).await;
    let mut eve = site.browser("203.0.113.9");
    // The requests of these tests carry an invented address on the left of the header.
    for name in ["one", "two", "one"] {
        let status = eve.sign_up(name).await.status;
        assert_ne!(status, StatusCode::TOO_MANY_REQUESTS, "{name}");
    }
    assert_eq!(
        eve.sign_up("four").await.status,
        StatusCode::TOO_MANY_REQUESTS
    );
    // Another home is not slowed, and neither is signing in.
    let mut neighbour = site.browser("203.0.113.10");
    assert_eq!(
        neighbour.sign_up("five").await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        eve.sign_in("one", PASSWORD).await.status,
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn thirty_strangers_are_the_most_at_once() {
    let (site, _ada) = open_server(1000).await;
    let addresses: Vec<&'static str> = (1..=31)
        .map(|host| &*format!("198.51.100.{host}").leak())
        .collect();
    let mut statuses = Vec::new();
    for (index, address) in addresses.into_iter().enumerate() {
        let name = format!("person{index}");
        statuses.push(site.browser(address).sign_up(&name).await.status);
    }
    let made = statuses.iter().filter(|s| **s == StatusCode::NO_CONTENT);
    assert_eq!(made.count(), 30);
    assert_eq!(statuses[30], StatusCode::TOO_MANY_REQUESTS);
}

#[tokio::test]
async fn the_number_of_accounts_holds_when_many_come_at_once() {
    // The owner, and room for one more.
    let (site, mut ada) = open_server(2).await;
    let mut comers = Vec::new();
    for index in 1..=8 {
        let address = &*format!("198.51.100.{index}").leak();
        let mut browser = site.browser(address);
        let name = format!("person{index}");
        comers.push(tokio::spawn(async move { browser.sign_up(&name).await }));
    }
    let mut made = 0;
    for comer in comers {
        let answer = comer.await.unwrap();
        if answer.status == StatusCode::NO_CONTENT {
            made += 1;
        } else {
            let status = answer.status;
            let full = status == StatusCode::CONFLICT && answer.message().contains("no room");
            // Or too many passwords wait to be hashed.
            assert!(
                full || status == StatusCode::SERVICE_UNAVAILABLE,
                "{status}"
            );
        }
    }
    assert_eq!(made, 1);
    assert_eq!(ada.overview().await.accounts, 2);
    let late = site.browser("198.51.100.99").sign_up("late").await;
    assert!(late.message().contains("no room"), "{}", late.message());
}

#[tokio::test]
async fn a_member_deletes_the_account_and_all_of_it() {
    let (site, mut ada) = open_server(100).await;
    let at = site.listen().await;
    let mut bob = site.browser("203.0.113.9");
    bob.sign_up("bob").await;
    let token = site.add(at, &mut bob, "desk").await;
    let mut desk = machine(at, &token, 1).await;
    let mut browser = client(at, &bob).await.ok().unwrap();
    let online = ada.overview().await;
    assert_eq!((online.machines, online.online), (1, 1));

    let wrong = bob.delete_account("not the password").await;
    assert_eq!(wrong.status, StatusCode::FORBIDDEN);
    assert!(bob.me().await.is_some());
    let mut session = bob.clone();
    assert_eq!(
        bob.delete_account(PASSWORD).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(desk.close_code().await, Some(CLOSE_NOT_ALLOWED));
    assert_eq!(browser.close_code().await, Some(CLOSE_NOT_ALLOWED));
    assert!(bob.cookies.is_empty() && session.me().await.is_none());
    let after = ada.overview().await;
    assert_eq!((after.accounts, after.machines, after.online), (1, 0, 0));
    assert_eq!(after.active_month, 1);
    // The name is free again.
    let mut again = site.browser("203.0.113.10");
    assert_eq!(again.sign_up("bob").await.status, StatusCode::NO_CONTENT);
    assert!(list(&mut again).await.is_empty());

    let owner = ada.delete_account(PASSWORD).await;
    assert_eq!(owner.status, StatusCode::FORBIDDEN);
    assert!(ada.me().await.is_some());
    let mut nobody = site.browser("203.0.113.11");
    assert_eq!(
        nobody.delete_account(PASSWORD).await.status,
        StatusCode::UNAUTHORIZED
    );
}

async fn list(browser: &mut Browser) -> Vec<Value> {
    browser.get("/api/machines").await.json()["machines"]
        .as_array()
        .unwrap()
        .clone()
}

#[tokio::test]
async fn the_owner_sees_counts_and_the_address_it_is_taken_for() {
    let (site, mut ada) = open_server(100).await;
    let mut bob = site.member("bob").await;
    let counted = ada.overview().await;
    assert_eq!(counted.accounts, 2);
    assert_eq!((counted.active_today, counted.active_month), (2, 2));
    assert_eq!(counted.days.len(), 30);
    assert_eq!(counted.days.last(), Some(&2));
    assert_eq!(counted.your_address, "203.0.113.1");
    assert_eq!(
        bob.status("GET", "/api/overview").await,
        StatusCode::FORBIDDEN
    );
    let mut stranger = site.browser("203.0.113.9");
    assert_eq!(
        stranger.status("GET", "/api/overview").await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn an_account_keeps_few_sessions() {
    let site = Site::new().await;
    let first = site.member("bob").await;
    let mut latest = Vec::new();
    for _ in 0..MOST_SESSIONS {
        let mut browser = site.browser("203.0.113.3");
        // A browser that signed in before is counted on its own.
        browser.cookies = Vec::new();
        assert_eq!(
            browser.sign_in("bob", PASSWORD).await.status,
            StatusCode::NO_CONTENT
        );
        latest.push(browser);
    }
    let sessions = latest.last_mut().unwrap().get("/api/sessions").await;
    assert_eq!(
        sessions.json().as_array().unwrap().len(),
        MOST_SESSIONS as usize
    );
    let mut first = first;
    assert!(first.me().await.is_none(), "the oldest is signed out");
}
