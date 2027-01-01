//! The mouse, fingers and the menu.

use super::{View, held_keys};
use crate::panel::Surface;
use crate::panel::terminal::keys::{Key, Pointer, mouse};
use crate::panel::terminal::paths::Link;
use crate::panel::terminal::selection::Unit;
use crate::thread::markdown::links::FileRef;
use crate::ui::MenuEntry;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::ThreadId;
use rustycrew_proto::rpc::FilesResolve;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::JsFuture;
use web_sys::{MouseEvent, PointerEvent, WheelEvent};

/// What the finger or the mouse button is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drag {
    /// Extends the selection.
    Select,
    /// The program follows the mouse, and was last told about this cell.
    Report(u8, (u16, u16)),
    /// A finger scrolls: where it was, and whether it moved.
    Finger { y: f64, moved: bool },
}

impl View {
    /// The cell under the pointer, the closest gap between cells, and whether the
    /// pointer is above or below the view.
    pub(super) fn locate(self, event: &MouseEvent) -> Option<Spot> {
        let bounds = self.canvas.try_get_untracked()??.get_bounding_client_rect();
        let x = f64::from(event.client_x()) - bounds.left();
        let y = f64::from(event.client_y()) - bounds.top();
        self.with(|live| {
            let cell = live.painter.as_ref()?.cell();
            Some(spot((x, y), cell, live.emulator.size()))
        })?
    }

    /// Tells the program about the mouse, if it wants to know.
    pub(super) fn report(self, pointer: Pointer, spot: Spot, event: &MouseEvent) -> bool {
        // Shift keeps the mouse for selecting, as in other terminals.
        if event.shift_key() {
            return false;
        }
        let bytes = self.with(|live| {
            let screen = live.emulator.screen();
            let mode = screen.mouse_protocol_mode();
            let encoding = screen.mouse_protocol_encoding();
            mouse(
                pointer,
                (spot.col, spot.row),
                &held_keys(event),
                mode,
                encoding,
            )
        });
        let Some(Some(bytes)) = bytes else {
            return false;
        };
        self.send(&bytes);
        true
    }

    /// The thread on screen and its folder, for a device that may see files.
    fn workspace(self) -> Option<(ThreadId, String)> {
        let app = self.app;
        untrack(|| app.current_thread().filter(|_| app.shell.full_access()))
            .map(|thread| (thread.id, thread.workspace.path))
    }

    /// The address or the file under the pointer.
    fn link(self, spot: Spot) -> Option<Link> {
        let workspace = self.workspace();
        let root = workspace.as_ref().map(|(_, root)| root.as_str());
        self.with(|live| live.emulator.link_at(spot.row, spot.col, root))
            .flatten()
    }

    /// Opens a file in the Files tab, once the server said where it is: the shell may have
    /// gone into a folder, or printed a file that is gone.
    fn open_file(self, file: FileRef) {
        let Some((thread_id, _)) = self.workspace() else {
            return;
        };
        let app = self.app;
        let reply = app.net.call(FilesResolve {
            thread_id: thread_id.clone(),
            paths: vec![file.path.clone()],
        });
        spawn_local(async move {
            let found = match reply.await {
                Ok(found) => found.into_iter().next().flatten(),
                Err(error) => return app.ui.toasts.error(error.message),
            };
            // Another thread may be on screen by now.
            if untrack(|| app.current_thread()).is_none_or(|thread| thread.id != thread_id) {
                return;
            }
            match found {
                Some(path) => crate::panel::open(
                    app,
                    Surface::File {
                        path,
                        line: file.line,
                    },
                ),
                None => {
                    let path = file.path;
                    app.ui.toasts.error(tf!(
                        "{path} is not in the folder of this thread.",
                        "{path} n’est pas dans le dossier de ce fil."
                    ));
                }
            }
        });
    }

    fn follow(self, link: Link) {
        match link {
            Link::Url(url) => crate::panel::browser::open_link(self.app, &url),
            Link::File(file) => self.open_file(file),
        }
    }

    pub(super) fn mouse_down(self, event: &MouseEvent) {
        // Keeps the focus in the hidden field.
        event.prevent_default();
        self.focus();
        let Some(spot) = self.locate(event) else {
            return;
        };
        let button = u8::try_from(event.button()).unwrap_or(0);
        let opens = if self.app.commands.is_mac() {
            event.meta_key()
        } else {
            event.ctrl_key()
        };
        if opens
            && button == 0
            && let Some(link) = self.link(spot)
        {
            return self.follow(link);
        }
        if button <= 2 && self.report(Pointer::Press(button), spot, event) {
            let drag = Drag::Report(button, (spot.col, spot.row));
            self.with(|live| live.drag = Some(drag));
            return;
        }
        if button != 0 {
            return;
        }
        self.with(|live| {
            let line = live.emulator.line_at(spot.row);
            if event.shift_key() && live.emulator.selection.is_some() {
                live.emulator.extend_selection(line, spot.col, spot.gap);
            } else {
                let unit = Unit::of_clicks(event.detail());
                live.emulator.select(unit, line, spot.col, spot.gap);
            }
            live.drag = Some(Drag::Select);
        });
        self.repaint();
    }

    pub(super) fn mouse_move(self, event: &MouseEvent) {
        let Some(spot) = self.locate(event) else {
            return;
        };
        let cell = (spot.col, spot.row);
        match self.with(|live| live.drag).flatten() {
            Some(Drag::Select) => {
                self.with(|live| {
                    live.emulator.scroll(spot.beyond);
                    let line = live.emulator.line_at(spot.row);
                    live.emulator.extend_selection(line, spot.col, spot.gap);
                });
                self.repaint();
            }
            Some(Drag::Report(button, last)) if last != cell => {
                self.report(Pointer::Move(Some(button)), spot, event);
                self.with(|live| live.drag = Some(Drag::Report(button, cell)));
            }
            Some(_) => {}
            None => {
                self.report(Pointer::Move(None), spot, event);
            }
        }
    }

    pub(super) fn mouse_up(self, event: &MouseEvent) {
        let drag = self.with(|live| live.drag.take()).flatten();
        if let (Some(Drag::Report(button, _)), Some(spot)) = (drag, self.locate(event)) {
            self.report(Pointer::Release(button), spot, event);
        }
    }

    /// Whole lines moved since the last ones, from a distance in CSS pixels.
    pub(super) fn lines(self, distance: f64) -> isize {
        self.with(|live| {
            let height = live
                .painter
                .as_ref()
                .map_or(16.0, |painter| painter.cell().1);
            let (lines, rest) = whole_lines(live.scrolled + distance, height);
            live.scrolled = rest;
            lines
        })
        .unwrap_or(0)
    }

    /// Scrolls the history, or a full screen program with the arrow keys.
    pub(super) fn move_by(self, lines: isize) {
        let full_screen = self.with(|live| live.emulator.screen().alternate_screen());
        if full_screen != Some(true) {
            return self.scroll(lines);
        }
        let name = if lines < 0 { "ArrowUp" } else { "ArrowDown" };
        let key = Key {
            name: name.into(),
            ..Key::default()
        };
        for _ in 0..lines.unsigned_abs().min(50) {
            self.press(&key);
        }
    }

    pub(super) fn wheel(self, event: &WheelEvent) {
        if event.ctrl_key() {
            // The browser's zoom.
            return;
        }
        event.prevent_default();
        let height = self
            .with(|live| live.painter.as_ref().map(|painter| painter.cell().1))
            .flatten()
            .unwrap_or(16.0);
        let distance = match event.delta_mode() {
            WheelEvent::DOM_DELTA_LINE => event.delta_y() * height,
            WheelEvent::DOM_DELTA_PAGE => event.delta_y() * height * 20.0,
            _ => event.delta_y(),
        };
        let lines = self.lines(distance);
        if lines == 0 {
            return;
        }
        let pointer = if lines < 0 {
            Pointer::WheelUp
        } else {
            Pointer::WheelDown
        };
        let Some(spot) = self.locate(event) else {
            return;
        };
        let mut reported = false;
        for _ in 0..lines.unsigned_abs().min(50) {
            reported = self.report(pointer, spot, event);
            if !reported {
                break;
            }
        }
        if !reported {
            self.move_by(lines);
        }
    }

    pub(super) fn pointer_down(self, event: &PointerEvent) {
        if let Some(screen) = self.screen.get_untracked() {
            let _ = screen.set_pointer_capture(event.pointer_id());
        }
        if event.pointer_type() == "touch" {
            // Not followed by mouse events then.
            event.prevent_default();
            let y = f64::from(event.client_y());
            self.with(|live| {
                live.scrolled = 0.0;
                live.drag = Some(Drag::Finger { y, moved: false });
            });
        }
    }

    pub(super) fn pointer_move(self, event: &PointerEvent) {
        let Some(Some(Drag::Finger { y, moved })) = self.with(|live| live.drag) else {
            return;
        };
        let at = f64::from(event.client_y());
        let lines = self.lines(y - at);
        let moved = moved || lines != 0;
        self.with(|live| live.drag = Some(Drag::Finger { y: at, moved }));
        if lines != 0 {
            self.move_by(lines);
        }
    }

    pub(super) fn pointer_up(self) {
        if let Some(Some(Drag::Finger { moved, .. })) = self.with(|live| live.drag) {
            self.with(|live| live.drag = None);
            // A tap opens the keyboard of the device.
            if !moved {
                self.focus();
            }
        }
    }

    pub(super) fn context_menu(self, event: &MouseEvent) {
        let followed = self.with(|live| {
            live.emulator.screen().mouse_protocol_mode() != vt100::MouseProtocolMode::None
        });
        if followed == Some(true) && !event.shift_key() {
            event.prevent_default();
            return;
        }
        let keys = |key: &str| {
            let prefix = if self.app.commands.is_mac() {
                "⌘"
            } else {
                t!("Ctrl+Shift+", "Ctrl+Maj+")
            };
            Some(format!("{prefix}{key}"))
        };
        let mut entries: Vec<MenuEntry> = Vec::new();
        match self.locate(event).and_then(|spot| self.link(spot)) {
            Some(Link::Url(url)) => {
                let open = url.clone();
                entries.extend([
                    MenuEntry::item(t!("Open link", "Ouvrir le lien"), move || {
                        crate::panel::browser::open_link(self.app, &open);
                    })
                    .into(),
                    MenuEntry::item(common::COPY_LINK.get(), move || {
                        crate::ui::copy(self.app, url.clone(), common::LINK.get());
                    })
                    .into(),
                    MenuEntry::Separator,
                ]);
            }
            Some(Link::File(file)) => {
                let path = file.path.clone();
                entries.extend([
                    MenuEntry::item(t!("Open file", "Ouvrir le fichier"), move || {
                        self.open_file(file.clone());
                    })
                    .into(),
                    MenuEntry::item(common::COPY_PATH.get(), move || {
                        crate::ui::copy(self.app, path.clone(), common::PATH.get());
                    })
                    .into(),
                    MenuEntry::Separator,
                ]);
            }
            None => {}
        }
        if let Some(text) = self.selected() {
            entries.extend([
                MenuEntry::item(t!("Add to chat", "Ajouter à la discussion"), move || {
                    self.add_to_chat(&text)
                })
                .into(),
                MenuEntry::item(common::COPY.get(), move || self.copy())
                    .shortcut(keys("C"))
                    .into(),
            ]);
        }
        let running = self.info().is_some_and(|info| info.exit_code.is_none());
        entries.extend([
            MenuEntry::item(t!("Paste", "Coller"), move || self.paste_from_menu())
                .shortcut(keys("V"))
                .disabled(!running)
                .into(),
            MenuEntry::item(t!("Select all", "Tout sélectionner"), move || {
                self.select_all()
            })
            .shortcut(keys("A"))
            .into(),
            MenuEntry::item(t!("Jump to latest", "Aller à la fin"), move || {
                self.scroll_to_end()
            })
            .into(),
            MenuEntry::item(t!("Find", "Rechercher"), move || self.open_find())
                .shortcut(keys("F"))
                .into(),
        ]);
        self.app.ui.context_menu(event, entries);
    }

    /// Quotes the selection in the message being written.
    fn add_to_chat(self, text: &str) {
        let title = self.info().map(|info| info.title).unwrap_or_default();
        crate::composer::insert(self.app, &quote(&title, text));
    }

    pub(super) fn paste_from_menu(self) {
        let refused = move || {
            let mac = self.app.commands.is_mac();
            let keys = if mac { "⌘V" } else { "Ctrl+V" };
            let message = tf!(
                "The browser does not let the page read the clipboard. Use {keys} instead.",
                "Le navigateur ne laisse pas la page lire le presse-papiers. Utilisez plutôt {keys}."
            );
            self.app.ui.toasts.error(message);
        };
        let navigator = window().navigator();
        // Missing without HTTPS.
        let known = js_sys::Reflect::get(&navigator, &JsValue::from_str("clipboard"))
            .is_ok_and(|clipboard| !clipboard.is_undefined());
        if !known {
            return refused();
        }
        spawn_local(async move {
            match JsFuture::from(navigator.clipboard().read_text()).await {
                Ok(text) => {
                    self.paste(&text.as_string().unwrap_or_default());
                    self.focus();
                }
                Err(_) => refused(),
            }
        });
    }
}

/// Terminal output as a block of code, under the name of the terminal.
fn quote(title: &str, text: &str) -> String {
    let fence = crate::panel::fence(text);
    // not translated
    format!("From the terminal \"{title}\":\n{fence}\n{text}\n{fence}\n")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    col: u16,
    row: u16,
    /// Cells before the closest gap.
    gap: u16,
    /// Rows above (negative) or below the view.
    beyond: isize,
}

fn spot((x, y): (f64, f64), (width, height): (f64, f64), (cols, rows): (u16, u16)) -> Spot {
    let within = |at: f64, most: u16| at.clamp(0.0, f64::from(most)) as u16;
    let row = (y / height).floor();
    let beyond = if row < 0.0 {
        row
    } else {
        (row - f64::from(rows) + 1.0).max(0.0)
    };
    Spot {
        col: within(x / width, cols.saturating_sub(1)),
        row: within(row, rows.saturating_sub(1)),
        gap: within((x / width).round(), cols),
        beyond: beyond as isize,
    }
}

/// Whole lines in a distance, and what is left of it.
fn whole_lines(distance: f64, height: f64) -> (isize, f64) {
    let lines = (distance / height).trunc();
    (lines as isize, distance - lines * height)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pointer_finds_its_cell() {
        let find = |x, y| spot((x, y), (8.0, 16.0), (80, 24));
        let at = |col, row, gap, beyond| Spot {
            col,
            row,
            gap,
            beyond,
        };
        assert_eq!(find(0.0, 0.0), at(0, 0, 0, 0));
        assert_eq!(find(11.9, 15.9), at(1, 0, 1, 0));
        assert_eq!(find(12.0, 16.0), at(1, 1, 2, 0));
        assert_eq!(find(-5.0, -1.0), at(0, 0, 0, -1));
        assert_eq!(find(9999.0, 24.0 * 16.0), at(79, 23, 80, 1));
    }

    #[test]
    fn output_is_quoted_whatever_it_holds() {
        assert_eq!(
            quote("zsh", "a\nb"),
            "From the terminal \"zsh\":\n```\na\nb\n```\n"
        );
        assert!(quote("x", "```").contains("\n````\n```\n````\n"));
    }

    #[test]
    fn small_steps_add_up_to_lines() {
        assert_eq!(whole_lines(15.0, 16.0), (0, 15.0));
        assert_eq!(whole_lines(16.0, 16.0), (1, 0.0));
        assert_eq!(whole_lines(-40.0, 16.0), (-2, -8.0));
    }
}
