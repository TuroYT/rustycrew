//! What the person does on a page: the mouse, fingers, keys, input methods, the clipboard.

use super::Page;
use super::place::{self, Clicks, Extent};
use crate::clock::now;
use crate::ui::write_clipboard;
use leptos::html;
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{Text, t};
use rustycrew_proto::rpc::{BrowserCopy, BrowserInput};
use rustycrew_proto::{BrowserMove, ErrorCode, HeldKeys, MouseAction, PageInput};
use std::cell::RefCell;
use std::rc::Rc;
use web_sys::{InputEvent, KeyboardEvent, MouseEvent, PointerEvent, WheelEvent};

/// Pixels a finger goes before it scrolls instead of pressing.
const SCROLLS: f64 = 8.0;
/// Pixels of a line and of a page, for wheels that count in them.
const LINE: f64 = 40.0;
const SCREEN: f64 = 800.0;

/// A finger on the page: where it is, and whether it moved.
#[derive(Clone, Copy)]
struct Finger {
    at: (f64, f64),
    moved: bool,
}

#[derive(Default)]
struct Live {
    /// Not sent yet.
    waiting: Vec<PageInput>,
    sending: bool,
    clicks: Clicks,
    finger: Option<Finger>,
}

/// Hands over what happens on the picture of a page. `Copy` for the handlers.
#[derive(Clone, Copy)]
pub struct Hands {
    pub page: Page,
    /// What the picture is drawn in.
    pub picture: NodeRef<html::Div>,
    /// The size of the page in its own pixels.
    pub extent: RwSignal<Extent>,
    live: StoredValue<Rc<RefCell<Live>>, LocalStorage>,
}

impl Hands {
    pub fn new(page: Page, picture: NodeRef<html::Div>, extent: RwSignal<Extent>) -> Self {
        Self {
            page,
            picture,
            extent,
            live: StoredValue::new_local(Rc::default()),
        }
    }

    fn with<T>(self, act: impl FnOnce(&mut Live) -> T) -> Option<T> {
        let live = self.live.try_get_value()?;
        let mut live = live.try_borrow_mut().ok()?;
        Some(act(&mut live))
    }

    /// Where an event is in the page.
    pub fn locate(self, event: &MouseEvent) -> Option<(f64, f64)> {
        let bounds = self
            .picture
            .try_get_untracked()??
            .get_bounding_client_rect();
        let at = (
            f64::from(event.client_x()) - bounds.left(),
            f64::from(event.client_y()) - bounds.top(),
        );
        let picture = (bounds.width(), bounds.height());
        Some(place::in_page(at, picture, self.extent.get_untracked()))
    }

    /// Sends in order: the next ones leave when the server has the previous ones.
    fn send(self, input: PageInput) {
        if self.page.is_taken() || !self.page.app.net.is_live() {
            return;
        }
        self.with(|live| place::queue(&mut live.waiting, input));
        self.flush();
    }

    fn flush(self) {
        let next = self.with(|live| {
            if live.sending || live.waiting.is_empty() {
                return None;
            }
            live.sending = true;
            Some(std::mem::take(&mut live.waiting))
        });
        let (Some(Some(input)), Some(id)) = (next, self.page.id.try_get_value()) else {
            return;
        };
        let app = self.page.app;
        let reply = app.net.call(BrowserInput { id, input });
        spawn_local(async move {
            let reply = reply.await;
            self.with(|live| {
                live.sending = false;
                if reply.is_err() {
                    live.waiting.clear();
                }
            });
            match reply {
                Ok(()) => self.flush(),
                // The agent began to use the page meanwhile, which the panel says by itself.
                Err(error) if error.code == ErrorCode::Conflict => {}
                Err(error) if app.net.is_live() => app.ui.toasts.error(error.message),
                Err(_) => {}
            }
        });
    }

    fn mouse(self, action: MouseAction, at: (f64, f64), event: &MouseEvent, clicks: u8) {
        self.send(PageInput::Mouse {
            action,
            x: at.0,
            y: at.1,
            button: u8::try_from(event.button()).unwrap_or(0),
            buttons: u8::try_from(event.buttons()).unwrap_or(0),
            clicks,
            held: held(event),
        });
    }

    pub fn pointer_down(self, event: &PointerEvent) {
        // Keeps the focus where it is, and touches from being told a second time as a mouse.
        event.prevent_default();
        if let Some(picture) = self.picture.get_untracked() {
            let _ = picture.set_pointer_capture(event.pointer_id());
        }
        let screen = (f64::from(event.client_x()), f64::from(event.client_y()));
        if event.pointer_type() == "touch" {
            self.with(|live| {
                live.finger = Some(Finger {
                    at: screen,
                    moved: false,
                });
            });
            return;
        }
        self.page.focus();
        let button = u8::try_from(event.button()).unwrap_or(0);
        let clicks = self.with(|live| live.clicks.press(screen, now() as f64, button));
        if let Some(at) = self.locate(event) {
            self.mouse(MouseAction::Down, at, event, clicks.unwrap_or(1));
        }
    }

    pub fn pointer_move(self, event: &PointerEvent) {
        let Some(at) = self.locate(event) else {
            return;
        };
        if event.pointer_type() != "touch" {
            return self.mouse(MouseAction::Move, at, event, 0);
        }
        let screen = (f64::from(event.client_x()), f64::from(event.client_y()));
        let Some(Some(finger)) = self.with(|live| live.finger) else {
            return;
        };
        let (dx, dy) = (finger.at.0 - screen.0, finger.at.1 - screen.1);
        if !finger.moved && dx.abs().max(dy.abs()) < SCROLLS {
            return;
        }
        self.with(|live| {
            live.finger = Some(Finger {
                at: screen,
                moved: true,
            });
        });
        let ratio = self.ratio();
        self.send(PageInput::Wheel {
            x: at.0,
            y: at.1,
            dx: dx * ratio,
            dy: dy * ratio,
            held: HeldKeys::default(),
        });
    }

    /// Pixels of the page in one of the picture.
    fn ratio(self) -> f64 {
        let width = self
            .picture
            .get_untracked()
            .map_or(0.0, |picture| f64::from(picture.client_width()));
        if width > 0.0 {
            self.extent.get_untracked().0 / width
        } else {
            1.0
        }
    }

    pub fn pointer_up(self, event: &PointerEvent) {
        let Some(at) = self.locate(event) else {
            return;
        };
        if event.pointer_type() != "touch" {
            let clicks = self.with(|live| live.clicks.count());
            return self.mouse(MouseAction::Up, at, event, clicks.unwrap_or(1));
        }
        let finger = self.with(|live| live.finger.take()).flatten();
        if finger.is_none_or(|finger| finger.moved) {
            return;
        }
        let screen = (f64::from(event.client_x()), f64::from(event.client_y()));
        let clicks = self.with(|live| live.clicks.press(screen, now() as f64, 0));
        let press = |action, buttons| PageInput::Mouse {
            action,
            x: at.0,
            y: at.1,
            button: 0,
            buttons,
            clicks: clicks.unwrap_or(1),
            held: HeldKeys::default(),
        };
        self.send(press(MouseAction::Move, 0));
        self.send(press(MouseAction::Down, 1));
        self.send(press(MouseAction::Up, 0));
    }

    pub fn pointer_gone(self) {
        self.with(|live| live.finger = None);
    }

    pub fn wheel(self, event: &WheelEvent) {
        if event.ctrl_key() {
            // The zoom of the whole window.
            return;
        }
        event.prevent_default();
        let unit = match event.delta_mode() {
            WheelEvent::DOM_DELTA_LINE => LINE,
            WheelEvent::DOM_DELTA_PAGE => SCREEN,
            _ => 1.0,
        };
        if let Some((x, y)) = self.locate(event) {
            self.send(PageInput::Wheel {
                x,
                y,
                dx: event.delta_x() * unit,
                dy: event.delta_y() * unit,
                held: held(event),
            });
        }
    }

    pub fn key_down(self, event: &KeyboardEvent) {
        // 229: an input method is at work, also before it says so.
        if event.is_composing() || event.key_code() == 229 {
            return;
        }
        let stroke = Stroke::of(event);
        if self.page.picking.get_untracked() && stroke.key == "Escape" {
            // Ends the picking, which listens further out.
            return;
        }
        match stroke.means() {
            Means::Nothing => return,
            Means::Go(to) => self.page.go(to),
            Means::Copy { cut } => self.copy(cut),
            Means::Text(text) => self.send(PageInput::Text { text }),
            Means::Key => self.send(PageInput::Key {
                down: true,
                key: event.key(),
                code: event.code(),
                repeat: event.repeat(),
                held: stroke.held,
                number: number(event),
                alt_types: self.page.app.commands.is_mac(),
            }),
        }
        event.prevent_default();
        event.stop_propagation();
    }

    pub fn key_up(self, event: &KeyboardEvent) {
        let stroke = Stroke::of(event);
        if event.is_composing() || event.key_code() == 229 || stroke.means() != Means::Key {
            return;
        }
        self.send(PageInput::Key {
            down: false,
            key: event.key(),
            code: event.code(),
            repeat: false,
            held: stroke.held,
            number: number(event),
            alt_types: false,
        });
    }

    fn press(self, key: &str) {
        for down in [true, false] {
            self.send(PageInput::Key {
                down,
                key: key.into(),
                code: key.into(),
                repeat: false,
                held: HeldKeys::default(),
                number: None,
                alt_types: false,
            });
        }
    }

    /// Touch keyboards name no key for these, and the hidden field has nothing to change.
    pub fn before_input(self, event: &InputEvent) {
        if event.is_composing() {
            return;
        }
        let key = match event.input_type().as_str() {
            "deleteContentBackward" => "Backspace", // not translated
            "deleteContentForward" => "Delete",     // not translated
            "insertLineBreak" | "insertParagraph" => "Enter",
            _ => return,
        };
        event.prevent_default();
        self.press(key);
    }

    /// Shows on the page what an input method has so far.
    pub fn compose(self) {
        if let Some(field) = self.page.keyboard.get_untracked() {
            self.send(PageInput::Compose {
                text: field.value(),
            });
        }
    }

    /// Takes what the browser typed in the hidden field.
    pub fn take_typed(self) {
        let Some(field) = self.page.keyboard.get_untracked() else {
            return;
        };
        let text = field.value();
        if !text.is_empty() {
            field.set_value("");
            self.send(PageInput::Text { text });
        }
    }

    pub fn end_composing(self) {
        let is_empty = self
            .page
            .keyboard
            .get_untracked()
            .is_none_or(|field| field.value().is_empty());
        if is_empty {
            // Given up.
            self.compose();
        } else {
            self.take_typed();
        }
    }

    pub fn paste(self, text: String) {
        if !text.is_empty() {
            self.send(PageInput::Text { text });
        }
    }

    fn copy(self, cut: bool) {
        if self.page.is_taken() {
            return;
        }
        let app = self.page.app;
        let id = self.page.id();
        app.run_then(BrowserCopy { id, cut }, move |text| {
            if text.is_empty() {
                return;
            }
            spawn_local(async move {
                if !write_clipboard(&text).await {
                    app.ui.toasts.error(t!(
                        "The browser refused to copy.",
                        "Le navigateur a refusé la copie."
                    ));
                }
                self.page.focus();
            });
        });
    }
}

/// What the key counts for on this keyboard: only here is its layout known.
fn number(event: &KeyboardEvent) -> Option<u16> {
    u16::try_from(event.key_code()).ok()
}

fn held(event: &MouseEvent) -> HeldKeys {
    HeldKeys {
        alt: event.alt_key(),
        ctrl: event.ctrl_key(),
        meta: event.meta_key(),
        shift: event.shift_key(),
    }
}

/// A key with what is held.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Stroke {
    key: String,
    held: HeldKeys,
    alt_graph: bool,
}

/// What a key does here.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Means {
    /// The browser around us deals with it: it pastes, or waits for the letter of an accent.
    Nothing,
    Go(BrowserMove),
    Copy {
        cut: bool,
    },
    Text(String),
    /// It is for the page.
    Key,
}

impl Stroke {
    fn of(event: &KeyboardEvent) -> Self {
        Self {
            key: event.key(),
            held: HeldKeys {
                alt: event.alt_key(),
                ctrl: event.ctrl_key(),
                meta: event.meta_key(),
                shift: event.shift_key(),
            },
            alt_graph: event.get_modifier_state("AltGraph"),
        }
    }

    fn means(&self) -> Means {
        let HeldKeys {
            alt,
            ctrl,
            meta,
            shift,
        } = self.held;
        let is_letter = self.key.chars().count() == 1;
        // AltGr comes with Ctrl and Alt on Windows.
        if self.alt_graph && is_letter {
            return Means::Text(self.key.clone());
        }
        let main = ctrl != meta && !alt;
        match self.key.to_lowercase().as_str() {
            "dead" => Means::Nothing,
            "v" if main => Means::Nothing,
            "insert" if shift && !ctrl => Means::Nothing,
            "c" if main && !shift => Means::Copy { cut: false },
            "x" if main && !shift => Means::Copy { cut: true },
            "r" if main => Means::Go(BrowserMove::Reload),
            "f5" => Means::Go(BrowserMove::Reload),
            "arrowleft" if alt && !ctrl && !meta && !shift => Means::Go(BrowserMove::Back),
            "arrowright" if alt && !ctrl && !meta && !shift => Means::Go(BrowserMove::Forward),
            _ => Means::Key,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(keys: &str) -> Stroke {
        let mut stroke = Stroke::default();
        let mut parts: Vec<&str> = keys.split('+').collect();
        stroke.key = parts.pop().unwrap_or_default().into();
        for part in parts {
            match part {
                "alt" => stroke.held.alt = true,
                "ctrl" => stroke.held.ctrl = true,
                "meta" => stroke.held.meta = true,
                "shift" => stroke.held.shift = true,
                "altgr" => stroke.alt_graph = true,
                other => panic!("{other}"),
            }
        }
        stroke
    }

    #[test]
    fn keys_go_to_the_page_but_for_a_few() {
        for (keys, means) in [
            ("a", Means::Key),
            ("é", Means::Key),
            ("Enter", Means::Key),
            ("ctrl+a", Means::Key),
            ("ctrl+shift+C", Means::Key),
            ("ctrl+alt+c", Means::Key),
            ("ctrl+meta+c", Means::Key),
            ("c", Means::Key),
            ("ctrl+c", Means::Copy { cut: false }),
            ("meta+x", Means::Copy { cut: true }),
            ("ctrl+v", Means::Nothing),
            ("meta+shift+V", Means::Nothing),
            ("shift+Insert", Means::Nothing),
            ("Dead", Means::Nothing),
            ("ctrl+r", Means::Go(BrowserMove::Reload)),
            ("F5", Means::Go(BrowserMove::Reload)),
            ("alt+ArrowLeft", Means::Go(BrowserMove::Back)),
            ("alt+ArrowRight", Means::Go(BrowserMove::Forward)),
            ("alt+shift+ArrowLeft", Means::Key),
            ("ArrowLeft", Means::Key),
            // `@` on a French keyboard, on Linux and on Windows.
            ("altgr+@", Means::Text("@".into())),
            ("altgr+ctrl+alt+@", Means::Text("@".into())),
            ("altgr+ArrowUp", Means::Key),
        ] {
            assert_eq!(stroke(keys).means(), means, "{keys}");
        }
    }
}
