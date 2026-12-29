//! Images of a message or a tool, and the viewer that enlarges them. Styles:
//! `styles/thread.css`.

use crate::ui::{Dialog, Icon, IconButton, Kind};
use leptos::prelude::*;
use rustycrew_i18n::t;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    /// `None` while it loads, see [`crate::net::Net::picture`].
    pub url: Signal<Option<String>>,
    pub name: String,
}

/// Images laid out by how many there are, see `.pictures-1` to `.pictures-many`.
#[component]
pub fn Pictures(pictures: Vec<Picture>) -> impl IntoView {
    let class = match pictures.len() {
        n @ 1..=3 => format!("pictures pictures-{n}"),
        _ => "pictures pictures-many".to_owned(),
    };
    let open = RwSignal::new(None::<usize>);
    let thumbs = pictures
        .iter()
        .enumerate()
        .map(|(at, picture)| {
            let label = t!(
                format!("Preview {}", picture.name),
                format!("Aperçu de {}", picture.name)
            );
            view! {
                <button type="button" aria-label=label on:click=move |_| open.set(Some(at))>
                    <img src=picture.url alt=picture.name.clone() loading="lazy"/>
                </button>
            }
        })
        .collect_view();
    let pictures = StoredValue::new(pictures);
    view! {
        <div class=class>{thumbs}</div>
        <Show when=move || open.get().is_some()>
            <Viewer pictures=pictures.get_value() open/>
        </Show>
    }
}

/// The place `by` steps further, going round.
fn step(at: usize, by: isize, count: usize) -> usize {
    let count = count.max(1) as isize;
    (at as isize + by).rem_euclid(count).unsigned_abs()
}

#[component]
fn Viewer(pictures: Vec<Picture>, open: RwSignal<Option<usize>>) -> impl IntoView {
    let count = pictures.len();
    let pictures = StoredValue::new(pictures);
    let at = move || open.get().unwrap_or_default().min(count.saturating_sub(1));
    let picture = move || pictures.with_value(|pictures| pictures.get(at()).cloned());
    let go = move |by| open.update(|open| *open = open.map(|at| step(at, by, count)));
    let title = Signal::derive(move || {
        let name = picture().map(|picture| picture.name).unwrap_or_default();
        if count > 1 {
            t!(
                format!("{name} ({} of {count})", at() + 1),
                format!("{name} ({} sur {count})", at() + 1)
            )
        } else {
            name
        }
    });
    let on_key = move |event: web_sys::KeyboardEvent| {
        let by = match event.key().as_str() {
            "ArrowLeft" => -1,
            "ArrowRight" => 1,
            _ => return,
        };
        event.prevent_default();
        go(by);
    };
    view! {
        <Dialog title size="large" on_close=move |()| open.set(None)>
            <div class="viewer" tabindex="0" autofocus on:keydown=on_key>
                {move || picture().map(|picture| view! { <img src=picture.url alt=picture.name/> })}
                {(count > 1).then(|| view! {
                    <span class="viewer-back">
                        <IconButton icon=Icon::ChevronLeft label=t!("Previous image", "Image précédente") kind=Kind::Floating on:click=move |_| go(-1)/>
                    </span>
                    <span class="viewer-next">
                        <IconButton icon=Icon::ChevronRight label=t!("Next image", "Image suivante") kind=Kind::Floating on:click=move |_| go(1)/>
                    </span>
                })}
            </div>
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_viewer_goes_round() {
        assert_eq!(step(0, -1, 3), 2);
        assert_eq!(step(2, 1, 3), 0);
        assert_eq!(step(1, 1, 3), 2);
        assert_eq!(step(0, 1, 1), 0);
        assert_eq!(step(0, 1, 0), 0);
    }
}
