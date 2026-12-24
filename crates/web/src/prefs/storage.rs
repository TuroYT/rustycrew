//! `localStorage`, which may be missing, full or blocked. Failures are silent: the value
//! is then simply not remembered.

use leptos::prelude::window;
use serde::{Serialize, de::DeserializeOwned};

fn store() -> Option<web_sys::Storage> {
    window().local_storage().ok().flatten()
}

pub fn get(key: &str) -> Option<String> {
    store()?.get_item(key).ok().flatten()
}

pub fn get_json<T: DeserializeOwned>(key: &str) -> Option<T> {
    serde_json::from_str(&get(key)?).ok()
}

pub fn set(key: &str, value: &impl Serialize) {
    if let (Some(store), Ok(text)) = (store(), serde_json::to_string(value)) {
        let _ = store.set_item(key, &text);
    }
}

pub fn remove(key: &str) {
    if let Some(store) = store() {
        let _ = store.remove_item(key);
    }
}

/// The stored keys that start with `prefix`.
pub fn keys(prefix: &str) -> Vec<String> {
    let Some(store) = store() else {
        return Vec::new();
    };
    (0..store.length().unwrap_or(0))
        .filter_map(|at| store.key(at).ok().flatten())
        .filter(|key| key.starts_with(prefix))
        .collect()
}
