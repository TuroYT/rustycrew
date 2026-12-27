//! Everything that belongs to a page and is a target of its own: frames of other sites, and what
//! outlives a page, such as service workers. And the word that each of its requests waits for,
//! where the server wants to have one.
//!
//! A new target stops before it runs. Whoever gets `Target.attachedToTarget` calls [`follow`]
//! and [`guard`] as needed, then [`resume`]. `Fetch.requestPaused` is answered with [`allow`] or
//! [`refuse`]. The requests of a new frame and of the workers of a page are told by that page.

use crate::cdp::Cdp;
use serde_json::{Value, json};

/// The rest is not followed: its own session tells of it.
fn only(kinds: &[&str]) -> Value {
    let mut filter: Vec<Value> = kinds.iter().map(|kind| json!({ "type": kind })).collect();
    filter.push(json!({ "exclude": true }));
    filter.into()
}

fn attach(cdp: &Cdp, session: Option<&str>, kinds: &[&str]) {
    cdp.tell(
        session,
        "Target.setAutoAttach",
        json!({
            "autoAttach": true,
            "waitForDebuggerOnStart": true,
            "flatten": true,
            "filter": only(kinds),
        }),
    );
}

/// Attaches to what belongs to no single page: pages that others open, and shared workers.
pub fn follow_all(cdp: &Cdp) {
    attach(cdp, None, &["page", "shared_worker", "service_worker"]);
}

/// Attaches to the frames inside of a page or of another frame.
pub fn follow(cdp: &Cdp, session: &str) {
    cdp.tell(Some(session), "Network.enable", json!({}));
    attach(cdp, Some(session), &["iframe"]);
}

pub fn guard(cdp: &Cdp, session: &str) {
    let all = json!({ "patterns": [{ "urlPattern": "*" }] });
    cdp.tell(Some(session), "Fetch.enable", all);
}

pub fn resume(cdp: &Cdp, session: &str) {
    cdp.tell(Some(session), "Runtime.runIfWaitingForDebugger", json!({}));
}

pub fn leave(cdp: &Cdp, session: &str) {
    let session = json!({ "sessionId": session });
    cdp.tell(None, "Target.detachFromTarget", session);
}

pub fn allow(cdp: &Cdp, session: &str, request: &str) {
    let request = json!({ "requestId": request });
    cdp.tell(Some(session), "Fetch.continueRequest", request);
}

/// `reason` is one of `Network.ErrorReason`.
pub fn refuse(cdp: &Cdp, session: &str, request: &str, reason: &str) {
    let answer = json!({ "requestId": request, "errorReason": reason });
    cdp.tell(Some(session), "Fetch.failRequest", answer);
}
