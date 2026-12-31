//! The language of the computer, until the page says which one the user chose.

use rustycrew_i18n::Lang;

/// As the programs of a Unix desktop read it.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn system() -> Lang {
    Lang::from_env(|name| std::env::var(name).ok())
}

/// Programs started from the Dock or the Start menu have no variable for it.
#[cfg(any(windows, target_os = "macos"))]
pub fn system() -> Lang {
    sys_locale::get_locale().map_or(Lang::En, |tag| Lang::from_tag(&tag))
}
