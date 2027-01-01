//! `localStorage`, which may be missing, full or blocked. The value is then
//! simply not remembered.
//!
//! The pages of a Connect server, and those of the Android app, show several machines on one origin. Drafts and layouts belong
//! to the machine on screen, so their keys then carry its name: see [`use_scope`].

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

pub fn get(key: &str) -> Option<String> {
    kept::get(&own(key))
}

pub fn get_json<T: DeserializeOwned>(key: &str) -> Option<T> {
    serde_json::from_str(&get(key)?).ok()
}

/// Whether it was kept, for the few values whose loss is worth telling.
pub fn set(key: &str, value: &impl Serialize) -> bool {
    serde_json::to_string(value).is_ok_and(|text| kept::set(&own(key), &text))
}

pub fn remove(key: &str) {
    kept::remove(&own(key));
}

/// The stored keys that start with `prefix`.
pub fn keys(prefix: &str) -> Vec<String> {
    let prefix = own(prefix);
    let scope = SCOPE.with_borrow(String::len);
    let mut keys = kept::keys();
    keys.retain(|key| key.starts_with(&prefix));
    keys.iter().map(|key| key[scope..].to_owned()).collect()
}

/// The same for another machine than the one on screen.
pub fn get_json_of<T: DeserializeOwned>(machine: &str, key: &str) -> Option<T> {
    serde_json::from_str(&kept::get(&key_of(machine, key))?).ok()
}

pub fn set_of(machine: &str, key: &str, value: &impl Serialize) {
    if let Ok(text) = serde_json::to_string(value) {
        kept::set(&key_of(machine, key), &text);
    }
}

pub fn remove_of(machine: &str, key: &str) {
    kept::remove(&key_of(machine, key));
}

/// Forgets `key` for every machine but these.
pub fn remove_elsewhere(key: &str, machines: &[String]) {
    let kept: Vec<String> = machines
        .iter()
        .map(|machine| key_of(machine, key))
        .collect();
    remove_raw(|stored| is_left_over(stored, key, &kept));
}

fn key_of(machine: &str, key: &str) -> String {
    prefix_of(machine) + key
}

fn is_left_over(stored: &str, key: &str, kept: &[String]) -> bool {
    let is_it = stored
        .strip_prefix(MACHINE)
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(_, name)| name == key);
    is_it && !kept.iter().any(|kept| kept == stored)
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
    for key in kept::keys().iter().filter(|key| is_gone(key)) {
        kept::remove(key);
    }
}

#[cfg(not(feature = "demo"))]
mod kept {
    fn store() -> Option<web_sys::Storage> {
        leptos::prelude::window().local_storage().ok().flatten()
    }

    pub fn get(key: &str) -> Option<String> {
        store()?.get_item(key).ok().flatten()
    }

    pub fn set(key: &str, text: &str) -> bool {
        store().is_some_and(|store| store.set_item(key, text).is_ok())
    }

    pub fn remove(key: &str) {
        if let Some(store) = store() {
            let _ = store.remove_item(key);
        }
    }

    pub fn keys() -> Vec<String> {
        let store = store();
        let count = store.as_ref().and_then(|store| store.length().ok());
        (0..count.unwrap_or(0))
            .filter_map(|at| store.as_ref()?.key(at).ok().flatten())
            .collect()
    }
}

/// The client of the site forgets everything with the page: each visit starts the same, and
/// a RustyCrew served from the same address would not find settings of the demo.
#[cfg(feature = "demo")]
mod kept {
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    thread_local! {
        static KEPT: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
    }

    pub fn get(key: &str) -> Option<String> {
        KEPT.with_borrow(|kept| kept.get(key).cloned())
    }

    pub fn set(key: &str, text: &str) -> bool {
        KEPT.with_borrow_mut(|kept| kept.insert(key.to_owned(), text.to_owned()));
        true
    }

    pub fn remove(key: &str) {
        KEPT.with_borrow_mut(|kept| kept.remove(key));
    }

    pub fn keys() -> Vec<String> {
        KEPT.with_borrow(|kept| kept.keys().cloned().collect())
    }

    #[test]
    fn what_is_kept_is_found_again() {
        assert!(super::set("a.one", &1));
        assert!(super::set("b", &"two"));
        assert_eq!(super::get_json::<u8>("a.one"), Some(1));
        assert_eq!(super::keys("a."), ["a.one"]);
        super::remove("a.one");
        assert_eq!(super::get("a.one"), None);
        assert_eq!(super::get("b").as_deref(), Some("\"two\""));
    }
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
    fn one_key_is_forgotten_for_the_machines_that_left() {
        let kept = [key_of("ab", "threads")];
        assert!(is_left_over("machine/cd/threads", "threads", &kept));
        assert!(is_left_over("machine/ab/threads", "threads", &[]));
        for stays in [
            "machine/ab/threads",
            "machine/cd/threads.x",
            "machine/cd/x",
            "machine/threads",
            "threads",
            "",
        ] {
            assert!(!is_left_over(stays, "threads", &kept), "{stays}");
        }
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
