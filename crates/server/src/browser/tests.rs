//! What is refused before any browser starts: these tests name one that does not exist. The
//! last one uses the browser of this machine, and is skipped where there is none.

mod real;

use super::{Browser, Refusal, Use};
use crate::{api::harness::World, mcp};
use rustycrew_proto::{rpc::*, *};
use serde_json::{Value, json};
use std::time::Duration;

async fn world() -> World {
    let world = World::new().await;
    world
        .set(|settings| settings.browser.path = "/no/such/browser".into())
        .await;
    world
}

/// The text of the answer, and whether the tool failed.
async fn tool(world: &World, me: &Thread, name: &str, arguments: Value) -> (String, bool) {
    let call = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": name, "arguments": arguments },
    });
    let reply = mcp::handle(world.app.clone(), me.id.clone(), call).await;
    let reply = reply.expect("a call is answered");
    let result = &reply["result"];
    let text = result["content"][0]["text"].as_str().expect("a text");
    (text.to_owned(), result["isError"] == true)
}

async fn refused(world: &World, me: &Thread, name: &str, arguments: Value) -> String {
    let (text, has_failed) = tool(world, me, name, arguments).await;
    assert!(has_failed, "{name}: {text}");
    text
}

async fn offered(world: &World, me: &Thread) -> Vec<String> {
    let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
    let reply = mcp::handle(world.app.clone(), me.id.clone(), list).await;
    let reply = reply.expect("a list");
    let tools = reply["result"]["tools"].as_array().expect("tools");
    let names = tools.iter().map(|tool| tool["name"].as_str());
    names.map(|name| name.unwrap().to_owned()).collect()
}

fn has_pages(tools: &[String]) -> bool {
    tools.iter().any(|name| name.starts_with("preview_"))
}

async fn open(world: &World, me: &Thread, address: Option<&str>) -> BrowserTab {
    let call = BrowserOpen {
        thread_id: me.id.clone(),
        address: address.map(str::to_owned),
    };
    world.app.browser.open(&world.app, call).await.unwrap()
}

#[tokio::test]
async fn settings_and_projects_decide_whether_agents_get_the_browser() {
    let world = world().await;
    let me = world.thread(PermissionMode::FullAccess, None).await;
    assert!(has_pages(&offered(&world, &me).await));

    world.set(|settings| settings.browser.agents = false).await;
    let left = offered(&world, &me).await;
    assert!(!has_pages(&left) && left.contains(&"crew_overview".into()));
    // An agent that already works remembers the tools it was given.
    let said = refused(&world, &me, "preview_status", json!({})).await;
    assert!(said.contains("may not use the browser"), "{said}");

    let mut project = world.project.clone();
    project.agent_browser = Some(AgentBrowser::On);
    world.app.store.project_save(&project).await.unwrap();
    world.set(|settings| settings.agent_tools = false).await;
    let left = offered(&world, &me).await;
    assert!(has_pages(&left) && !left.contains(&"crew_overview".into()));
    let said = refused(&world, &me, "crew_overview", json!({})).await;
    assert!(said.contains("turned off"), "{said}");
}

#[tokio::test]
async fn an_agent_that_plans_looks_and_does_not_touch() {
    let world = world().await;
    let mut me = world.thread(PermissionMode::FullAccess, None).await;
    me.config.plan = true;
    let browser = &world.app.browser;
    assert!(browser.admit(&world.app, &me, Use::Look).await.is_ok());
    let Err(Refusal { why: said, .. }) = browser.admit(&world.app, &me, Use::Act).await else {
        panic!("a plan opens no page")
    };
    assert!(said.contains("planning"), "{said}");
}

#[tokio::test]
async fn an_agent_is_kept_from_files_the_local_network_and_this_server() {
    let world = world().await;
    let me = world.thread(PermissionMode::FullAccess, None).await;
    for address in [
        "file:///etc/passwd",
        "chrome://settings",
        "data:text/html,hi",
        "javascript:alert(1)",
        "view-source:http://example.com",
        "http://192.168.1.1/",
        "http://10.1.2.3:8080/",
        "http://172.16.0.1/",
        "http://169.254.169.254/latest/meta-data",
        "http://[fe80::1]/",
        "http://[fd00::1]/",
        // The same address, written otherwise.
        "http://3232235777/",
        "http://0xc0a80101/",
        "http://[::ffff:192.168.1.1]/",
    ] {
        let said = refused(&world, &me, "preview_open", json!({ "url": address })).await;
        assert!(!said.contains("/no/such/browser"), "{address}: {said}");
        assert!(world.app.browser.list().is_empty(), "{address}");
    }
}

#[tokio::test]
async fn an_agent_may_go_where_the_person_went_in_the_same_tab() {
    let world = world().await;
    let me = world.thread(PermissionMode::FullAccess, None).await;
    let address = "http://192.168.1.7/printer";
    let tab = open(&world, &me, Some(address)).await;
    let browser = &world.app.browser;
    let there = browser.check_address(&world.app, Some(&tab.id), address);
    assert!(there.await.is_ok());
    let elsewhere = browser.check_address(&world.app, None, address);
    assert!(elsewhere.await.is_err());
    let next = browser.check_address(&world.app, Some(&tab.id), "http://192.168.1.8/");
    assert!(next.await.is_err());
}

#[tokio::test]
async fn an_agent_sees_only_the_tabs_of_its_thread() {
    let world = world().await;
    let me = world.thread(PermissionMode::FullAccess, None).await;
    let other = world.thread(PermissionMode::FullAccess, None).await;
    let tab = open(&world, &other, Some("https://example.com/private")).await;
    let (status, has_failed) = tool(&world, &me, "preview_status", json!({})).await;
    assert!(!has_failed && !status.contains("private"), "{status}");
    let named = json!({ "tabId": tab.id });
    let said = refused(&world, &me, "preview_snapshot", named).await;
    assert!(said.contains("no tab"), "{said}");
    let (status, _) = tool(&world, &other, "preview_status", json!({})).await;
    assert!(status.contains("private") && status.contains("untrusted"));

    world.app.browser.close_for(&world.app, &other.id);
    assert!(world.app.browser.list().is_empty());
}

#[tokio::test]
async fn an_agent_waits_while_the_person_has_control() {
    let world = world().await;
    let me = world.thread(PermissionMode::FullAccess, None).await;
    let tab = open(&world, &me, None).await;
    let hold = |held| BrowserHold {
        id: tab.id.clone(),
        held,
    };
    let browser = &world.app.browser;
    browser.hold(&world.app, &hold(true)).unwrap();
    let click = json!({ "x": 1, "y": 1 });
    let said = refused(&world, &me, "preview_click", click.clone()).await;
    assert!(said.contains("taken control"), "{said}");
    let go = json!({ "url": "http://localhost:3000" });
    let said = refused(&world, &me, "preview_navigate", go).await;
    assert!(said.contains("taken control"), "{said}");
    browser.hold(&world.app, &hold(false)).unwrap();
    // Only the browser is missing now.
    let said = refused(&world, &me, "preview_click", click).await;
    assert!(said.contains("/no/such/browser"), "{said}");
}

#[tokio::test]
async fn a_thread_has_a_limited_number_of_tabs() {
    let world = world().await;
    let me = world.thread(PermissionMode::FullAccess, None).await;
    for _ in 0..super::MAX_TABS {
        open(&world, &me, None).await;
    }
    let call = BrowserOpen {
        thread_id: me.id.clone(),
        address: None,
    };
    let error = world.app.browser.open(&world.app, call).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
}

#[tokio::test]
async fn a_browser_that_nobody_uses_stops_and_comes_back() {
    let world = World::with(Browser::stopping_after(Duration::from_secs(1))).await;
    let me = world.thread(PermissionMode::Supervised, None).await;
    let (said, has_failed) = tool(&world, &me, "preview_open", json!({})).await;
    if has_failed {
        let is_wanted = std::env::var_os("RUSTYCREW_BROWSER_TESTS").is_some();
        assert!(!is_wanted, "{said}");
        eprintln!("skipped: {said}");
        return;
    }
    let browser = &world.app.browser;
    assert!(browser.process().await.is_some());
    world
        .eventually("the browser to stop", async || {
            let is_asleep = browser.list()[0].state == BrowserState::Asleep;
            is_asleep && browser.process().await.is_none()
        })
        .await;
    let (said, has_failed) = tool(&world, &me, "preview_snapshot", json!({})).await;
    assert!(!has_failed, "{said}");
    assert!(browser.process().await.is_some());
    browser.shutdown(&world.app).await;
    assert!(browser.process().await.is_none());
}
