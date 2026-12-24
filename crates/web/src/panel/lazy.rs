//! Long lists in blocks that only exist near the visible part, so that a diff of tens of
//! thousands of lines costs as much as one of a few hundred.

use crate::ui::unique;
use leptos::children::ViewFn;
use leptos::html;
use leptos::prelude::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::{JsCast, closure::Closure};
use web_sys::{IntersectionObserver, IntersectionObserverEntry, IntersectionObserverInit};

/// How far around the visible part blocks are kept, in pixels.
const MARGIN: f64 = 900.0;
const ATTRIBUTE: &str = "data-block";

#[derive(Clone, Copy)]
struct State {
    near: RwSignal<bool>,
    /// Measured when the block leaves, to keep its place.
    height: RwSignal<f64>,
}

type Blocks = Rc<RefCell<HashMap<String, State>>>;

struct Watch {
    root: web_sys::HtmlDivElement,
    observer: IntersectionObserver,
    blocks: Blocks,
    _callback: Closure<dyn Fn(js_sys::Array)>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.observer.disconnect();
    }
}

/// Watches the blocks of one scrolling element.
#[derive(Clone, Copy)]
pub struct Lazy {
    /// The element that scrolls.
    pub root: NodeRef<html::Div>,
    watch: StoredValue<Option<Rc<Watch>>, LocalStorage>,
}

impl Lazy {
    pub fn new() -> Self {
        Self {
            root: NodeRef::new(),
            watch: StoredValue::new_local(None),
        }
    }

    fn watch(&self) -> Option<Rc<Watch>> {
        let root = self.root.get_untracked()?;
        // The element may have been taken away and another one put in its place.
        let known = self.watch.get_value();
        if let Some(watch) = known.filter(|watch| watch.root.is_same_node(Some(&root))) {
            return Some(watch);
        }
        let blocks = Blocks::default();
        let known = blocks.clone();
        let callback = Closure::<dyn Fn(js_sys::Array)>::new(move |entries: js_sys::Array| {
            for entry in entries.iter() {
                moved(&known, &entry.unchecked_into());
            }
        });
        let options = IntersectionObserverInit::new();
        options.set_root(Some(&root));
        options.set_root_margin(&format!("{MARGIN}px 0px"));
        let observer =
            IntersectionObserver::new_with_options(callback.as_ref().unchecked_ref(), &options)
                .ok()?;
        let watch = Rc::new(Watch {
            root,
            observer,
            blocks,
            _callback: callback,
        });
        self.watch.set_value(Some(watch.clone()));
        Some(watch)
    }
}

fn moved(blocks: &Blocks, entry: &IntersectionObserverEntry) {
    let target = entry.target();
    let state = target
        .get_attribute(ATTRIBUTE)
        .and_then(|id| blocks.borrow().get(&id).copied());
    let Some(state) = state else { return };
    let near = entry.is_intersecting();
    if state.near.try_get_untracked() == Some(!near) {
        if !near {
            state.height.set(target.get_bounding_client_rect().height());
        }
        state.near.set(near);
    }
}

fn is_near(root: &web_sys::Element, node: &web_sys::Element) -> bool {
    let (root, node) = (
        root.get_bounding_client_rect(),
        node.get_bounding_client_rect(),
    );
    node.bottom() > root.top() - MARGIN && node.top() < root.bottom() + MARGIN
}

/// Part of a long list, mounted while it is near the visible part of `lazy.root`.
#[component]
pub fn Block(
    lazy: Lazy,
    /// Height in pixels until it has been shown once.
    #[prop(optional)]
    height: usize,
    /// Shown away from the visible part instead of nothing. Its height must be the same.
    #[prop(optional, into)]
    far: Option<ViewFn>,
    children: ChildrenFn,
) -> impl IntoView {
    let node = NodeRef::<html::Div>::new();
    let id = StoredValue::new(unique().to_string());
    let far = StoredValue::new(far);
    let is_empty = far.with_value(Option::is_none);
    let state = State {
        near: RwSignal::new(false),
        height: RwSignal::new(height as f64),
    };
    Effect::new(move || {
        let (Some(node), Some(watch)) = (node.get(), lazy.watch()) else {
            return;
        };
        // The observer answers a frame late, which would show an empty block.
        if is_near(&watch.root, &node) {
            state.near.set(true);
        }
        watch.blocks.borrow_mut().insert(id.get_value(), state);
        watch.observer.observe(&node);
    });
    on_cleanup(move || {
        let watch = lazy.watch.try_get_value().flatten();
        if let (Some(watch), Some(id)) = (watch, id.try_get_value()) {
            watch.blocks.borrow_mut().remove(&id);
            if let Some(Some(node)) = node.try_get_untracked() {
                watch.observer.unobserve(&node);
            }
        }
    });
    view! {
        <div
            node_ref=node data-block=id.get_value()
            style:height=move || {
                (is_empty && !state.near.get()).then(|| format!("{}px", state.height.get()))
            }
        >
            {move || if state.near.get() {
                Some(children())
            } else {
                far.with_value(|far| far.as_ref().map(ViewFn::run))
            }}
        </div>
    }
}
