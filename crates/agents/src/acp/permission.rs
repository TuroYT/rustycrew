//! Answering an agent's permission requests.
//!
//! Agents ask with a list of options. Each has a kind, and only the kind says what the
//! option does: names are the agent's own words and may be in any language.

use crate::acp::workspace::Root;
use rustycrew_proto::*;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OptionKind {
    AllowOnce,
    AllowAlways,
    RejectOnce,
    RejectAlways,
}

/// An option the agent offers. Options of kinds that are not known are not offered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Offer {
    id: String,
    kind: OptionKind,
}

pub(super) fn offers(options: &Value) -> Vec<Offer> {
    options
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|option| {
            let kind = match option["kind"].as_str()? {
                "allow_once" => OptionKind::AllowOnce,
                "allow_always" => OptionKind::AllowAlways,
                "reject_once" => OptionKind::RejectOnce,
                "reject_always" => OptionKind::RejectAlways,
                _ => return None,
            };
            let id = option["optionId"].as_str().filter(|id| !id.is_empty())?;
            Some(Offer {
                id: id.to_owned(),
                kind,
            })
        })
        .collect()
}

/// The user could stop asking for similar actions.
pub(super) fn can_allow_session(offers: &[Offer]) -> bool {
    offers
        .iter()
        .any(|offer| offer.kind == OptionKind::AllowAlways)
}

/// The answer to send for what the user decided. Anything but a clear yes declines.
/// An agent that offers nothing to decline with is told the request was cancelled.
pub(super) fn answer(offers: &[Offer], decision: &RequestAnswer) -> Value {
    let first = |kinds: [OptionKind; 2]| {
        kinds
            .into_iter()
            .find_map(|kind| offers.iter().find(|offer| offer.kind == kind))
    };
    let chosen = match decision {
        RequestAnswer::Allow {
            scope: AllowScope::Once,
        }
        | RequestAnswer::ApprovePlan { .. } => {
            first([OptionKind::AllowOnce, OptionKind::AllowAlways])
        }
        RequestAnswer::Allow { .. } => first([OptionKind::AllowAlways, OptionKind::AllowOnce]),
        _ => first([OptionKind::RejectOnce, OptionKind::RejectAlways]),
    };
    chosen.map_or_else(cancelled, selected)
}

/// The answer that approves by itself: one time only, never a lasting grant.
pub(super) fn approve_once(offers: &[Offer]) -> Option<Value> {
    let once = offers
        .iter()
        .find(|offer| offer.kind == OptionKind::AllowOnce)?;
    Some(selected(once))
}

pub(super) fn cancelled() -> Value {
    json!({ "outcome": { "outcome": "cancelled" } })
}

fn selected(offer: &Offer) -> Value {
    json!({ "outcome": { "outcome": "selected", "optionId": offer.id } })
}

/// Whether the mode lets the request through without asking. `kind` is the call's
/// kind as the agent wrote it, `paths` the files it touches.
pub(super) fn is_pre_approved(
    mode: PermissionMode,
    kind: &str,
    paths: &[String],
    root: &Root,
) -> bool {
    // Leaving a planning mode is the user's call, whatever the mode.
    if kind == "switch_mode" {
        return false;
    }
    match mode {
        PermissionMode::FullAccess => true,
        // Reading and changing files inside the folder; everything else asks.
        PermissionMode::AcceptEdits => {
            matches!(kind, "edit" | "delete" | "move" | "read" | "search")
                && !paths.is_empty()
                && paths.iter().all(|path| root.contains(path))
        }
        // The agent has no reviewer of its own to trust: Auto asks like Supervised.
        PermissionMode::Supervised | PermissionMode::Auto => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn list() -> Value {
        json!([
            { "optionId": "a", "name": "Reject everything", "kind": "allow_once" },
            { "optionId": "b", "name": "Allow", "kind": "reject_once" },
            { "optionId": "c", "name": "Whatever", "kind": "allow_always" },
            { "optionId": "d", "name": "Never", "kind": "reject_always" },
            { "optionId": "e", "name": "Extra", "kind": "something_new" },
            { "optionId": "", "kind": "allow_once" },
            { "name": "no id", "kind": "allow_once" },
            { "optionId": "g" },
        ])
    }

    fn id_of(answer: &Value) -> &str {
        answer["outcome"]["optionId"].as_str().unwrap_or("-")
    }

    #[test]
    fn options_are_chosen_by_kind_not_by_name() {
        let offers = offers(&list());
        assert_eq!(
            offers.len(),
            4,
            "unknown kinds and broken entries are not offered"
        );
        assert!(can_allow_session(&offers));
        let ask = |decision| id_of(&answer(&offers, &decision)).to_owned();
        assert_eq!(
            ask(RequestAnswer::Allow {
                scope: AllowScope::Once
            }),
            "a"
        );
        assert_eq!(
            ask(RequestAnswer::Allow {
                scope: AllowScope::Session
            }),
            "c"
        );
        assert_eq!(
            ask(RequestAnswer::ApprovePlan {
                mode: PermissionMode::Supervised
            }),
            "a"
        );
        assert_eq!(ask(RequestAnswer::Deny { feedback: None }), "b");
        assert_eq!(
            ask(RequestAnswer::RejectPlan {
                feedback: "no".into()
            }),
            "b"
        );
        assert_eq!(id_of(&approve_once(&offers).unwrap()), "a");
    }

    #[test]
    fn missing_kinds_fall_back_but_never_approve_by_accident() {
        let only = |kind: &str| offers(&json!([{ "optionId": "x", "kind": kind }]));
        let allow = RequestAnswer::Allow {
            scope: AllowScope::Once,
        };
        let deny = RequestAnswer::Deny { feedback: None };

        let always = only("allow_always");
        assert_eq!(id_of(&answer(&always, &allow)), "x", "the user said yes");
        assert!(
            approve_once(&always).is_none(),
            "but a mode cannot grant for good"
        );
        assert_eq!(
            answer(&always, &deny),
            cancelled(),
            "nothing to decline with"
        );

        let reject = only("reject_always");
        assert_eq!(id_of(&answer(&reject, &deny)), "x");
        assert_eq!(
            answer(&reject, &allow),
            cancelled(),
            "there is no way to allow"
        );
        assert!(!can_allow_session(&reject));

        assert_eq!(answer(&[], &allow), cancelled());
        assert!(approve_once(&[]).is_none());
        let answers = RequestAnswer::Answers {
            answers: Default::default(),
        };
        assert_eq!(
            answer(&only("allow_once"), &answers),
            cancelled(),
            "not a yes"
        );
    }

    #[test]
    fn modes_decide_what_goes_through() {
        let dir = tempfile::tempdir().unwrap();
        let root = Root::new(dir.path());
        let inside = vec![dir.path().join("a.rs").to_string_lossy().into_owned()];
        let outside = vec!["/etc/passwd".to_owned()];
        let mixed = vec![inside[0].clone(), "/etc/passwd".to_owned()];
        let check = |mode, kind: &str, paths: &[String]| is_pre_approved(mode, kind, paths, &root);
        use PermissionMode::*;

        for kind in ["edit", "delete", "move", "read", "search"] {
            assert!(check(AcceptEdits, kind, &inside), "{kind}");
            assert!(!check(AcceptEdits, kind, &outside), "{kind}");
            assert!(!check(AcceptEdits, kind, &mixed), "{kind}");
            assert!(!check(AcceptEdits, kind, &[]), "no path, no proof: {kind}");
        }
        for kind in ["execute", "fetch", "think", "other", "switch_mode", "new"] {
            assert!(!check(AcceptEdits, kind, &inside), "{kind}");
        }
        assert!(check(FullAccess, "execute", &outside));
        assert!(check(FullAccess, "other", &[]));
        assert!(
            !check(FullAccess, "switch_mode", &inside),
            "plans are approved by people"
        );
        for mode in [Supervised, Auto] {
            assert!(!check(mode, "edit", &inside));
            assert!(!check(mode, "read", &inside));
        }
    }

    #[test]
    fn dotdot_and_links_do_not_get_edits_out_of_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = Root::new(dir.path());
        let sneaky = vec![format!("{}/../elsewhere.txt", dir.path().display())];
        assert!(!is_pre_approved(
            PermissionMode::AcceptEdits,
            "edit",
            &sneaky,
            &root
        ));
        let relative = vec!["../x".to_owned()];
        assert!(!is_pre_approved(
            PermissionMode::AcceptEdits,
            "edit",
            &relative,
            &root
        ));
        let root = Root::new(Path::new("/nonexistent-folder-for-test"));
        assert!(!is_pre_approved(
            PermissionMode::AcceptEdits,
            "edit",
            &["/etc/x".to_owned()],
            &root
        ));
    }
}
