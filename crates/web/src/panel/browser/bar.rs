//! The bar over a page: where it is, where it goes, and how it is shown.

use super::{LONG_HOST, Page, attach, is_local, short_in, shown};
use crate::ui::float::on_resize;
use crate::ui::{Icon, IconButton, Kind, MenuButton, MenuEntry, Size, button_classes, copy};
use leptos::html;
use leptos::prelude::*;
use rustycrew_i18n::{Text, t, text};
use rustycrew_proto::rpc::{BrowserHold, BrowserLookSet};
use rustycrew_proto::{BrowserLook, BrowserMove, BrowserState, Viewport};
use web_sys::KeyboardEvent;

const ZOOMS: [u16; 9] = [50, 67, 80, 90, 100, 110, 125, 150, 200];

const VIEWPORTS: [(Viewport, Text, Icon); 3] = [
    (
        Viewport::Fill,
        text!("Fill the panel", "Remplir le panneau"),
        Icon::Monitor,
    ),
    (
        Viewport::Phone,
        text!("Phone", "Téléphone"),
        Icon::Smartphone,
    ),
    (Viewport::Tablet, text!("Tablet", "Tablette"), Icon::Laptop),
];

#[component]
pub fn Bar(page: Page) -> impl IntoView {
    let back = page.read(|tab| tab.can_go_back);
    let forward = page.read(|tab| tab.can_go_forward);
    let loading = page.read(|tab| tab.state == BrowserState::Loading);
    let blank = page.read(|tab| tab.is_blank());
    let reload = move |_| {
        page.go(if loading.get_untracked() {
            BrowserMove::Stop
        } else {
            BrowserMove::Reload
        });
    };
    let bar = NodeRef::new();
    view! {
        <div class="browser-bar" role="toolbar" aria-label={t!("Page", "Page")} node_ref=bar>
            <IconButton
                icon=Icon::ArrowLeft label={t!("Back", "Retour")} size=Size::SmTouch
                disabled=Signal::derive(move || !back.get())
                on:click=move |_| page.go(BrowserMove::Back)
            />
            <span class="browser-forward">
                <IconButton
                    icon=Icon::ArrowRight label={t!("Forward", "Suivant")} size=Size::SmTouch
                    disabled=Signal::derive(move || !forward.get())
                    on:click=move |_| page.go(BrowserMove::Forward)
                />
            </span>
            <IconButton
                icon=Signal::derive(move || if loading.get() { Icon::X } else { Icon::RotateCw })
                label=Signal::derive(move || if loading.get() { t!("Stop", "Arrêter") } else { t!("Reload", "Recharger") }.to_owned())
                size=Size::SmTouch disabled=blank
                on:click=reload
            />
            <Address page bar/>
            <span class="browser-keys">
                <IconButton
                    icon=Icon::Keyboard label={t!("Keyboard", "Clavier")} size=Size::SmTouch disabled=blank
                    on:click=move |_| page.focus()
                />
            </span>
            <MenuButton
                label={t!("Page options", "Options de la page")}
                class=format!("{} button-icon", button_classes(Kind::Ghost, Size::SmTouch))
                entries=move || entries(page)
            >
                <crate::ui::Glyph icon=Icon::Ellipsis/>
            </MenuButton>
        </div>
    }
}

fn set_look(page: Page, look: BrowserLook) {
    page.app.run(BrowserLookSet {
        id: page.id(),
        look,
    });
}

fn entries(page: Page) -> Vec<MenuEntry> {
    let (blank, held, dark, zoom, shown) = page.now(|tab| {
        (
            tab.is_blank(),
            tab.held,
            tab.dark,
            tab.zoom,
            Some(tab.viewport),
        )
    });
    let app = page.app;
    let viewports = move || {
        let entry = |(viewport, label, icon): (Viewport, Text, Icon)| {
            let look = BrowserLook {
                viewport: Some(viewport),
                ..BrowserLook::default()
            };
            MenuEntry::item(label.get(), move || set_look(page, look))
                .icon(icon)
                .chosen(shown == Some(viewport))
                .into()
        };
        VIEWPORTS.into_iter().map(entry).collect()
    };
    let zooms = move || {
        let entry = |percent: u16| {
            let look = BrowserLook {
                zoom: Some(percent),
                ..BrowserLook::default()
            };
            MenuEntry::item(format!("{percent}%"), move || set_look(page, look))
                .chosen(zoom == percent)
                .into()
        };
        ZOOMS.into_iter().map(entry).collect()
    };
    let look = BrowserLook {
        dark: Some(!dark),
        ..BrowserLook::default()
    };
    let size = VIEWPORTS
        .iter()
        .find(|(viewport, ..)| shown == Some(*viewport));
    vec![
        MenuEntry::item(
            t!(
                "Add a screenshot to the message",
                "Ajouter une capture au message"
            ),
            move || {
                attach::screenshot(page);
            },
        )
        .icon(Icon::Image)
        .disabled(blank)
        .into(),
        MenuEntry::item(
            t!(
                "Pick an element for the message",
                "Choisir un élément pour le message"
            ),
            move || page.picking.set(true),
        )
        .icon(Icon::Target)
        .disabled(blank)
        .into(),
        MenuEntry::Separator,
        MenuEntry::submenu(t!("Page size", "Taille de la page"), viewports)
            .icon(Icon::Smartphone)
            .detail(size.map_or(t!("Custom", "Personnalisée"), |(_, label, _)| label.get()))
            .into(),
        MenuEntry::submenu(t!("Zoom", "Zoom"), zooms)
            .icon(Icon::Search)
            .detail(format!("{zoom}%"))
            .into(),
        MenuEntry::item(t!("Dark appearance", "Apparence sombre"), move || {
            set_look(page, look)
        })
        .icon(Icon::Moon)
        .checked(dark)
        .into(),
        MenuEntry::Separator,
        MenuEntry::item(
            if held {
                t!("Give control back", "Rendre la main")
            } else {
                t!("Keep the agent from acting", "Empêcher l’agent d’agir")
            },
            move || {
                app.run(BrowserHold {
                    id: page.id(),
                    held: !held,
                });
            },
        )
        .icon(Icon::UserCheck)
        .into(),
        MenuEntry::item(t!("Copy address", "Copier l’adresse"), move || {
            copy(
                app,
                page.now(|tab| tab.url.clone()),
                t!("Address", "Adresse"),
            );
        })
        .icon(Icon::Copy)
        .disabled(blank)
        .into(),
        MenuEntry::item(
            t!("Open in your own browser", "Ouvrir dans votre navigateur"),
            move || page.open_outside(),
        )
        .icon(Icon::ExternalLink)
        .disabled(blank)
        .into(),
    ]
}

/// The address while nobody edits it. The scheme is told only where it is a warning: there is
/// little room on a phone.
fn at_rest(url: &str, room: usize) -> String {
    const OPEN: &str = "http://";
    match url.strip_prefix(OPEN) {
        Some(rest) if !is_local(url) => {
            format!("{OPEN}{}", shown(rest, room.saturating_sub(OPEN.len())))
        }
        _ => short_in(url, room),
    }
}

/// How many characters of a host are sure to be seen in a field.
fn room_in(width: f64, font: f64) -> usize {
    // The padding, the mark for what is left out, and letters that are rather wide.
    let letters = (width / font.max(1.0) - 2.0) / 0.55;
    (letters.max(0.0) as usize).clamp(10, LONG_HOST)
}

fn measure(field: &web_sys::HtmlInputElement) -> usize {
    let style = window().get_computed_style(field).ok().flatten();
    let font = style.and_then(|style| style.get_property_value("font-size").ok());
    let font = font.and_then(|size| size.trim_end_matches("px").parse().ok());
    // Browsers do not agree on whether the inner width of a field has its padding.
    room_in(field.offset_width().into(), font.unwrap_or(16.0))
}

/// The address, which also takes words to search for.
#[component]
fn Address(page: Page, bar: NodeRef<html::Div>) -> impl IntoView {
    let field = NodeRef::<html::Input>::new();
    let room = RwSignal::new(LONG_HOST);
    on_resize(bar, move || {
        if let Some(Some(field)) = field.try_get_untracked() {
            room.maybe_update(|room| {
                let measured = measure(&field);
                std::mem::replace(room, measured) != measured
            });
        }
    });
    let url = page.read(|tab| {
        if tab.is_blank() {
            String::new()
        } else {
            tab.url.clone()
        }
    });
    let text = RwSignal::new(url.with_untracked(|url| at_rest(url, LONG_HOST)));
    let editing = RwSignal::new(false);
    Effect::new(move || {
        let (url, room) = (url.get(), room.get());
        if !editing.get() {
            text.set(at_rest(&url, room));
        }
    });
    Effect::new(move || {
        let shown = field.get();
        if let Some(field) = shown.filter(|_| page.app.pages.takes_focus(&page.id())) {
            let _ = field.focus();
        }
    });
    let leave = move || {
        if let Some(field) = field.get_untracked() {
            let _ = field.blur();
        }
        page.focus();
    };
    let on_key = move |event: KeyboardEvent| {
        if event.is_composing() {
            return;
        }
        match event.key().as_str() {
            "Enter" => {
                let to = text.get_untracked().trim().to_owned();
                if !to.is_empty() {
                    page.go(BrowserMove::To { text: to });
                    leave();
                }
            }
            "Escape" => {
                text.set(url.get_untracked());
                leave();
            }
            _ => return,
        }
        event.prevent_default();
        event.stop_propagation();
    };
    view! {
        <input
            node_ref=field type="text" inputmode="url" enterkeyhint="go"
            class="input input-sm browser-address" aria-label={t!("Address", "Adresse")}
            placeholder={t!("Address or search", "Adresse ou recherche")} maxlength="8192"
            autocomplete="off" autocapitalize="none" spellcheck="false"
            bind:value=text
            on:keydown=on_key
            on:focus=move |_| {
                editing.set(true);
                let whole = url.get_untracked();
                if let Some(field) = field.get_untracked() {
                    field.set_value(&whole);
                    field.select();
                }
                text.set(whole);
            }
            on:blur=move |_| {
                editing.try_set(false);
            }
        />
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_at_rest_is_short_unless_it_is_open_to_others() {
        assert_eq!(
            at_rest("http://localhost:5173/", LONG_HOST),
            "localhost:5173"
        );
        assert_eq!(at_rest("https://a.org/b?c", LONG_HOST), "a.org/b?c");
        assert_eq!(at_rest("http://a.org/", LONG_HOST), "http://a.org/");
        assert_eq!(
            at_rest("http://google.com@evil.example/", LONG_HOST),
            "http://evil.example/"
        );
        assert_eq!(
            at_rest("https://google.com@evil.example/", LONG_HOST),
            "evil.example"
        );
        assert_eq!(at_rest("", LONG_HOST), "");
    }

    #[test]
    fn the_end_of_a_host_shows_however_narrow_the_field() {
        assert_eq!(room_in(390.0, 14.0), LONG_HOST);
        let phone = room_in(189.0, 16.0);
        assert!((10..20).contains(&phone), "{phone}");
        assert_eq!(room_in(0.0, 0.0), 10);
        let url = "http://accounts.google.com.evil.example/a";
        assert_eq!(at_rest(url, 19), "http://…evil.example/a");
    }
}
