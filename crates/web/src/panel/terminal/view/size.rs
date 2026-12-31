//! What the view takes from the page: its size, its font and its colours.

use super::View;
use crate::panel::terminal::palette::parse;
use leptos::html;
use leptos::prelude::*;
use rustycrew_proto::rpc::TerminalResize;
use std::ops::RangeInclusive;
use std::time::Duration;
use wasm_bindgen::prelude::*;

/// How long the size must hold before the program is told, in milliseconds.
const SETTLE: u64 = 80;
/// The size limits of the server.
const COLS: RangeInclusive<u16> = 2..=1000;
const ROWS: RangeInclusive<u16> = 1..=1000;

impl View {
    /// Reads the theme from the style sheet.
    pub(super) fn read_colours(self) {
        let Some(Some(probe)) = self.probe.try_get_untracked() else {
            return;
        };
        let read = |name: &str| {
            let style = web_sys::HtmlElement::style(&probe);
            // Mixed with itself, a colour of any space is computed as sRGB.
            // not translated
            let colour = format!("color-mix(in srgb, var({name}), var({name}))");
            style.set_property("color", &colour).ok()?;
            let computed = window().get_computed_style(&probe).ok()??;
            parse(&computed.get_property_value("color").ok()?)
        };
        self.with(|live| {
            for (index, colour) in live.palette.named.iter_mut().enumerate() {
                *colour = read(&format!("--ansi-{index}")).unwrap_or(*colour);
            }
            let palette = &mut live.palette;
            palette.text = read("--terminal-foreground").unwrap_or(palette.text);
            palette.background = read("--terminal-background").unwrap_or(palette.background);
            palette.cursor = read("--terminal-cursor").unwrap_or(palette.text);
            palette.selection = read("--terminal-selection").unwrap_or(palette.selection);
            let palette = palette.clone();
            live.emulator.set_colours(&palette);
            if let Some(painter) = &mut live.painter {
                painter.forget();
            }
        });
        self.repaint();
    }

    /// Measures the font, then the room there is for it.
    pub(super) fn measure(self) {
        let Some(Some(probe)) = self.probe.try_get_untracked() else {
            return;
        };
        let size = self
            .app
            .prefs
            .with_untracked(|prefs| f64::from(prefs.terminal_font_size));
        let family = window()
            .get_computed_style(&probe)
            .ok()
            .flatten()
            .and_then(|style| style.get_property_value("font-family").ok())
            .unwrap_or_else(|| "monospace".into());
        self.with(|live| {
            if let Some(painter) = &mut live.painter {
                painter.measure(size, window().device_pixel_ratio(), &family);
            }
        });
        self.fit();
        self.repaint();
    }

    /// Adapts the number of columns and rows to the room there is.
    pub(super) fn fit(self) {
        let Some(Some(screen)) = self.screen.try_get_untracked() else {
            return;
        };
        let room = (screen.client_width(), screen.client_height());
        // Zero while a parent is hidden.
        if room.0 <= 0 || room.1 <= 0 {
            return;
        }
        let changed = self.with(|live| {
            let cell = live.painter.as_ref()?.cell();
            let fits = |room: i32, cell: f64| (f64::from(room) / cell).floor() as u16;
            let cols = fits(room.0, cell.0).clamp(*COLS.start(), *COLS.end());
            let rows = fits(room.1, cell.1).clamp(*ROWS.start(), *ROWS.end());
            let changed = live.fitting != Some((cols, rows));
            live.fitting = Some((cols, rows));
            changed.then_some(())
        });
        if changed.flatten().is_some() {
            self.send_size();
        }
    }

    /// Gives the terminal the size of this view, unless it has it.
    pub(super) fn send_size(self) {
        let size = self.with(|live| {
            let size = live.fitting.filter(|_| live.replayed)?;
            (live.emulator.size() != size).then_some(size)
        });
        let (Some(Some((cols, rows))), Some(id)) = (size, self.id.try_get_value()) else {
            return;
        };
        let running = self.info().is_some_and(|info| info.exit_code.is_none());
        if running && !self.app.net.is_live() {
            return;
        }
        self.with(|live| live.emulator.resize(cols, rows));
        self.repaint();
        if running {
            self.app
                .net
                .call_then(TerminalResize { id, cols, rows }, |_| {});
        }
    }
}

/// Follows the size of an element for as long as the component lives.
fn on_resize(node: NodeRef<html::Div>, act: impl Fn() + 'static) {
    let act = Closure::<dyn Fn()>::new(act);
    let observer = web_sys::ResizeObserver::new(act.as_ref().unchecked_ref()).ok();
    let observer = StoredValue::new_local((observer, act));
    Effect::new(move || {
        if let Some(node) = node.get() {
            observer.with_value(|(observer, _)| {
                if let Some(observer) = observer {
                    observer.observe(&node);
                }
            });
        }
    });
    on_cleanup(move || {
        observer.with_value(|(observer, _)| {
            if let Some(observer) = observer {
                observer.disconnect();
            }
        });
    });
}

/// Colours and font follow the look of the page.
pub fn follow_look(view: View) {
    let look = view.app.prefs.look;
    Effect::new(move || {
        look.with(|_| ());
        // The page changes in an effect too.
        request_animation_frame(move || {
            view.read_colours();
            view.measure();
        });
    });
    // Until the font is there, another one is measured in its place.
    leptos::task::spawn_local(async move {
        let font = document()
            .fonts()
            .load("12px \"Atkinson Hyperlegible Mono\"");
        if wasm_bindgen_futures::JsFuture::from(font).await.is_ok() {
            view.measure();
        }
    });
}

pub fn follow_size(view: View) {
    let timer = StoredValue::new(None::<TimeoutHandle>);
    let settle = move || {
        if let Some(Some(timer)) = timer.try_get_value() {
            timer.clear();
        }
        let next = set_timeout_with_handle(move || view.measure(), Duration::from_millis(SETTLE));
        timer.try_set_value(next.ok());
    };
    on_resize(view.screen, settle);
    // Zooming changes the size of a pixel, not always that of the view.
    let zoomed = window_event_listener(leptos::ev::resize, move |_| settle());
    on_cleanup(move || {
        zoomed.remove();
        if let Some(timer) = timer.get_value() {
            timer.clear();
        }
    });
    let font = view.app.prefs.memo(|prefs| prefs.terminal_font_size);
    Effect::new(move |before: Option<u8>| {
        let size = font.get();
        if before.is_some_and(|before| before != size) {
            view.measure();
        }
        size
    });
    // Another device may give it another size.
    let shared = Memo::new(move |_| {
        view.app.shell.terminals.with(|list| {
            let id = view.id.get_value();
            let info = list.iter().find(|known| known.id == id)?;
            Some((info.cols, info.rows))
        })
    });
    Effect::new(move || {
        if let Some((cols, rows)) = shared.get() {
            view.with(|live| live.emulator.resize(cols, rows));
            view.repaint();
        }
    });
}
