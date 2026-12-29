//! One terminal on screen: its canvas, and the hidden field that receives the keys.

mod find;
mod keyboard;
mod pointer;
mod size;

use self::pointer::Drag;
use self::size::{follow_look, follow_size};
use super::emulator::{Emulator, RowPicture};
use super::keys::Key;
use super::paint::Painter;
use super::palette::Palette;
use crate::app::{App, use_app};
use crate::clock::now;
use crate::panel::count;
use crate::state::terminals::Feed;
use crate::ui::{Button, Glyph, Icon, Kind, can_read_clipboard, copy, read_clipboard};
use base64::{Engine, engine::general_purpose::STANDARD};
use leptos::html;
use leptos::prelude::*;
use leptos::tachys::html::attribute::custom::custom_attribute;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::TerminalInput;
use rustycrew_proto::{RpcError, TerminalId, TerminalInfo};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use web_sys::{ClipboardEvent, InputEvent, KeyboardEvent, MouseEvent};

/// Largest input sent in one call.
const INPUT: usize = 48 * 1024;
/// Questions found in the replay of a terminal younger than this still wait for an answer.
const FRESH: i64 = 5_000;
/// Where the view is in what was printed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Position {
    above: usize,
    kept: usize,
    rows: u16,
}

struct Live {
    emulator: Emulator,
    painter: Option<Painter>,
    palette: Palette,
    /// Columns and rows that fit in the view.
    fitting: Option<(u16, u16)>,
    /// Not sent yet.
    outgoing: Vec<u8>,
    sending: bool,
    drag: Option<Drag>,
    /// Part of a line the wheel or a finger moved so far.
    scrolled: f64,
    replayed: bool,
    paint_asked: bool,
}

/// The view, `Copy` for its handlers. Everything fails quietly once it is unmounted.
#[derive(Clone, Copy)]
struct View {
    app: App,
    id: StoredValue<TerminalId>,
    live: StoredValue<Rc<RefCell<Live>>, LocalStorage>,
    canvas: NodeRef<html::Canvas>,
    screen: NodeRef<html::Div>,
    keyboard: NodeRef<html::Textarea>,
    probe: NodeRef<html::Span>,
    focused: RwSignal<bool>,
    /// Ctrl was tapped and applies to the next key.
    ctrl: RwSignal<bool>,
    position: RwSignal<Position>,
    problem: RwSignal<Option<RpcError>>,
    /// The find bar shows.
    finding: RwSignal<bool>,
    /// Times the find bar was asked for.
    find_asked: RwSignal<u32>,
}

impl View {
    fn with<T>(self, act: impl FnOnce(&mut Live) -> T) -> Option<T> {
        let live = self.live.try_get_value()?;
        let mut live = live.try_borrow_mut().ok()?;
        Some(act(&mut live))
    }

    /// Paints before the next frame, once however often it is asked.
    fn repaint(self) {
        let first = self.with(|live| !std::mem::replace(&mut live.paint_asked, true));
        if first == Some(true) {
            request_animation_frame(move || self.paint());
        }
    }

    fn paint(self) {
        let Some(focused) = self.focused.try_get_untracked() else {
            return;
        };
        let running = self.info().is_some_and(|info| info.exit_code.is_none());
        let position = self.with(|live| {
            live.paint_asked = false;
            let rows: Vec<RowPicture> = live.emulator.picture(&live.palette, focused, running);
            let (cols, lines) = live.emulator.size();
            if let Some(painter) = &mut live.painter {
                painter.paint(rows, cols, &live.palette);
            }
            self.place_keyboard(live);
            let (above, kept) = live.emulator.scrolled();
            Position {
                above,
                kept,
                rows: lines,
            }
        });
        if let Some(position) = position.filter(|now| *now != self.position.get_untracked()) {
            self.position.set(position);
        }
    }

    /// Input methods show their window next to the field, so it follows the cursor.
    fn place_keyboard(self, live: &Live) {
        let (Some(field), Some(painter)) = (self.keyboard.get_untracked(), &live.painter) else {
            return;
        };
        let (row, col) = live.emulator.screen().cursor_position();
        let (width, height) = painter.cell();
        let style = web_sys::HtmlElement::style(&field);
        let place = |name, at: u16, size: f64| {
            let _ = style.set_property(name, &format!("{}px", f64::from(at) * size));
        };
        place("left", col, width);
        place("top", row, height);
    }

    fn info(self) -> Option<TerminalInfo> {
        let id = self.id.try_get_value()?;
        self.app
            .shell
            .terminals
            .with_untracked(|list| list.iter().find(|known| known.id == id).cloned())
    }

    fn feed(self, feed: Feed) {
        match feed {
            Feed::Replay { info, bytes } => {
                self.problem.try_set(None);
                self.with(|live| {
                    let first = !std::mem::replace(&mut live.replayed, true);
                    let palette = live.palette.clone();
                    live.emulator.replay(info.cols, info.rows, &bytes, &palette);
                    let fresh = first && (0..FRESH).contains(&(now() - info.created_at));
                    if !fresh {
                        // They were answered long ago.
                        live.emulator.take_answers();
                    }
                });
                self.answer();
                // The size may have been measured before the terminal was attached.
                self.send_size();
            }
            Feed::Output(bytes) => {
                self.with(|live| live.emulator.print(&bytes));
                self.answer();
            }
            Feed::Exited(_) => {}
            Feed::Failed(error) => {
                self.problem.try_set(Some(error));
            }
        }
        self.repaint();
    }

    /// Replies to the questions of the program, from the one view in use.
    fn answer(self) {
        let answers = self
            .with(|live| live.emulator.take_answers())
            .unwrap_or_default();
        if !answers.is_empty() && self.focused.try_get_untracked() == Some(true) {
            self.send(&answers);
        }
    }

    /// Sends bytes in order: the next ones leave when the server has the previous ones.
    fn send(self, bytes: &[u8]) {
        let running = self.info().is_some_and(|info| info.exit_code.is_none());
        // The banner already says when there is no connection.
        if !running || !self.app.net.is_live() {
            return;
        }
        self.with(|live| live.outgoing.extend_from_slice(bytes));
        self.flush();
    }

    fn flush(self) {
        let next = self.with(|live| {
            if live.sending || live.outgoing.is_empty() {
                return None;
            }
            live.sending = true;
            let end = live.outgoing.len().min(INPUT);
            Some(live.outgoing.drain(..end).collect::<Vec<u8>>())
        });
        let (Some(Some(bytes)), Some(id)) = (next, self.id.try_get_value()) else {
            return;
        };
        let data = STANDARD.encode(bytes);
        let reply = self.app.net.call(TerminalInput { id, data });
        spawn_local(async move {
            let reply = reply.await;
            self.with(|live| {
                live.sending = false;
                if reply.is_err() {
                    live.outgoing.clear();
                }
            });
            match reply {
                Ok(()) => self.flush(),
                Err(error) if self.app.net.is_live() => self.app.ui.toasts.error(error.message),
                Err(_) => {}
            }
        });
    }

    fn scroll(self, rows: isize) {
        self.with(|live| live.emulator.scroll(rows));
        self.repaint();
    }

    fn scroll_to_end(self) {
        self.with(|live| live.emulator.scroll_to_end());
        self.repaint();
    }

    fn select_all(self) {
        self.with(|live| live.emulator.select_all());
        self.repaint();
    }

    fn selected(self) -> Option<String> {
        self.with(|live| live.emulator.selected_text()).flatten()
    }

    fn copy(self) {
        if let Some(text) = self.selected() {
            copy(self.app, text, t!("Selection", "Sélection"));
        }
    }

    fn focus(self) {
        if let Some(field) = self.keyboard.try_get_untracked().flatten() {
            let options = web_sys::FocusOptions::new();
            options.set_prevent_scroll(true);
            let _ = field.focus_with_options(&options);
        }
    }
}

/// Height and top of the scroll mark, in percent of the view.
fn thumb(position: Position) -> Option<(f64, f64)> {
    let rows = f64::from(position.rows);
    let all = position.kept as f64 + rows;
    if position.kept == 0 {
        return None;
    }
    let height = (rows / all * 100.0).max(5.0);
    let top = position.above as f64 / position.kept as f64 * (100.0 - height);
    Some((height, top))
}

/// A terminal, attached for as long as it is mounted.
#[component]
pub fn Terminal(
    id: TerminalId,
    /// Opens another one in its place.
    #[prop(into)]
    on_restart: Callback<()>,
    #[prop(into)] on_close: Callback<()>,
) -> impl IntoView {
    let app = use_app();
    let live = Live {
        emulator: Emulator::new(80, 24),
        painter: None,
        palette: Palette {
            named: [(128, 128, 128); 16],
            text: (128, 128, 128),
            background: (0, 0, 0),
            cursor: (128, 128, 128),
            selection: (64, 64, 64),
        },
        fitting: None,
        outgoing: Vec::new(),
        sending: false,
        drag: None,
        scrolled: 0.0,
        replayed: false,
        paint_asked: false,
    };
    let view = View {
        app,
        id: StoredValue::new(id.clone()),
        live: StoredValue::new_local(Rc::new(RefCell::new(live))),
        canvas: NodeRef::new(),
        screen: NodeRef::new(),
        keyboard: NodeRef::new(),
        probe: NodeRef::new(),
        focused: RwSignal::new(false),
        ctrl: RwSignal::new(false),
        position: RwSignal::new(Position::default()),
        problem: RwSignal::new(None),
        finding: RwSignal::new(false),
        find_asked: RwSignal::new(0),
    };
    follow_look(view);
    follow_size(view);
    let attached = StoredValue::new(None);
    Effect::new(move || {
        let Some(canvas) = view.canvas.get() else {
            return;
        };
        view.with(|live| live.painter = Painter::new(canvas));
        view.read_colours();
        view.measure();
        if let Some(id) = view.id.try_get_value() {
            attached.try_set_value(Some(app.terminals.attach(&id, move |feed| view.feed(feed))));
        }
    });
    Effect::new(move || {
        let mounted = view.keyboard.get().is_some();
        if mounted && view.id.with_value(|id| app.terminals.takes_focus(id)) {
            view.focus();
        }
    });
    on_cleanup(move || {
        if let Some(key) = attached.get_value() {
            app.terminals.detach(key);
        }
    });
    let name = move || {
        view.info_tracked()
            .map_or_else(String::new, |info| info.title)
    };
    let exit = Memo::new(move |_| view.info_tracked().and_then(|info| info.exit_code));
    Effect::new(move || {
        exit.with(|_| ());
        view.repaint();
    });
    view! {
        <div class="terminal">
            <span class="terminal-probe" node_ref=view.probe aria-hidden="true"></span>
            <Screen view name=Signal::derive(name)/>
            <ScrollMark view/>
            <Show when=move || view.finding.get()><find::Find view/></Show>
            {move || view.problem.get().map(|error| view! { <Problem view error attached/> })}
        </div>
        {move || exit.get().map(|code| view! { <Exit code on_restart on_close/> })}
        <KeyRow view/>
    }
}

impl View {
    /// Tracked.
    fn info_tracked(self) -> Option<TerminalInfo> {
        let id = self.id.get_value();
        self.app
            .shell
            .terminals
            .with(|list| list.iter().find(|known| known.id == id).cloned())
    }
}

#[component]
fn Screen(view: View, name: Signal<String>) -> impl IntoView {
    let composing = RwSignal::new(false);
    view! {
        <div
            class="terminal-screen"
            node_ref=view.screen
            on:pointerdown=move |event| view.pointer_down(&event)
            on:pointermove=move |event| view.pointer_move(&event)
            on:pointerup=move |_| view.pointer_up()
            on:pointercancel=move |_| view.pointer_up()
            on:mousedown=move |event| view.mouse_down(&event)
            on:mousemove=move |event| view.mouse_move(&event)
            on:mouseup=move |event| view.mouse_up(&event)
            on:wheel=move |event| view.wheel(&event)
            on:contextmenu=move |event| view.context_menu(&event)
        >
            <canvas node_ref=view.canvas aria-hidden="true"></canvas>
            <textarea
                class="terminal-keyboard"
                node_ref=view.keyboard
                aria-label=move || t!(
                    format!("Terminal: {}", name.get()),
                    format!("Terminal : {}", name.get())
                )
                autocomplete="off" autocapitalize="none" spellcheck="false" rows="1"
                {..custom_attribute("autocorrect", "off")}
                on:keydown=move |event| view.key_down(&event)
                on:beforeinput=move |event: InputEvent| view.before_input(&event)
                on:input=move |event| {
                    let unfinished = event.dyn_ref::<InputEvent>().is_some_and(InputEvent::is_composing);
                    if !unfinished {
                        view.take_typed();
                    }
                }
                class:composing=composing
                on:compositionstart=move |_| composing.set(true)
                on:compositionend=move |_| {
                    composing.set(false);
                    view.take_typed();
                }
                on:paste=move |event: ClipboardEvent| {
                    event.prevent_default();
                    let text = event.clipboard_data().and_then(|data| data.get_data("text").ok());
                    view.paste(&text.unwrap_or_default());
                }
                on:focus=move |_| {
                    type_plainly(true);
                    view.focused.set(true);
                    view.send_size();
                    view.repaint();
                }
                on:blur=move |_| {
                    type_plainly(false);
                    view.focused.try_set(false);
                    view.repaint();
                }
            ></textarea>
        </div>
    }
}

#[component]
fn ScrollMark(view: View) -> impl IntoView {
    let position = view.position;
    let away = Memo::new(move |_| {
        let position = position.get();
        position.kept - position.above
    });
    view! {
        {move || thumb(position.get()).map(|(height, top)| view! {
            <span
                class="terminal-thumb" aria-hidden="true"
                style:height=format!("{height}%") style:top=format!("{top}%")
            ></span>
        })}
        <Show when=move || { away.get() > 0 }>
            <button
                type="button" class="button terminal-end"
                on:mousedown=|event| event.prevent_default()
                on:click=move |_| view.scroll_to_end()
            >
                <Glyph icon=Icon::ArrowDown/>
                {move || {
                    let lines = away.get();
                    let count = count(lines, t!("line", "ligne"), t!("lines", "lignes"));
                    t!(format!("{count} below"), format!("{count} plus bas"))
                }}
            </button>
        </Show>
    }
}

#[component]
fn Problem(
    view: View,
    error: RpcError,
    attached: StoredValue<Option<crate::state::terminals::FeedKey>>,
) -> impl IntoView {
    let app = view.app;
    let retry = move |_| {
        view.problem.set(None);
        if let Some(key) = attached.get_value() {
            app.terminals.detach(key);
        }
        let id = view.id.get_value();
        attached.set_value(Some(app.terminals.attach(&id, move |feed| view.feed(feed))));
    };
    view! {
        <div class="terminal-problem">
            <p class="panel-failure">{error.message}</p>
            <Button on:click=retry>{t!("Try again", "Réessayer")}</Button>
        </div>
    }
}

#[component]
fn Exit(code: i32, on_restart: Callback<()>, on_close: Callback<()>) -> impl IntoView {
    let text = if code == 0 {
        t!("The shell ended.", "Le shell s’est terminé.").to_owned()
    } else {
        t!(
            format!("The shell ended with code {code}."),
            format!("Le shell s’est terminé avec le code {code}.")
        )
    };
    view! {
        <div class="terminal-exit" role="status">
            <p>{text}</p>
            <Button kind=Kind::Ghost on:click=move |_| on_close.run(())>{t!("Close", "Fermer")}</Button>
            <Button on:click=move |_| on_restart.run(())>{t!("Start again", "Relancer")}</Button>
        </div>
    }
}

/// The keyboard of a phone completes and corrects words unless it is told not to.
fn type_plainly(on: bool) {
    if let Some(phone) = crate::phone::get() {
        phone.type_plainly(on);
    }
}

/// Keys that touch keyboards do not have.
#[component]
fn KeyRow(view: View) -> impl IntoView {
    let keys = [
        ("Escape", "Esc", t!("Escape", "Échap")),   // not translated
        ("Tab", "Tab", "Tab"),                      // not translated
        ("ArrowLeft", "←", t!("Left", "Gauche")),   // not translated
        ("ArrowUp", "↑", t!("Up", "Haut")),         // not translated
        ("ArrowDown", "↓", t!("Down", "Bas")),      // not translated
        ("ArrowRight", "→", t!("Right", "Droite")), // not translated
    ];
    let button = move |(name, text, label): (&'static str, &'static str, &'static str)| {
        let press = move |_| {
            let key = Key {
                name: name.into(),
                ctrl: view.ctrl.get_untracked(),
                ..Key::default()
            };
            view.ctrl.set(false);
            view.press(&key);
        };
        view! { <button type="button" class="terminal-key" aria-label=label on:click=press>{text}</button> }
    };
    let [escape, tab, arrows @ ..] = keys;
    let paste = move |_| {
        spawn_local(async move {
            match read_clipboard().await {
                Some(text) if text.is_empty() => {
                    view.app.ui.toasts.info(t!(
                        "The clipboard holds no text.",
                        "Le presse-papiers ne contient pas de texte."
                    ));
                }
                Some(text) => {
                    view.paste(&text);
                    view.focus();
                }
                None => {
                    let refused = t!(
                        "The browser refused to read the clipboard.",
                        "Le navigateur a refusé de lire le presse-papiers."
                    );
                    view.app.ui.toasts.error(refused);
                }
            }
        });
    };
    view! {
        // Pressing one must not close the keyboard of the device.
        <div class="terminal-keys" on:pointerdown=|event| event.prevent_default() on:mousedown=|event| event.prevent_default()>
            {button(escape)}
            {button(tab)}
            <button
                type="button" class="terminal-key"
                aria-pressed=move || view.ctrl.get().to_string()
                on:click=move |_| view.ctrl.update(|on| *on = !*on)
            >"Ctrl"</button> /* not translated */
            {arrows.map(button).collect_view()}
            {can_read_clipboard().then(|| view! {
                <button type="button" class="terminal-key" on:click=paste>{t!("Paste", "Coller")}</button>
            })}
        </div>
    }
}

/// The modifiers of an event.
trait Modifiers {
    fn held(&self) -> [bool; 4];
}

impl Modifiers for MouseEvent {
    fn held(&self) -> [bool; 4] {
        [
            self.ctrl_key(),
            self.alt_key(),
            self.shift_key(),
            self.meta_key(),
        ]
    }
}

impl Modifiers for KeyboardEvent {
    fn held(&self) -> [bool; 4] {
        [
            self.ctrl_key(),
            self.alt_key(),
            self.shift_key(),
            self.meta_key(),
        ]
    }
}

fn held_keys(event: &impl Modifiers) -> Key {
    let [ctrl, alt, shift, meta] = event.held();
    Key {
        ctrl,
        alt,
        shift,
        meta,
        ..Key::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scroll_mark_stays_inside() {
        let at = |above, kept| {
            thumb(Position {
                above,
                kept,
                rows: 24,
            })
        };
        assert_eq!(at(0, 0), None);
        assert_eq!(at(0, 24), Some((50.0, 0.0)));
        assert_eq!(at(24, 24), Some((50.0, 50.0)));
        assert_eq!(at(5000, 5000), Some((5.0, 95.0)));
    }
}
