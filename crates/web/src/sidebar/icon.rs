//! The picture of a project: the icon found in its folder, else its initials.

use crate::app::use_app;
use crate::ui::{Glyph, Icon};
use leptos::prelude::*;
use rustycrew_proto::ProjectId;
use std::cell::RefCell;
use std::collections::HashMap;

/// Colours of the initials, on a light and on a dark background.
const COLOURS: [(&str, &str); 18] = [
    ("#4a5565", "#99a1af"),
    ("#e7000b", "#ff6467"),
    ("#f54900", "#ff8904"),
    ("#e17100", "#ffb900"),
    ("#d08700", "#fdc700"),
    ("#5ea500", "#9ae600"),
    ("#00a63e", "#05df72"),
    ("#009966", "#00d492"),
    ("#009689", "#00d5be"),
    ("#0092b8", "#00d3f2"),
    ("#0084d1", "#00bcff"),
    ("#155dfc", "#51a2ff"),
    ("#4f39f6", "#7c86ff"),
    ("#7f22fe", "#a684ff"),
    ("#9810fa", "#c27aff"),
    ("#c800de", "#ed6aff"),
    ("#e60076", "#fb64b6"),
    ("#ec003f", "#ff637e"),
];

/// The colour of a name, always the same one.
fn colour(name: &str) -> (&'static str, &'static str) {
    let seed = name.trim().to_lowercase();
    let seed = if seed.is_empty() { "project" } else { &seed };
    let index = seed
        .chars()
        .fold(0, |index, c| (index * 31 + c as usize) % COLOURS.len());
    COLOURS[index]
}

/// Ideographs, kana and hangul: one of them is a mark already.
fn stands_alone(c: char) -> bool {
    matches!(c as u32, 0x1100..=0x11FF | 0x3005..=0x30FF | 0x3130..=0x318F | 0x3400..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF)
}

fn upper(c: char) -> char {
    c.to_uppercase().next().unwrap_or(c)
}

/// One or two letters for a name: `Paseo` is PO, `Auto Monogram` AM, `web2 app` W2.
fn initials(name: &str) -> String {
    let mut words = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty());
    let Some(word) = words.next() else {
        return "PR".into();
    };
    let first = word.chars().next().unwrap_or('P');
    if stands_alone(first) {
        return first.to_string();
    }
    let digit = word.chars().skip(1).find(char::is_ascii_digit);
    let second = digit
        .or_else(|| words.next_back().and_then(|word| word.chars().next()))
        .or_else(|| word.chars().next_back())
        .unwrap_or(first);
    [upper(first), upper(second)].iter().collect()
}

/// Whether the server has a picture for a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Found {
    /// Asked, no answer yet.
    Unknown,
    Yes,
    No,
}

/// One answer for every place that shows the project.
fn found(id: &ProjectId) -> ArcRwSignal<Found> {
    thread_local! {
        static FOUND: RefCell<HashMap<ProjectId, ArcRwSignal<Found>>> = RefCell::default();
    }
    FOUND.with(|all| {
        let mut all = all.borrow_mut();
        let known = all.entry(id.clone());
        known
            .or_insert_with(|| {
                ArcRwSignal::new(match crate::router::ONE_PAGE {
                    true => Found::No,
                    false => Found::Unknown,
                })
            })
            .clone()
    })
}

/// 16 pixels, unless `--project-icon` says otherwise. The name next to it says the rest.
#[component]
pub fn ProjectIcon(id: ProjectId) -> impl IntoView {
    let app = use_app();
    if app.shell.is_scratch_untracked(&id) {
        return view! {
            <span class="project-icon" aria-hidden="true"><Glyph icon=Icon::MessageSquareDashed/></span>
        }
        .into_any();
    }
    let source = format!("/api/projects/{}/icon", crate::router::encode(id.as_str()));
    let found = RwSignal::from(found(&id));
    let name = Memo::new(move |_| app.shell.project(&id).map(|p| p.name).unwrap_or_default());
    let monogram = move || {
        let (light, dark) = name.with(|name| colour(name));
        let letters = name.with(|name| initials(name));
        let width = if letters.chars().count() == 1 {
            "6"
        } else {
            "12"
        };
        view! {
            <svg viewBox="0 0 16 16" style:color=format!("light-dark({light}, {dark})")>
                <text x="8" y="10.8" textLength=width lengthAdjust="spacingAndGlyphs">{letters}</text>
            </svg>
        }
    };
    let picture = move |hidden: bool| {
        view! {
            <img
                src=source.clone() alt="" hidden=hidden
                on:load=move |_| found.set(Found::Yes)
                on:error=move |_| found.set(Found::No)
            />
        }
    };
    view! {
        <span class="project-icon" aria-hidden="true">
            {move || match found.get() {
                Found::Yes => picture(false).into_any(),
                Found::No => monogram().into_any(),
                Found::Unknown => view! { {monogram()} {picture(true)} }.into_any(),
            }}
        </span>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_of_any_name() {
        for (name, expected) in [
            ("Paseo", "PO"),
            ("OpenLess", "OS"),
            ("Auto Monogram", "AM"),
            ("web2 app", "W2"),
            ("demo2", "D2"),
            ("Café Ünïcode", "CÜ"),
            ("one-two-three", "OT"),
            ("x", "XX"),
            ("健康顾问", "健"),
            ("건강 상담", "건"),
            ("", "PR"),
            (" -- ", "PR"),
            ("ßa", "SA"),
        ] {
            assert_eq!(initials(name), expected, "{name}");
        }
    }

    #[test]
    fn a_name_keeps_its_colour() {
        // The one of the reference picture.
        assert_eq!(colour("demo2"), COLOURS[3]);
        assert_eq!(colour(" Demo2 "), COLOURS[3]);
        assert_eq!(colour(""), colour("project"));
    }
}
