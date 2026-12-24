//! Keys, input methods and pasted text, all received by a hidden field.

use super::{View, held_keys};
use crate::panel::terminal::keys::{Key, encode, paste};
use leptos::prelude::*;
use web_sys::{InputEvent, KeyboardEvent};

impl View {
    /// Something the user typed: the view goes back to the end.
    pub(super) fn type_in(self, bytes: &[u8]) {
        self.with(|live| {
            live.emulator.scroll_to_end();
            live.emulator.selection = None;
        });
        self.send(bytes);
        self.repaint();
    }

    pub(super) fn press(self, key: &Key) -> bool {
        let application = self.with(|live| live.emulator.screen().application_cursor());
        let bytes = encode(key, application.unwrap_or(false));
        if let Some(bytes) = &bytes {
            self.type_in(bytes);
        }
        bytes.is_some()
    }

    /// Characters from the hidden field.
    pub(super) fn typed(self, text: &str) {
        if self.ctrl.get_untracked() {
            self.ctrl.set(false);
            let key = Key {
                name: text.to_owned(),
                ctrl: true,
                ..Key::default()
            };
            if self.press(&key) {
                return;
            }
        }
        self.type_in(&paste(text, false));
    }

    pub(super) fn paste(self, text: &str) {
        let bracketed = self.with(|live| live.emulator.screen().bracketed_paste());
        self.type_in(&paste(text, bracketed.unwrap_or(false)));
    }

    /// Shortcuts of the terminal itself. Others go to the program.
    pub(super) fn own_shortcut(self, event: &KeyboardEvent) -> bool {
        let (ctrl, shift, meta) = (event.ctrl_key(), event.shift_key(), event.meta_key());
        let rows = self.with(|live| live.emulator.size().1).unwrap_or(1);
        let page = isize::from(i16::try_from(rows).unwrap_or(i16::MAX)).max(2) - 1;
        let name = event.key();
        let main = (ctrl && shift && !meta) || (self.app.commands.is_mac() && meta && !ctrl);
        match name.to_lowercase().as_str() {
            "c" if main => self.copy(),
            "a" if main => self.select_all(),
            "f" if main => self.open_find(),
            "pageup" if shift && !ctrl => self.scroll(-page),
            "pagedown" if shift && !ctrl => self.scroll(page),
            "home" if main => self.scroll(isize::MIN),
            "end" if main => self.scroll_to_end(),
            _ => return false,
        }
        true
    }

    /// Shows the find bar, or goes back to its field.
    pub(super) fn open_find(self) {
        self.finding.set(true);
        self.find_asked.update(|times| *times += 1);
    }

    pub(super) fn key_down(self, event: &KeyboardEvent) {
        // 229: an input method is at work, also before it says so.
        if event.is_composing() || event.key_code() == 229 {
            return;
        }
        // The browser pastes, which comes back as an event.
        let paste = event.key().eq_ignore_ascii_case("v") && event.ctrl_key() && event.shift_key();
        if paste {
            return;
        }
        let mut key = Key {
            mac: self.app.commands.is_mac(),
            ..held_keys(event)
        };
        key.name = event.key();
        key.alt_graph = event.get_modifier_state("AltGraph");
        if self.ctrl.get_untracked() && key.name.chars().count() == 1 {
            key.ctrl = true;
            self.ctrl.set(false);
        }
        if self.own_shortcut(event) || self.press(&key) {
            event.prevent_default();
            event.stop_propagation();
        }
    }

    /// Takes what the browser typed in the hidden field.
    pub(super) fn take_typed(self) {
        let Some(field) = self.keyboard.get_untracked() else {
            return;
        };
        let text = field.value();
        if !text.is_empty() {
            field.set_value("");
            self.typed(&text);
        }
    }

    /// Touch keyboards name no key for a deletion, and there is nothing to delete in the
    /// hidden field.
    pub(super) fn before_input(self, event: &InputEvent) {
        if event.input_type() == "deleteContentBackward" && !event.is_composing() {
            event.prevent_default();
            self.type_in(b"\x7f");
        }
    }
}
