//! Has the page drawn as often as the screen shows a picture.
//!
//! WebKitGTK holds pages near 60 pictures a second: on a screen that shows 144, a page only
//! moves on every second one. The switch exists since WebKitGTK 2.42 and is in no Rust
//! crate, so it is looked up in the library that is loaded: an older one goes on as before.

#![allow(unsafe_code)]

use std::ffi::{CStr, c_char, c_int, c_void};
use webkit2gtk::{Settings, glib::prelude::ObjectType};

const HELD: &CStr = c"PreferPageRenderingUpdatesNear60FPS";

type List = *mut c_void;
type Feature = *mut c_void;

/// The functions of the library that change a feature of the web engine.
struct Features {
    all: unsafe extern "C" fn() -> List,
    find: unsafe extern "C" fn(List, *const c_char) -> Feature,
    enable: unsafe extern "C" fn(*mut webkit2gtk::ffi::WebKitSettings, Feature, c_int),
    release: unsafe extern "C" fn(List),
}

impl Features {
    fn load() -> Option<Self> {
        // SAFETY: each field has the type the function has in WebKitSettings.h and
        // WebKitFeature.h.
        unsafe {
            Some(Self {
                all: find(c"webkit_settings_get_all_features")?,
                find: find(c"webkit_feature_list_find")?,
                enable: find(c"webkit_settings_set_feature_enabled")?,
                release: find(c"webkit_feature_list_unref")?,
            })
        }
    }
}

/// A function of a library this program has loaded.
///
/// # Safety
///
/// `F` is a pointer to a function, of the type that the one named has.
unsafe fn find<F: Copy>(name: &CStr) -> Option<F> {
    const { assert!(size_of::<F>() == size_of::<*mut c_void>()) };
    // SAFETY: the name ends with a zero, and looking it up changes nothing. What is found is
    // an address, as large as `F`, which the caller vouches for.
    unsafe {
        let found = libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr());
        (!found.is_null()).then(|| std::mem::transmute_copy(&found))
    }
}

/// Returns whether the page follows the screen from now on.
pub fn follow_screen(settings: &Settings) -> bool {
    let Some(features) = Features::load() else {
        return false;
    };
    // SAFETY: the settings live as long as the call, the feature as long as its list, and
    // the list is only released once.
    unsafe {
        let all = (features.all)();
        if all.is_null() {
            return false;
        }
        let held = (features.find)(all, HELD.as_ptr());
        if !held.is_null() {
            (features.enable)(settings.as_ptr(), held, 0);
        }
        (features.release)(all);
        !held.is_null()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_library_changes_nothing() {
        // SAFETY: neither is called.
        let (known, unknown) = unsafe {
            (
                find::<unsafe extern "C" fn() -> List>(c"malloc"),
                find::<unsafe extern "C" fn() -> List>(c"webkit_not_there_yet"),
            )
        };
        assert!(known.is_some());
        assert!(unknown.is_none());
    }
}
