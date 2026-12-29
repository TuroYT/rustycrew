//! The menu bar. On Linux and Windows it stays hidden until Alt is pressed, to look like the
//! web client.
//!
//! No item takes a key for itself: a menu gets its keys before the page, and would steal
//! the shortcuts of the web client and the terminal. `page.js` handles them instead.

use crate::message::Zoom;
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use rustycrew_i18n::{Lang, Text, t, text};
use std::sync::Arc;
use tao::window::Window;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Settings,
    Close,
    Reload,
    #[cfg(debug_assertions)]
    Inspect,
    Zoom(Zoom),
    Fullscreen,
    Minimize,
    OpenLogs,
}

/// Every item of our own, with the keys to show next to it. Not on macOS, which would take
/// them from the page.
const ITEMS: &[(&str, Command, Text, &str)] = &[
    (
        "settings",
        Command::Settings,
        text!("Settings...", "Réglages…"),
        "Ctrl+,",
    ),
    ("close", Command::Close, text!("Quit", "Quitter"), "Ctrl+Q"),
    (
        "reload",
        Command::Reload,
        text!("Reload", "Recharger"),
        "Ctrl+R",
    ),
    #[cfg(debug_assertions)]
    (
        "inspect",
        Command::Inspect,
        text!("Developer Tools", "Outils de développement"),
        "",
    ),
    (
        "zoom_reset",
        Command::Zoom(Zoom::Reset),
        text!("Actual Size", "Taille réelle"),
        "Ctrl+0",
    ),
    (
        "zoom_in",
        Command::Zoom(Zoom::In),
        text!("Zoom In", "Zoom avant"),
        "Ctrl+=",
    ),
    (
        "zoom_out",
        Command::Zoom(Zoom::Out),
        text!("Zoom Out", "Zoom arrière"),
        "Ctrl+-",
    ),
    (
        "fullscreen",
        Command::Fullscreen,
        text!("Toggle Full Screen", "Plein écran"),
        "F11",
    ),
    (
        "minimize",
        Command::Minimize,
        text!("Minimize", "Réduire"),
        "",
    ),
    (
        "logs",
        Command::OpenLogs,
        text!("Open Logs", "Ouvrir les journaux"),
        "",
    ),
];

pub struct MenuBar {
    menu: Menu,
}

impl MenuBar {
    pub fn new(window: &Window, chosen: impl Fn(Command) + Send + Sync + 'static) -> Self {
        let menu = menu();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let item = ITEMS.iter().find(|(id, ..)| event.id() == *id);
            if let Some((_, command, ..)) = item {
                chosen(*command);
            }
        })));
        let bar = Self { menu };
        bar.attach(window);
        bar
    }

    /// Writes the menus again, in the language of now. The bar is hidden afterwards.
    pub fn rebuild(&mut self, window: &Window) {
        self.detach(window);
        self.menu = menu();
        self.attach(window);
    }

    #[cfg(target_os = "macos")]
    fn detach(&self, _window: &Window) {
        self.menu.remove_for_nsapp();
    }

    #[cfg(target_os = "linux")]
    fn detach(&self, window: &Window) {
        use tao::platform::unix::WindowExtUnix;
        if let Err(error) = self.menu.remove_for_gtk_window(window.gtk_window()) {
            tracing::warn!("the menu bar stays: {error}");
        }
    }

    #[cfg(windows)]
    fn detach(&self, window: &Window) {
        if let Err(error) = crate::windows::detach_menu(&self.menu, window) {
            tracing::warn!("the menu bar stays: {error}");
        }
    }

    #[cfg(target_os = "macos")]
    fn attach(&self, _window: &Window) {
        self.menu.init_for_nsapp();
    }

    #[cfg(target_os = "linux")]
    fn attach(&self, window: &Window) {
        use tao::platform::unix::WindowExtUnix;
        let gtk_window = window.gtk_window();
        if let Err(error) = self
            .menu
            .init_for_gtk_window(gtk_window, window.default_vbox())
        {
            tracing::warn!("no menu bar: {error}");
            return;
        }
        if let Some(bar) = self.menu.clone().gtk_menubar_for_gtk_window(gtk_window) {
            show_keys(&bar);
        }
        let _ = self.menu.hide_for_gtk_window(gtk_window);
    }

    #[cfg(target_os = "linux")]
    pub fn toggle(&self, window: &Window) {
        use tao::platform::unix::WindowExtUnix;
        let window = window.gtk_window();
        let _ = if self.menu.is_visible_on_gtk_window(window) {
            self.menu.hide_for_gtk_window(window)
        } else {
            self.menu.show_for_gtk_window(window)
        };
    }

    #[cfg(target_os = "linux")]
    pub fn hide(&self, window: &Window) {
        use tao::platform::unix::WindowExtUnix;
        let _ = self.menu.hide_for_gtk_window(window.gtk_window());
    }

    #[cfg(windows)]
    fn attach(&self, window: &Window) {
        if let Err(error) = crate::windows::attach_menu(&self.menu, window) {
            tracing::warn!("no menu bar: {error}");
        }
    }

    #[cfg(windows)]
    pub fn toggle(&self, window: &Window) {
        crate::windows::show_menu(&self.menu, window, !self.is_shown(window));
    }

    #[cfg(windows)]
    pub fn hide(&self, window: &Window) {
        crate::windows::show_menu(&self.menu, window, false);
    }

    /// It takes its height from the page.
    #[cfg(windows)]
    pub fn is_shown(&self, window: &Window) -> bool {
        crate::windows::is_menu_shown(&self.menu, window)
    }
}

fn menu() -> Menu {
    build().unwrap_or_else(|error| {
        tracing::warn!("no menu bar: {error}");
        Menu::new()
    })
}

/// The words of an item that the system draws. In English it has its own, so `word` only
/// takes the French ones.
fn word(french: Text) -> Option<&'static str> {
    match rustycrew_i18n::lang() {
        Lang::En => None,
        Lang::Fr => Some(french.fr),
    }
}

fn build() -> muda::Result<Menu> {
    let own = |id: &str| {
        let label = ITEMS
            .iter()
            .find(|(known, ..)| *known == id)
            .map_or(id, |(_, _, label, _)| label.get());
        MenuItem::with_id(id, label, true, keys_to_show(id))
    };
    let line = PredefinedMenuItem::separator;
    let edit = Submenu::with_items(
        t!("Edit", "Édition"),
        true,
        &[
            &PredefinedMenuItem::undo(word(text!("Undo", "Annuler"))),
            &PredefinedMenuItem::redo(word(text!("Redo", "Rétablir"))),
            &line(),
            &PredefinedMenuItem::cut(word(text!("Cu&t", "Co&uper"))),
            &PredefinedMenuItem::copy(word(text!("&Copy", "&Copier"))),
            &PredefinedMenuItem::paste(word(text!("&Paste", "C&oller"))),
            &PredefinedMenuItem::select_all(word(text!("Select &All", "Tout &sélectionner"))),
        ],
    )?;
    let view = Submenu::with_items(t!("View", "Affichage"), true, &[&own("reload")])?;
    #[cfg(debug_assertions)]
    view.append(&own("inspect"))?;
    view.append_items(&[
        &line(),
        &own("zoom_reset"),
        &own("zoom_in"),
        &own("zoom_out"),
        &line(),
        &own("fullscreen"),
    ])?;
    let window = Submenu::with_items(t!("Window", "Fenêtre"), true, &[&own("minimize")])?;
    let help = Submenu::with_items(t!("Help", "Aide"), true, &[&own("logs")])?;
    let menu = Menu::new();
    #[cfg(target_os = "macos")]
    menu.append(&Submenu::with_items(
        rustycrew_proto::PRODUCT,
        true,
        &[
            &PredefinedMenuItem::about(word(text!("&About", "À propos de RustyCrew")), None),
            &line(),
            &own("settings"),
            &line(),
            &PredefinedMenuItem::hide(word(text!("&Hide", "Masquer RustyCrew"))),
            &PredefinedMenuItem::hide_others(word(text!("Hide Others", "Masquer les autres"))),
            &PredefinedMenuItem::show_all(word(text!("Show All", "Tout afficher"))),
            &line(),
            &own("close"),
        ],
    )?)?;
    #[cfg(not(target_os = "macos"))]
    menu.append(&Submenu::with_items(
        t!("File", "Fichier"),
        true,
        &[&own("settings"), &line(), &own("close")],
    )?)?;
    menu.append_items(&[&edit, &view, &window, &help])?;
    Ok(menu)
}

/// Windows writes them next to the item, and only gives them to the menu when asked to for
/// each message, which nobody does here.
#[cfg(windows)]
fn keys_to_show(id: &str) -> Option<muda::accelerator::Accelerator> {
    let (.., keys) = ITEMS.iter().find(|(known, ..)| *known == id)?;
    keys.parse().ok()
}

#[cfg(not(windows))]
fn keys_to_show(_: &str) -> Option<muda::accelerator::Accelerator> {
    None
}

/// Writes the keys next to our own items, without giving them to the menu.
#[cfg(target_os = "linux")]
fn show_keys(bar: &gtk::MenuBar) {
    use gtk::prelude::*;
    let menus = bar.children().into_iter();
    let items = menus
        .filter_map(|title| title.downcast::<gtk::MenuItem>().ok()?.submenu())
        .filter_map(|menu| menu.downcast::<gtk::Menu>().ok())
        .flat_map(|menu| menu.children());
    for label in items.filter_map(|item| find_label(&item)) {
        let text = label.text();
        let keys = ITEMS
            .iter()
            .find(|(_, _, known, _)| known.get() == text.as_str())
            .map(|(_, _, _, keys)| *keys);
        if let Some(keys) = keys.filter(|keys| !keys.is_empty()) {
            let (key, modifiers) = gtk::accelerator_parse(&gtk_keys(keys));
            label.set_accel(key, modifiers);
        }
    }
}

#[cfg(target_os = "linux")]
fn gtk_keys(keys: &str) -> String {
    let Some(key) = keys.strip_prefix("Ctrl+") else {
        return keys.to_owned();
    };
    let key = match key {
        "," => "comma",
        "=" => "equal",
        "-" => "minus",
        letter => letter,
    };
    format!("<Control>{key}")
}

#[cfg(target_os = "linux")]
fn find_label(widget: &gtk::Widget) -> Option<gtk::AccelLabel> {
    use gtk::prelude::*;
    if let Some(label) = widget.downcast_ref::<gtk::AccelLabel>() {
        return Some(label.clone());
    }
    let container = widget.downcast_ref::<gtk::Container>()?;
    container.children().iter().find_map(find_label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_item_has_keys_that_can_be_shown() {
        for (id, .., keys) in ITEMS {
            let shown = keys.parse::<muda::accelerator::Accelerator>();
            assert_eq!(shown.is_ok(), !keys.is_empty(), "{id}");
        }
    }
}
