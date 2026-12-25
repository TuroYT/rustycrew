//! The parts of a conversation, drawn only near the visible part. The others keep their place
//! with the height they had, or a guess, so that a conversation of thousands of rows costs as
//! much as a short one.

use super::chat::{Block, Chat, Shown};
use leptos::html;
use leptos::prelude::*;

/// Letters on a line of an answer, about.
const LINE: usize = 90;
/// Height of a line of text, and of a part that has only one with the space around.
const LINE_HEIGHT: f64 = 23.0;
const SMALL: f64 = 32.0;

/// Height of a text that was never drawn, in pixels.
fn text_height(text: &str) -> f64 {
    let lines: usize = text.lines().map(|line| line.len() / LINE + 1).sum();
    lines as f64 * LINE_HEIGHT
}

fn guess(shown: &Shown) -> f64 {
    let text = match shown {
        Shown::Row(row) => row.text.with_untracked(|text| text_height(text)),
        _ => 0.0,
    };
    SMALL + text
}

/// The reader is doing something in it, or selected some of it.
fn is_in_use(part: &web_sys::Element) -> bool {
    crate::ui::focused().is_some_and(|focused| part.contains(Some(&focused)))
        || selection().is_some_and(|selection| touches(&selection, part))
}

/// What is selected on the page, unless it is nothing.
fn selection() -> Option<web_sys::Selection> {
    let selection = window().get_selection().ok()??;
    (!selection.is_collapsed()).then_some(selection)
}

fn touches(selection: &web_sys::Selection, part: &web_sys::Element) -> bool {
    selection
        .contains_node_with_allow_partial_containment(part, true)
        .unwrap_or(false)
}

/// Copying takes what is on the page: draws all that is selected.
pub fn draw_selected(chat: Chat) {
    crate::ui::on_selection_change(move || {
        if let Some(selection) = selection() {
            chat.lazy.call(|part| touches(&selection, part));
        }
    });
}

/// The place of a part, and the part when it is near.
#[component]
pub fn Part(block: Block, draw: fn(Block) -> AnyView) -> impl IntoView {
    let chat = Chat::expect();
    let node = NodeRef::<html::Div>::new();
    let is_drawn = RwSignal::new(false);
    let height = StoredValue::new(guess(&block.shown));
    // What was opened in it is not remembered elsewhere.
    let pressed = StoredValue::new(false);
    let id = chat.lazy.follow(node, move |near, part| {
        if is_drawn.try_get_untracked() != Some(!near) {
            return;
        }
        if near {
            chat.scroller.will_draw(part);
            is_drawn.set(true);
            chat.drawn.notify();
            return;
        }
        let now = part.get_bounding_client_rect().height();
        // No height: nothing to show yet, or the whole conversation is hidden.
        if now > 0.0 && !pressed.get_value() && !is_in_use(part) {
            height.set_value(now);
            is_drawn.set(false);
        }
    });
    let (class, key) = (block.class(), block.key.clone());
    view! {
        <div
            class=class class:far=move || !is_drawn.get()
            data-part=key data-block=id node_ref=node
            style:height=move || (!is_drawn.get()).then(|| format!("{}px", height.get_value()))
            on:click=move |_| pressed.set_value(true)
        >
            {move || is_drawn.get().then(|| draw(block.clone()))}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_as_tall_as_its_lines() {
        assert_eq!(text_height(""), 0.0);
        assert_eq!(text_height("a"), LINE_HEIGHT);
        assert_eq!(text_height(&"a".repeat(LINE - 1)), LINE_HEIGHT);
        assert_eq!(text_height(&"a".repeat(LINE)), 2.0 * LINE_HEIGHT);
        assert_eq!(text_height("a\n\nb"), 3.0 * LINE_HEIGHT);
    }
}
