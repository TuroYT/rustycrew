//! Everything that belongs to a page and is a target of its own: frames of other sites, and what
//! outlives a page, such as service workers. And the word that each of its requests waits for,
//! where the server wants to have one.
//!
//! A new target stops before it runs. Whoever gets `Target.attachedToTarget` calls [`follow`]
//! and [`guard`] as needed, then [`resume`]. `Fetch.requestPaused` is answered with [`allow`] or
//! [`refuse`]. The requests of a new frame and of the workers of a page are told by that page.

use crate::cdp::Cdp;
use serde_json::{Value, json};

/// Kinds of targets that belong to no single page.
const SHARED: [&str; 3] = ["page", "shared_worker", "service_worker"];

fn attach(cdp: &Cdp, session: Option<&str>, filter: Vec<Value>) {
    cdp.tell(
        session,
        "Target.setAutoAttach",
        json!({
            "autoAttach": true,
            "waitForDebuggerOnStart": true,
            "flatten": true,
            "filter": filter,
        }),
    );
}

/// Attaches to pages that others open, and to workers that pages share.
pub fn follow_all(cdp: &Cdp) {
    let mut filter: Vec<Value> = SHARED.iter().map(|kind| json!({ "type": kind })).collect();
    filter.push(json!({ "exclude": true }));
    attach(cdp, None, filter);
}

/// Attaches to the frames, the workers and the worklets of a page, or of another one of them.
/// None of its own kinds may be left out: they stop as well, and nobody would let them go on.
pub fn follow(cdp: &Cdp, session: &str) {
    cdp.tell(Some(session), "Network.enable", json!({}));
    let others = SHARED.iter().chain(&["tab", "browser"]);
    let mut filter: Vec<Value> = others
        .map(|kind| json!({ "type": kind, "exclude": true }))
        .collect();
    filter.push(json!({}));
    attach(cdp, Some(session), filter);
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
