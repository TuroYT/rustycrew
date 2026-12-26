//! The menu bar. On Linux and Windows it stays hidden until Alt is pressed, to look like the
//! web client.
//!
//! No item takes a key for itself: a menu gets its keys before the page, and would steal
//! the shortcuts of the web client and the terminal. `page.js` handles them instead.

use crate::message::Zoom;
use muda::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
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
const ITEMS: &[(&str, Command, &str, &str)] = &[
    ("settings", Command::Settings, "Settings...", "Ctrl+,"),
    ("close", Command::Close, "Quit", "Ctrl+Q"),
    ("reload", Command::Reload, "Reload", "Ctrl+R"),
    #[cfg(debug_assertions)]
    ("inspect", Command::Inspect, "Developer Tools", ""),
    (
        "zoom_reset",
        Command::Zoom(Zoom::Reset),
        "Actual Size",
        "Ctrl+0",
    ),
    ("zoom_in", Command::Zoom(Zoom::In), "Zoom In", "Ctrl+="),
    ("zoom_out", Command::Zoom(Zoom::Out), "Zoom Out", "Ctrl+-"),
    (
        "fullscreen",
        Command::Fullscreen,
        "Toggle Full Screen",
        "F11",
    ),
    ("minimize", Command::Minimize, "Minimize", ""),
    ("logs", Command::OpenLogs, "Open Logs", ""),
];

pub struct MenuBar {
    menu: Menu,
}

impl MenuBar {
    pub fn new(window: &Window, chosen: impl Fn(Command) + Send + Sync + 'static) -> Self {
        let menu = build().unwrap_or_else(|error| {
            tracing::warn!("no menu bar: {error}");
            Menu::new()
        });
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

fn build() -> muda::Result<Menu> {
    let own = |id: &str| {
        let label = ITEMS
            .iter()
            .find(|(known, ..)| *known == id)
            .map_or(id, |(_, _, label, _)| label);
        MenuItem::with_id(id, label, true, keys_to_show(id))
    };
    let line = PredefinedMenuItem::separator;
    let edit = Submenu::with_items(
        "Edit",
        true,
        &[
            &PredefinedMenuItem::undo(None),
            &PredefinedMenuItem::redo(None),
            &line(),
            &PredefinedMenuItem::cut(None),
            &PredefinedMenuItem::copy(None),
            &PredefinedMenuItem::paste(None),
            &PredefinedMenuItem::select_all(None),
        ],
    )?;
    let view = Submenu::with_items("View", true, &[&own("reload")])?;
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
    let window = Submenu::with_items("Window", true, &[&own("minimize")])?;
    let help = Submenu::with_items("Help", true, &[&own("logs")])?;
    let menu = Menu::new();
    #[cfg(target_os = "macos")]
    menu.append(&Submenu::with_items(
        rustycrew_proto::PRODUCT,
        true,
        &[
            &PredefinedMenuItem::about(None, None),
            &line(),
            &own("settings"),
            &line(),
            &PredefinedMenuItem::hide(None),
            &PredefinedMenuItem::hide_others(None),
            &PredefinedMenuItem::show_all(None),
            &line(),
            &own("close"),
        ],
    )?)?;
    #[cfg(not(target_os = "macos"))]
    menu.append(&Submenu::with_items(
        "File",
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
            .find(|(_, _, known, _)| *known == text.as_str())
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
