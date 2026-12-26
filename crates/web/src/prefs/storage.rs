//! `localStorage`, which may be missing, full or blocked. The value is then
//! simply not remembered.

use serde::{Serialize, de::DeserializeOwned};

pub fn get(key: &str) -> Option<String> {
    kept::get(key)
}

pub fn get_json<T: DeserializeOwned>(key: &str) -> Option<T> {
    serde_json::from_str(&get(key)?).ok()
}

/// Whether it was kept, for the few values whose loss is worth telling.
pub fn set(key: &str, value: &impl Serialize) -> bool {
    serde_json::to_string(value).is_ok_and(|text| kept::set(key, &text))
}

pub fn remove(key: &str) {
    kept::remove(key);
}

/// The stored keys that start with `prefix`.
pub fn keys(prefix: &str) -> Vec<String> {
    let mut keys = kept::keys();
    keys.retain(|key| key.starts_with(prefix));
    keys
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
        let Some(store) = store() else {
            return Vec::new();
        };
        (0..store.length().unwrap_or(0))
            .filter_map(|at| store.key(at).ok().flatten())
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
