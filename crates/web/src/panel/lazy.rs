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
pub const MARGIN: f64 = 900.0;
pub const ATTRIBUTE: &str = "data-block";

/// Told whether a block is near the visible part.
type Moved = Rc<dyn Fn(bool, &web_sys::Element)>;

struct Watched {
    node: web_sys::Element,
    moved: Moved,
}

type Blocks = Rc<RefCell<HashMap<String, Watched>>>;

struct Watch {
    root: web_sys::HtmlDivElement,
    observer: IntersectionObserver,
    blocks: Blocks,
    /// Those that came since the last look.
    new: RefCell<Vec<(web_sys::Element, Moved)>>,
    _callback: Closure<dyn Fn(js_sys::Array)>,
}

impl Watch {
    /// Tells a new block that it is near, before the next frame: the observer answers a
    /// frame late, which would show an empty block. All places are read before anything is
    /// drawn, or each block of a list would have the page laid out again.
    fn greet(
        self: &Rc<Self>,
        node: web_sys::Element,
        moved: Moved,
        placed: StoredValue<Option<Callback<()>>>,
    ) {
        self.new.borrow_mut().push((node, moved));
        if self.new.borrow().len() > 1 {
            return;
        }
        let watch = self.clone();
        queue_microtask(move || {
            if let Some(placed) = placed.try_get_value().flatten() {
                placed.run(());
            }
            let mut new = watch.new.take();
            new.retain(|(node, _)| is_near(&watch.root, node));
            for (node, moved) in new {
                moved(true, &node);
            }
        });
    }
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
    /// Puts the view back in place when blocks came, before looking which ones are near.
    placed: StoredValue<Option<Callback<()>>>,
}

impl Default for Lazy {
    fn default() -> Self {
        Self::of(NodeRef::new())
    }
}

impl Lazy {
    pub fn of(root: NodeRef<html::Div>) -> Self {
        Self {
            root,
            watch: StoredValue::new_local(None),
            placed: StoredValue::new(None),
        }
    }

    /// Blocks that come above the view push it down until `run` has put it back.
    pub fn on_new_blocks(self, run: impl Fn() + Send + Sync + 'static) {
        self.placed.set_value(Some(Callback::new(move |()| run())));
    }

    /// Tells `moved` that `node` is near, now or later, and each time that changes, until
    /// the calling component is unmounted. The element carries the name this returns in
    /// [`ATTRIBUTE`].
    pub fn follow(
        self,
        node: NodeRef<html::Div>,
        moved: impl Fn(bool, &web_sys::Element) + 'static,
    ) -> String {
        let id = unique().to_string();
        let moved: Moved = Rc::new(moved);
        let name = id.clone();
        Effect::new(move || {
            let (Some(node), Some(watch)) = (node.get(), self.watch()) else {
                return;
            };
            watch.greet(node.clone().into(), moved.clone(), self.placed);
            watch.observer.observe(&node);
            let watched = Watched {
                node: node.into(),
                moved: moved.clone(),
            };
            watch.blocks.borrow_mut().insert(name.clone(), watched);
        });
        let name = id.clone();
        on_cleanup(move || {
            let Some(watch) = self.watch.try_get_value().flatten() else {
                return;
            };
            let gone = watch.blocks.borrow_mut().remove(&name);
            if let Some(gone) = gone {
                watch.observer.unobserve(&gone.node);
            }
        });
        id
    }

    /// Calls near what is near already, for a view that just jumped somewhere else: the
    /// observer answers a frame late.
    pub fn catch_up(self) {
        if let Some(root) = self.root.get_untracked() {
            self.call(|node| is_near(&root, node));
        }
    }

    /// Has the blocks that match told that they are near.
    pub fn call(self, wanted: impl Fn(&web_sys::Element) -> bool) {
        let Some(watch) = self.watch() else { return };
        let called: Vec<(web_sys::Element, Moved)> = watch
            .blocks
            .borrow()
            .values()
            .filter(|block| wanted(&block.node))
            .map(|block| (block.node.clone(), block.moved.clone()))
            .collect();
        for (node, moved) in called {
            moved(true, &node);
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
            new: RefCell::default(),
            _callback: callback,
        });
        self.watch.set_value(Some(watch.clone()));
        Some(watch)
    }
}

fn moved(blocks: &Blocks, entry: &IntersectionObserverEntry) {
    let target = entry.target();
    let moved = target
        .get_attribute(ATTRIBUTE)
        .and_then(|id| Some(blocks.borrow().get(&id)?.moved.clone()));
    if let Some(moved) = moved {
        moved(entry.is_intersecting(), &target);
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
    let far = StoredValue::new(far);
    let is_empty = far.with_value(Option::is_none);
    let is_shown = RwSignal::new(false);
    // Measured when the block leaves, to keep its place.
    let height = RwSignal::new(height as f64);
    let id = lazy.follow(node, move |near, node| {
        if is_shown.try_get_untracked() == Some(!near) {
            if !near {
                height.set(node.get_bounding_client_rect().height());
            }
            is_shown.set(near);
        }
    });
    view! {
        <div
            node_ref=node data-block=id
            style:height=move || {
                (is_empty && !is_shown.get()).then(|| format!("{}px", height.get()))
            }
        >
            {move || if is_shown.get() {
                Some(children())
            } else {
                far.with_value(|far| far.as_ref().map(ViewFn::run))
            }}
        </div>
    }
}
