//! The frame of the right panel: a column beside the conversation, the whole width, or a
//! sheet over it in a narrow window.

use super::Frame;
use super::titlebar::{PANEL_TOGGLE, focus, focus_is_lost, has_focus};
use crate::panel::tabs::{PanelBody, TabStrip, title};
use crate::prefs::PrefsData;
use crate::ui::motion::{Edge, Slide};
use crate::ui::{Axis, Splitter};
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::ThreadId;

const MIN: f64 = 360.0;

/// The widest the panel goes: 70% of the window, and never less than its own least width.
fn widest(window: f64, sidebar: f64) -> f64 {
    (window * 0.7).min(window - sidebar - MIN).max(MIN).round()
}

#[component]
pub fn PanelFrame() -> impl IntoView {
    let frame = expect_context::<Frame>();
    let app = frame.app;
    let shown = Memo::new(move |_| (app.router.thread(), frame.panel_shown()));
    let slide = Slide::new(
        untrack(|| frame.panel_shown()),
        ".workspace > .panel",
        Edge::Right,
    );
    Effect::new(move |before: Option<(Option<ThreadId>, bool)>| {
        let now = shown.get();
        if let Some((thread, was_open)) = before
            && was_open != now.1
        {
            // Going to another thread shows it as it was left.
            slide.set(now.1, thread == now.0, super::BESIDE);
            // The panel had the focus and took it along.
            if was_open {
                request_animation_frame(|| {
                    if focus_is_lost() || has_focus(".panel") {
                        focus(PANEL_TOGGLE);
                    }
                });
            }
        }
        now
    });
    // Closed, it is still drawn on its way out, but not in the place of another thread.
    let thread = Memo::new(move |before: Option<&Option<ThreadId>>| {
        let (thread, open) = shown.get();
        let stays = open || before == Some(&thread);
        thread.filter(|_| stays && slide.drawn.get())
    });
    super::on_escape(
        move || frame.panel_shown() && frame.panel_is_sheet() && !frame.has_modal(),
        move || app.panels.update_current(|panel| panel.open = false),
    );
    move || {
        thread
            .get()
            .map(|thread_id| view! { <Panel thread_id slide/> })
    }
}

#[component]
fn Panel(thread_id: ThreadId, slide: Slide) -> impl IntoView {
    let frame = expect_context::<Frame>();
    let app = frame.app;
    let id = StoredValue::new(thread_id.clone());
    let sheet = Memo::new(move |_| frame.panel_is_sheet());
    let maximized = Memo::new(move |_| app.panels.read(|panel| panel.maximized));
    let limit = Memo::new(move |_| {
        let sidebar = if frame.sidebar_shown() && !frame.phone.get() {
            app.prefs.with(|p| p.sidebar_width)
        } else {
            0.0
        };
        widest(frame.window.get(), sidebar)
    });
    let width = Memo::new(move |_| {
        let (shared, for_all) = app.prefs.with(|p| (p.shared_panel_width, p.panel_width));
        let own = app.panels.read(|panel| panel.width).filter(|_| !shared);
        own.unwrap_or(for_all).clamp(MIN, limit.get())
    });
    let resize = move |to: f64| {
        if app.prefs.with_untracked(|p| p.shared_panel_width) {
            app.prefs.preview(|p| p.panel_width = to);
        } else {
            id.with_value(|id| app.panels.preview(id, |panel| panel.width = Some(to)));
        }
    };
    let on_done = move |()| {
        app.prefs.update(|_| {});
        id.with_value(|id| app.panels.update(id, |_| {}));
    };
    let label = move || {
        let tab = app
            .panels
            .current
            .with(|panel| panel.as_ref()?.active().cloned());
        tab.map_or_else(
            || t!("Workspace panel", "Panneau de travail").to_owned(),
            |tab| {
                let title = title(app, &tab.surface);
                t!(
                    format!("Workspace panel: {title}"),
                    format!("Panneau de travail : {title}")
                )
            },
        )
    };
    view! {
        <Show when=move || sheet.get()>
            <div
                class="scrim" class:leaving=slide.leaving
                on:click=move |_| app.panels.update_current(|panel| panel.open = false)
            ></div>
        </Show>
        <aside
            class="panel" class:maximized=move || maximized.get()
            class:sheet-panel=move || sheet.get()
            class:leaving=slide.leaving inert=slide.leaving
            style:--panel-width=move || format!("{}px", width.get())
            // not translated: names the area in the page
            data-area="Panel" aria-label=label tabindex="-1"
        >
            <Show when=move || !sheet.get() && !maximized.get()>
                <Splitter
                    axis=Axis::Horizontal after=true label={t!("Panel width", "Largeur du panneau")} size=width
                    min=MIN max=limit default=PrefsData::default().panel_width
                    on_resize=resize on_done
                />
            </Show>
            <div class="panel-tabs"><TabStrip/></div>
            <div class="panel-body" id="panel-body" role="tabpanel"><PanelBody thread_id/></div>
        </aside>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_conversation_keeps_its_room() {
        assert_eq!(widest(1400.0, 256.0), 784.0);
        assert_eq!(widest(2000.0, 0.0), 1400.0);
        assert_eq!(widest(981.0, 256.0), 365.0);
        assert_eq!(widest(700.0, 256.0), MIN);
    }
}
