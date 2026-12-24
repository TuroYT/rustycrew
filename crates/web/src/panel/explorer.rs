//! The list of files beside the changes or beside a file, and the line that resizes it.

use crate::ui::float::on_resize;
use crate::ui::{Axis, Splitter};
use leptos::html;
use leptos::prelude::*;

pub const DEFAULT_WIDTH: f64 = 256.0;
const MIN_WIDTH: f64 = 160.0;
const MAX_WIDTH: f64 = 560.0;
/// Always left to what the list is beside.
const MIN_BESIDE: f64 = 256.0;

/// The largest width in a row this wide.
fn largest(row: f64) -> f64 {
    (row - MIN_BESIDE).clamp(MIN_WIDTH, MAX_WIDTH)
}

#[component]
pub fn Explorer(
    /// The element that holds the list and what it is beside.
    row: NodeRef<html::Div>,
    /// Such as `Resize Changes files`.
    label: &'static str,
    /// As the user left it.
    #[prop(into)]
    width: Signal<f64>,
    /// Called while dragging.
    #[prop(into)]
    on_resize_to: Callback<f64>,
    /// Called once the width is final.
    #[prop(into)]
    on_done: Callback<()>,
    children: Children,
) -> impl IntoView {
    let max = RwSignal::new(MAX_WIDTH);
    on_resize(row, move || {
        if let Some(Some(row)) = row.try_get_untracked() {
            let _ = max.try_set(largest(f64::from(row.client_width())));
        }
    });
    let shown = Signal::derive(move || width.get().clamp(MIN_WIDTH, max.get()));
    view! {
        <div class="explorer" style:width=move || format!("{}px", shown.get())>
            <Splitter
                axis=Axis::Horizontal after=true label size=shown min=MIN_WIDTH max
                default=DEFAULT_WIDTH on_resize=on_resize_to on_done
            />
            <div class="explorer-body">{children()}</div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_beside_keeps_its_room() {
        assert_eq!(largest(540.0), 284.0);
        assert_eq!(largest(2_000.0), MAX_WIDTH);
        assert_eq!(largest(300.0), MIN_WIDTH);
        assert_eq!(largest(0.0), MIN_WIDTH);
    }
}
