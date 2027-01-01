//! The card with what surrounds a conversation: where it works, its branch and its changes,
//! the threads around it. `layout` floats it over the conversation. Styles:
//! `styles/details.css`.

mod lineage;
mod meters;
mod setup;
mod workspace;

use crate::app::{App, use_app};
use crate::panel::git::{ChangesRow, GitActions};
use crate::panel::side::Sides;
use crate::prefs::DetailsItem;
use crate::ui::{Glyph, Icon, MenuButton, MenuEntry, ScrollFade};
use leptos::html;
use leptos::prelude::*;
use lineage::{Automations, Lineage};
use meters::{Context, Tasks, Usage};
use rustycrew_i18n::{t, tf};
use rustycrew_proto::{FolderRef, ThreadId};
pub use setup::SetupDetails;
use wasm_bindgen::JsCast;
use workspace::{Branch, OpenIn, Scripts, Workspace};

/// Blocks of the same family next to each other are not separated.
fn family(item: DetailsItem) -> Option<u8> {
    match item {
        DetailsItem::Workspace | DetailsItem::OpenIn | DetailsItem::Scripts => Some(0),
        DetailsItem::Branch | DetailsItem::GitActions | DetailsItem::Changes => Some(1),
        _ => None,
    }
}

/// The blocks that stand together.
fn units(items: &[DetailsItem]) -> Vec<Vec<DetailsItem>> {
    items
        .chunk_by(|a, b| family(*a).is_some() && family(*a) == family(*b))
        .map(<[_]>::to_vec)
        .collect()
}

/// The order once a block is where another one is. Nothing when it is the first order, so
/// that a block added later finds its place.
fn moved(order: &[DetailsItem], item: DetailsItem, to: DetailsItem) -> Vec<DetailsItem> {
    let at = |item| order.iter().position(|known| *known == item);
    let mut next = order.to_vec();
    if let (Some(from), Some(to)) = (at(item), at(to)) {
        let item = next.remove(from);
        next.insert(to, item);
    }
    if next == DetailsItem::ALL {
        next.clear();
    }
    next
}

/// Where a block goes when it is let go of at a height: the closest one.
fn closest(blocks: &[(DetailsItem, f64, f64)], y: f64) -> Option<DetailsItem> {
    let away = |(_, top, bottom): &(DetailsItem, f64, f64)| ((top + bottom) / 2.0 - y).abs();
    let closest = blocks.iter().min_by(|a, b| away(a).total_cmp(&away(b)))?;
    Some(closest.0)
}

/// What the card shows, to choose from.
fn choices(app: App) -> Vec<MenuEntry> {
    let mut entries = vec![MenuEntry::heading(t!(
        "Show in thread details",
        "Afficher dans les détails du fil"
    ))];
    entries.extend(DetailsItem::ALL.iter().map(|item| {
        let item = *item;
        let shown = Signal::derive(move || app.prefs.with(|prefs| prefs.shows_detail(item)));
        let toggle = move || {
            app.prefs.update(|prefs| {
                let next = !prefs.shows_detail(item);
                if next == item.shown_at_first() {
                    prefs.details_items.remove(&item);
                } else {
                    prefs.details_items.insert(item, next);
                }
            });
        };
        MenuEntry::item(item.label(), toggle)
            .checked(shown)
            .stay()
            .into()
    }));
    let is_first = app
        .prefs
        .with_untracked(|prefs| prefs.details_items.is_empty() && prefs.details_order.is_empty());
    let reset = move || {
        app.prefs.update(|prefs| {
            prefs.details_items.clear();
            prefs.details_order.clear();
        });
    };
    entries.extend([
        MenuEntry::Separator,
        MenuEntry::item(t!("Reset to default", "Rétablir par défaut"), reset)
            .disabled(is_first)
            .into(),
    ]);
    entries
}

/// The blocks the user keeps on this card, in their order: `PrefsData::details`.
#[component]
pub fn ThreadDetails(
    /// A new instance is mounted for each thread.
    thread_id: ThreadId,
) -> impl IntoView {
    let app = use_app();
    let id = StoredValue::new(thread_id);
    let card = NodeRef::<html::Section>::new();
    let items = app.prefs.memo(|prefs| {
        let mut items = prefs.details();
        items.retain(|item| prefs.shows_detail(*item));
        items
    });
    let units = Memo::new(move |_| items.with(|items| units(items)));
    let drag = RwSignal::new(None::<Drag>);
    let block = move |item: DetailsItem| view! { <Block item id drag card/> };
    view! {
        <section
            class="details-card" aria-label=t!("Thread details", "Détails du fil") node_ref=card
            on:contextmenu=move |event| app.ui.context_menu(&event, choices(app))
        >
            <ScrollFade>
                <For each=move || units.get() key=Clone::clone let:unit>
                    <div class="details-unit">{unit.into_iter().map(block).collect_view()}</div>
                </For>
                <Show when=move || items.with(Vec::is_empty)>
                    <div class="details-unit">
                        <MenuButton
                            label=t!("Choose what to show", "Choisir quoi afficher") class="details-row"
                            entries=move || choices(app)
                        >
                            <Glyph icon=Icon::SlidersHorizontal/><span>{t!("Choose what to show", "Choisir quoi afficher")}</span>
                        </MenuButton>
                    </div>
                </Show>
                <p class="details-none">{t!("Nothing to show for this thread yet.", "Rien à afficher pour ce fil pour l’instant.")}</p>
            </ScrollFade>
        </section>
    }
}

/// A block on its way to another place.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    item: DetailsItem,
    from: f64,
    /// Once the pointer went far enough.
    over: Option<DetailsItem>,
}

/// Further than this, a press on the grip is a drag.
const DRAGS: f64 = 4.0;

#[component]
fn Block(
    item: DetailsItem,
    id: StoredValue<ThreadId>,
    drag: RwSignal<Option<Drag>>,
    card: NodeRef<html::Section>,
) -> impl IntoView {
    let app = use_app();
    let thread_id = move || id.get_value();
    let has_project = untrack(|| {
        let thread = app.shell.thread(&thread_id());
        thread.is_none_or(|thread| !app.shell.is_scratch(&thread.project_id))
    });
    let content = match item {
        // Nothing here means anything in a folder made for the thread alone.
        DetailsItem::Workspace
        | DetailsItem::Scripts
        | DetailsItem::Branch
        | DetailsItem::GitActions
        | DetailsItem::Changes
            if !has_project =>
        {
            ().into_any()
        }
        DetailsItem::Workspace => view! { <Workspace id/> }.into_any(),
        DetailsItem::OpenIn => {
            view! { <OpenIn folder=Signal::stored(FolderRef::Thread(thread_id()))/> }.into_any()
        }
        DetailsItem::Scripts => {
            let project = Memo::new(move |_| {
                let thread = id.with_value(|id| app.shell.thread(id))?;
                app.shell.project(&thread.project_id)
            });
            view! { <Scripts project/> }.into_any()
        }
        DetailsItem::Branch => view! { <Branch id/> }.into_any(),
        DetailsItem::GitActions => view! { <GitActions thread_id=thread_id()/> }.into_any(),
        DetailsItem::Changes => view! { <ChangesRow thread_id=thread_id()/> }.into_any(),
        DetailsItem::Automations => view! { <Automations id/> }.into_any(),
        DetailsItem::Lineage => view! { <Lineage id/><Sides id/> }.into_any(),
        DetailsItem::Tasks => view! { <Tasks id/> }.into_any(),
        DetailsItem::Usage => view! { <Usage id/> }.into_any(),
        DetailsItem::Context => view! { <Context id/> }.into_any(),
    };
    let index = move |item| DetailsItem::ALL.iter().position(|known| *known == item);
    let put_at = move |to: DetailsItem| {
        app.prefs
            .update(|prefs| prefs.details_order = moved(&prefs.details(), item, to));
        // The block is drawn again: the keyboard goes on from there.
        request_animation_frame(move || {
            let grip = format!(
                "[data-block='{}'] > .details-grip",
                index(item).unwrap_or(0)
            );
            let grip = document().query_selector(&grip).ok().flatten();
            crate::ui::refocus(grip.and_then(|grip| grip.dyn_into().ok()).as_ref());
        });
    };
    let on_key = move |event: web_sys::KeyboardEvent| {
        let step = match event.key().as_str() {
            "ArrowUp" => -1,
            "ArrowDown" => 1,
            _ => return,
        };
        event.prevent_default();
        let blocks = drawn(card);
        let at = blocks.iter().position(|(known, ..)| *known == item);
        let to = at.and_then(|at| at.checked_add_signed(step));
        if let Some((to, ..)) = to.and_then(|to| blocks.get(to)) {
            put_at(*to);
        }
    };
    let on_down = move |event: web_sys::PointerEvent| {
        if event.button() != 0 {
            return;
        }
        if let Some(grip) = event
            .current_target()
            .and_then(|grip| grip.dyn_into::<web_sys::Element>().ok())
        {
            let _ = grip.set_pointer_capture(event.pointer_id());
        }
        drag.set(Some(Drag {
            item,
            from: event.client_y().into(),
            over: None,
        }));
    };
    let on_move = move |event: web_sys::PointerEvent| {
        let y = f64::from(event.client_y());
        let Some(now) = drag.get_untracked() else {
            return;
        };
        if now.over.is_some() || (y - now.from).abs() >= DRAGS {
            let over = closest(&drawn(card), y);
            if over != now.over {
                drag.set(Some(Drag { over, ..now }));
            }
        }
    };
    let on_up = move |_| {
        let done = drag.get_untracked();
        drag.set(None);
        if let Some(to) = done.and_then(|drag| drag.over)
            && to != item
        {
            put_at(to);
        }
    };
    let is_dragged =
        move || drag.with(|drag| drag.is_some_and(|drag| drag.item == item && drag.over.is_some()));
    // On the side it would come from.
    let line = move || {
        let drag = drag.get()?;
        let over = drag
            .over
            .filter(|over| *over == item && *over != drag.item)?;
        let order = app.prefs.with_untracked(|prefs| prefs.details());
        let at = |item| order.iter().position(|known| *known == item);
        Some(if at(drag.item) < at(over) {
            "below"
        } else {
            "above"
        })
    };
    view! {
        <div
            class="details-block" class:dragged=is_dragged
            data-block=index(item).map(|index| index.to_string()) data-drop=line
        >
            <button
                type="button" class="details-grip"
                aria-label=tf!("Move {}. Use the up and down arrows.", "Déplacer {}. Utilisez les flèches haut et bas.", item.label())
                on:pointerdown=on_down on:pointermove=on_move on:pointerup=on_up
                on:pointercancel=move |_| drag.set(None) on:keydown=on_key
            >
                <Glyph icon=Icon::GripVertical/>
            </button>
            <div class="details-content">{content}</div>
        </div>
    }
}

/// The blocks that have something to show, from top to bottom, with their edges.
fn drawn(card: NodeRef<html::Section>) -> Vec<(DetailsItem, f64, f64)> {
    let found = card
        .get_untracked()
        .and_then(|card| card.query_selector_all("[data-block]").ok());
    let Some(found) = found else {
        return Vec::new();
    };
    (0..found.length())
        .filter_map(|at| found.item(at)?.dyn_into::<web_sys::Element>().ok())
        .filter_map(|block| {
            let index: usize = block.get_attribute("data-block")?.parse().ok()?;
            let edges = block.get_bounding_client_rect();
            let item = *DetailsItem::ALL.get(index)?;
            (edges.height() > 0.0).then(|| (item, edges.top(), edges.bottom()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{closest, moved, units};
    use crate::prefs::DetailsItem::{self, *};

    #[test]
    fn families_stay_together() {
        assert_eq!(units(&[]), Vec::<Vec<DetailsItem>>::new());
        assert_eq!(
            units(&[Workspace, OpenIn, Branch, Changes, Lineage, Tasks, Scripts]),
            [
                vec![Workspace, OpenIn],
                vec![Branch, Changes],
                vec![Lineage],
                vec![Tasks],
                vec![Scripts]
            ]
        );
    }

    #[test]
    fn a_block_takes_the_place_of_another() {
        let order = DetailsItem::ALL;
        let next = moved(order, Workspace, Scripts);
        assert_eq!(next[..3], [OpenIn, Scripts, Workspace]);
        let next = moved(order, Context, Workspace);
        assert_eq!(next[..2], [Context, Workspace]);
        assert_eq!(next.len(), order.len());
        // Back to the first order.
        assert_eq!(moved(&next, Context, Usage), []);
        assert_eq!(moved(order, Tasks, Tasks), []);
        assert_eq!(moved(&[Tasks], Usage, Tasks), [Tasks]);
    }

    #[test]
    fn a_block_lands_on_the_closest() {
        assert_eq!(closest(&[], 3.0), None);
        let blocks = [(Workspace, 0.0, 10.0), (Branch, 10.0, 60.0)];
        assert_eq!(closest(&blocks, -50.0), Some(Workspace));
        assert_eq!(closest(&blocks, 19.0), Some(Workspace));
        assert_eq!(closest(&blocks, 21.0), Some(Branch));
        assert_eq!(closest(&blocks, 900.0), Some(Branch));
    }
}
