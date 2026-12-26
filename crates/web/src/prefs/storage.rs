//! `localStorage`, which may be missing, full or blocked. The value is then
//! simply not remembered.
//!
//! The pages of a Connect server, and those of the Android app, show several machines on one origin. Drafts and layouts belong
//! to the machine on screen, so their keys then carry its name: see [`use_scope`].

use leptos::prelude::window;
use serde::{Serialize, de::DeserializeOwned};
use std::cell::RefCell;

/// What a person chose for this browser, whatever the machine.
const SHARED: [&str; 2] = [super::KEY, crate::welcome::DONE];
/// Before the name of a machine in a key.
const MACHINE: &str = "machine/";

thread_local! {
    static SCOPE: RefCell<String> = RefCell::default();
}

/// From now on, what is not shared is kept for this machine alone.
pub fn use_scope(machine: &str) {
    SCOPE.set(prefix_of(machine));
}

fn prefix_of(machine: &str) -> String {
    format!("{MACHINE}{machine}/")
}

fn scoped(scope: &str, key: &str) -> String {
    if SHARED.contains(&key) {
        key.to_owned()
    } else {
        format!("{scope}{key}")
    }
}

fn own(key: &str) -> String {
    SCOPE.with_borrow(|scope| scoped(scope, key))
}

fn store() -> Option<web_sys::Storage> {
    window().local_storage().ok().flatten()
}

pub fn get(key: &str) -> Option<String> {
    store()?.get_item(&own(key)).ok().flatten()
}

pub fn get_json<T: DeserializeOwned>(key: &str) -> Option<T> {
    serde_json::from_str(&get(key)?).ok()
}

/// Whether it was kept, for the few values whose loss is worth telling.
pub fn set(key: &str, value: &impl Serialize) -> bool {
    match (store(), serde_json::to_string(value)) {
        (Some(store), Ok(text)) => store.set_item(&own(key), &text).is_ok(),
        _ => false,
    }
}

pub fn remove(key: &str) {
    if let Some(store) = store() {
        let _ = store.remove_item(&own(key));
    }
}

/// The stored keys that start with `prefix`.
pub fn keys(prefix: &str) -> Vec<String> {
    let prefix = own(prefix);
    let scope = SCOPE.with_borrow(String::len);
    raw_keys()
        .filter(|key| key.starts_with(&prefix))
        .map(|key| key[scope..].to_owned())
        .collect()
}

/// Forgets what was kept for each machine.
pub fn forget_machines() {
    remove_raw(|key| key.starts_with(MACHINE));
}

/// Forgets what was kept for machines that are no longer here, and what belongs to none.
pub fn keep_machines<'a>(machines: impl Iterator<Item = &'a str>) {
    let kept: Vec<String> = machines.map(prefix_of).collect();
    remove_raw(|key| !belongs(key, &kept));
}

fn belongs(key: &str, scopes: &[String]) -> bool {
    SHARED.contains(&key) || scopes.iter().any(|scope| key.starts_with(scope))
}

fn remove_raw(is_gone: impl Fn(&str) -> bool) {
    let gone: Vec<String> = raw_keys().filter(|key| is_gone(key)).collect();
    if let Some(store) = store() {
        for key in gone {
            let _ = store.remove_item(&key);
        }
    }
}

fn raw_keys() -> impl Iterator<Item = String> {
    let store = store();
    let count = store.as_ref().and_then(|store| store.length().ok());
    (0..count.unwrap_or(0)).filter_map(move |at| store.as_ref()?.key(at).ok().flatten())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_keeps_its_own_drafts_and_shares_the_look() {
        let desk = prefix_of("ab");
        assert_eq!(
            scoped(&desk, "rustycrew.draft.t1"),
            "machine/ab/rustycrew.draft.t1"
        );
        assert_ne!(scoped(&desk, "x"), scoped(&prefix_of("abc"), "x"));
        for key in SHARED {
            assert_eq!(scoped(&desk, key), key);
        }
        assert_eq!(scoped("", "x"), "x");
    }

    #[test]
    fn a_forgotten_machine_leaves_nothing() {
        let kept = [prefix_of("ab"), prefix_of("cd")];
        assert!(belongs("machine/ab/rustycrew.draft.t1", &kept));
        assert!(belongs("machine/cd/x", &kept));
        assert!(SHARED.iter().all(|key| belongs(key, &kept)));
        for gone in ["machine/abc/x", "machine/ef/x", "rustycrew.draft.t1", ""] {
            assert!(!belongs(gone, &kept), "{gone}");
        }
        assert!(!belongs("machine/ab/x", &[]));
    }
}
