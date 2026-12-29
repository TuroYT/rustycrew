//! What a page or the browser says over the page: questions, lists of choices, notices, and
//! who is in control.

use super::Page;
use super::place::{Extent, over};
use crate::ui::{Button, Glyph, Icon, IconButton, Kind, Size};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::t;
use rustycrew_proto::rpc::{
    BrowserDialogAnswer, BrowserHold, BrowserMenuPick, BrowserNoticeDismiss,
};
use rustycrew_proto::{DialogKind, PageDialog, PageMenu};
use web_sys::KeyboardEvent;

/// What just happened, and who uses the page.
#[component]
pub fn Notes(page: Page) -> impl IntoView {
    let app = page.app;
    let notice = page.read(|tab| tab.notice.clone());
    let control = page.read(|tab| (tab.agent_acts, tab.held));
    let hold = move |held| {
        app.run(BrowserHold {
            id: page.id(),
            held,
        })
    };
    let dismiss = move |_| app.run(BrowserNoticeDismiss { id: page.id() });
    view! {
        <div class="browser-notes">
            {move || notice.get().map(|text| view! {
                <div class="browser-note" role="status">
                    <p>{text}</p>
                    <IconButton icon=Icon::X label={t!("Dismiss", "Ignorer")} size=Size::Xs on:click=dismiss/>
                </div>
            })}
            <Show when=move || page.picking.get()>
                <div class="browser-note" role="status">
                    <p>{t!("Press the element to add to the message.", "Touchez l’élément à ajouter au message.")}</p>
                    <Button size=Size::Xs kind=Kind::Ghost on:click=move |_| page.picking.set(false)>{t!("Cancel", "Annuler")}</Button>
                </div>
            </Show>
            {move || match control.get() {
                (_, true) => Some(view! {
                    <div class="browser-note" role="status">
                        <p>{t!("You are in control. The agent can look but not act.", "Vous avez la main. L’agent peut regarder, mais pas agir.")}</p>
                        <Button size=Size::Xs on:click=move |_| hold(false)>{t!("Give back", "Rendre la main")}</Button>
                    </div>
                }.into_any()),
                (true, false) => Some(view! {
                    <div class="browser-note" role="status">
                        <Glyph icon=Icon::Bot/>
                        <p>{t!("The agent is using this page.", "L’agent utilise cette page.")}</p>
                        <Button size=Size::Xs on:click=move |_| hold(true)>{t!("Take control", "Prendre la main")}</Button>
                    </div>
                }.into_any()),
                (false, false) => None,
            }}
        </div>
    }
}

/// The question of a page, which waits for the answer.
#[component]
pub fn Dialog(page: Page) -> impl IntoView {
    let dialog = page.read(|tab| tab.dialog.clone());
    move || dialog.get().map(|dialog| view! { <Question page dialog/> })
}

/// The labels of the answers no and yes. An alert has only one.
fn answers(kind: DialogKind) -> (Option<&'static str>, &'static str) {
    match kind {
        DialogKind::Alert => (None, "OK"), // not translated
        DialogKind::Leave => (Some(t!("Stay", "Rester")), t!("Leave", "Quitter")),
        DialogKind::Confirm | DialogKind::Prompt | DialogKind::Unknown => {
            (Some(t!("Cancel", "Annuler")), "OK") // not translated
        }
    }
}

/// The characters of a host that fit in the title of a question, on a phone too.
const ROOM: usize = 24;

#[component]
fn Question(page: Page, dialog: PageDialog) -> impl IntoView {
    let app = page.app;
    let text = RwSignal::new(dialog.text);
    let asks_text = dialog.kind == DialogKind::Prompt;
    let answer = move |accept: bool| {
        app.run(BrowserDialogAnswer {
            id: page.id(),
            accept,
            text: (accept && asks_text).then(|| text.get_untracked()),
        });
        page.focus();
    };
    let (no, yes) = answers(dialog.kind);
    let title = if dialog.kind == DialogKind::Leave {
        t!("Leave this page?", "Quitter cette page ?").to_owned()
    } else {
        page.now(|tab| {
            let from = super::short_in(&tab.url, ROOM);
            t!(format!("{from} says"), format!("{from} indique"))
        })
    };
    let label = title.clone();
    let message = if dialog.kind == DialogKind::Leave && dialog.message.is_empty() {
        t!(
            "What you changed on it may be lost.",
            "Vos modifications sur la page pourraient être perdues."
        )
        .to_owned()
    } else {
        dialog.message
    };
    let panel = NodeRef::<html::Div>::new();
    let field = NodeRef::<html::Input>::new();
    Effect::new(move || {
        if let Some(field) = field.get() {
            let _ = field.focus();
            field.select();
        } else if let Some(panel) = panel.get().filter(|_| !asks_text) {
            let _ = panel.focus();
        }
    });
    let on_key = move |event: KeyboardEvent| {
        if event.is_composing() {
            return;
        }
        let on_button = event
            .target()
            .and_then(|target| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(target).ok())
            .is_some_and(|target| target.tag_name() == "BUTTON");
        match event.key().as_str() {
            "Escape" => answer(false),
            "Enter" if !on_button => answer(true),
            _ => return,
        }
        event.prevent_default();
        event.stop_propagation();
    };
    // The back gesture of a phone closes it. Elsewhere a layer would turn all shortcuts off,
    // while the question is of the page and not of RustyCrew.
    crate::phone::layer();
    let layer = crate::phone::get().map(|_| "");
    view! {
        <div class="browser-shade">
            <div
                class="browser-question" role="alertdialog" aria-label=label tabindex="-1"
                data-takes-escape="" data-layer=layer
                node_ref=panel on:keydown=on_key
            >
                <h2 class="truncate">{title}</h2>
                <p>{message}</p>
                {asks_text.then(|| view! {
                    <input
                        node_ref=field type="text" class="input" aria-label={t!("Answer", "Réponse")}
                        autocomplete="off" bind:value=text
                    />
                })}
                <footer>
                    {no.map(|no| view! {
                        <Button size=Size::Sm kind=Kind::Ghost on:click=move |_| answer(false)>{no}</Button>
                    })}
                    <Button size=Size::Sm on:click=move |_| answer(true)>{yes}</Button>
                </footer>
            </div>
        </div>
    }
}

/// The list of choices that the person opened on the page, over its place.
#[component]
pub fn Menu(page: Page, extent: RwSignal<Extent>) -> impl IntoView {
    let menu = page.read(|tab| tab.menu.clone());
    move || menu.get().map(|menu| view! { <Choices page menu extent/> })
}

/// The next choice that can be taken, stopping at both ends.
fn step(menu: &PageMenu, from: Option<usize>, forward: bool) -> Option<usize> {
    let free = |at: &usize| menu.options.get(*at).is_some_and(|option| !option.disabled);
    let last = menu.options.len();
    let next = match (from, forward) {
        (None, true) => (0..last).find(free),
        (None, false) => (0..last).rev().find(free),
        (Some(at), true) => (at + 1..last).find(free),
        (Some(at), false) => (0..at.min(last)).rev().find(free),
    };
    next.or(from)
}

#[component]
fn Choices(page: Page, menu: PageMenu, extent: RwSignal<Extent>) -> impl IntoView {
    let app = page.app;
    let pick = move |index: Option<usize>| {
        app.run(BrowserMenuPick {
            id: page.id(),
            index,
        });
        page.focus();
    };
    let at = RwSignal::new(menu.chosen);
    let list = NodeRef::<html::Div>::new();
    Effect::new(move || {
        let Some(list) = list.get() else { return };
        let chosen = at.get().and_then(|at| list.children().item(at as u32));
        if let Some(chosen) = chosen {
            crate::ui::scroll_to(&chosen);
        }
        let _ = list.focus();
    });
    let [left, top, width, height] = over(&menu.area, extent.get_untracked());
    // Towards the side with more room.
    let under = top + height / 2.0 <= 50.0;
    let options = menu.options.clone();
    let on_key = move |event: KeyboardEvent| {
        match event.key().as_str() {
            "ArrowDown" => at.update(|at| *at = step(&menu, *at, true)),
            "ArrowUp" => at.update(|at| *at = step(&menu, *at, false)),
            "Home" => at.update(|at| *at = step(&menu, None, true)),
            "End" => at.update(|at| *at = step(&menu, None, false)),
            "Enter" | " " => pick(at.get_untracked()),
            "Escape" | "Tab" => pick(None),
            _ => return,
        }
        event.prevent_default();
        event.stop_propagation();
    };
    let rows = options
        .into_iter()
        .enumerate()
        .map(|(index, option)| {
            let is_at = move || at.get() == Some(index);
            view! {
                <div
                    class="browser-choice truncate" role="option"
                    class:chosen=is_at
                    aria-selected=move || if is_at() { "true" } else { "false" }
                    aria-disabled=option.disabled.then_some("true")
                    on:click=move |_| if !option.disabled { pick(Some(index)) }
                >
                    {option.label}
                </div>
            }
        })
        .collect_view();
    crate::phone::layer();
    view! {
        <div class="browser-choices-away" on:pointerdown=move |event| {
            event.stop_propagation();
            event.prevent_default();
            pick(None);
        }></div>
        <div
            class="browser-choices" role="listbox" aria-label={t!("Choices", "Choix")} tabindex="-1" data-layer=""
            node_ref=list
            style:left=format!("{}%", left.clamp(0.0, 90.0))
            style:min-width=format!("{width}%")
            style:top=under.then(|| format!("{}%", top + height))
            style:bottom=(!under).then(|| format!("{}%", 100.0 - top))
            style:max-height=if under {
                format!("{}%", (100.0 - top - height).max(20.0))
            } else {
                format!("{}%", top.max(20.0))
            }
            on:pointerdown=|event| event.stop_propagation()
            on:pointerup=|event| event.stop_propagation()
            on:pointermove=|event| event.stop_propagation()
            on:wheel=|event| event.stop_propagation()
            on:keydown=on_key
        >
            {rows}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{MenuOption, PageArea};

    fn menu(disabled: &[bool]) -> PageMenu {
        PageMenu {
            options: disabled
                .iter()
                .map(|disabled| MenuOption {
                    label: String::new(),
                    disabled: *disabled,
                })
                .collect(),
            chosen: None,
            area: PageArea {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
            },
        }
    }

    #[test]
    fn choices_that_cannot_be_taken_are_passed_over() {
        let list = menu(&[true, false, true, false, true]);
        assert_eq!(step(&list, None, true), Some(1));
        assert_eq!(step(&list, None, false), Some(3));
        assert_eq!(step(&list, Some(1), true), Some(3));
        assert_eq!(step(&list, Some(3), true), Some(3));
        assert_eq!(step(&list, Some(1), false), Some(1));
        assert_eq!(step(&list, Some(99), false), Some(3));
        assert_eq!(step(&menu(&[true]), None, true), None);
        assert_eq!(step(&menu(&[]), None, false), None);
        assert_eq!(step(&menu(&[]), Some(4), true), Some(4));
    }
}
