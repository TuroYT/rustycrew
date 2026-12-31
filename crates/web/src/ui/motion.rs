//! Movement: things that change place slide there, things that go away fade out behind what
//! takes their place.
//!
//! The page takes its new shape at once, then what moved is drawn from where it was and
//! brought back to its place. The browser lays out a single time, and its compositor plays
//! the rest even while the page is busy. Something that is still moving goes on from where it
//! is, as fast as it goes. `DESIGN.md` says what may move.

use js_sys::{Array, Function, Object, Reflect};
use leptos::prelude::*;
use std::cell::{Cell, RefCell};
use std::f64::consts::TAU;
use std::time::Duration;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use web_sys::{Element, HtmlElement};

/// How long a spring plays, in milliseconds. `--spring-time` in `styles/tokens.css`.
const TIME: f64 = 350.0;
/// How long what moves is on its way.
pub const FLIGHT: Duration = Duration::from_millis(TIME as u64);
/// The steps of a spring. The browser draws straight lines between them.
const STEPS: u32 = 24;
/// How long something that goes away is still seen. `--leave` in `styles/tokens.css`.
const LEAVE: Duration = Duration::from_millis(120);
/// A press says what a dialog came from this long.
const PRESS_LASTS: f64 = 600.0;
/// Closer than this to its place, something is there.
const CLOSE: f64 = 0.5;

/// Whether things may change place. Not when the user asked for less movement, here or in
/// the settings of their system.
pub fn moves() -> bool {
    document()
        .document_element()
        .is_some_and(|root| !root.has_attribute("data-motion"))
}

/// Whether things may fade.
fn fades() -> bool {
    document()
        .document_element()
        .is_some_and(|root| root.get_attribute("data-motion").as_deref() != Some("off"))
}

/// A spring that pulls something to its place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    /// Seconds it takes to get there, about.
    response: f64,
    /// At 1 it stops at its place, under 1 it goes a little past it.
    damping: f64,
}

impl Spring {
    /// What opens, closes or gives way. `--spring` in `styles/tokens.css`.
    pub const MOVE: Self = Self {
        response: 0.28,
        damping: 1.0,
    };
    /// What a finger threw.
    pub const THROW: Self = Self {
        response: 0.3,
        damping: 0.82,
    };

    /// How far from its place and how fast something is, `seconds` after it was let go at
    /// `from` with `speed`.
    fn at(self, from: f64, speed: f64, seconds: f64) -> (f64, f64) {
        let pull = TAU / self.response;
        if self.damping >= 1.0 {
            let slope = speed + pull * from;
            let fade = (-pull * seconds).exp();
            let left = from + slope * seconds;
            return (left * fade, (slope - pull * left) * fade);
        }
        let brake = self.damping * pull;
        let turn = pull * (1.0 - self.damping * self.damping).sqrt();
        let side = (speed + brake * from) / turn;
        let fade = (-brake * seconds).exp();
        let (sin, cos) = (turn * seconds).sin_cos();
        (
            fade * (from * cos + side * sin),
            fade * ((side * turn - brake * from) * cos - (from * turn + brake * side) * sin),
        )
    }

    /// The way back to its place, in even steps. It ends there exactly.
    fn way(self, from: f64, speed: f64) -> Vec<f64> {
        let (rest, _) = self.at(from, speed, TIME / 1000.0);
        (0..=STEPS)
            .map(|step| {
                let part = f64::from(step) / f64::from(STEPS);
                self.at(from, speed, part * TIME / 1000.0).0 - rest * part
            })
            .collect()
    }
}

/// Something on its way to its place.
struct Run {
    id: u64,
    element: HtmlElement,
    from: (f64, f64),
    speed: (f64, f64),
    spring: Spring,
    start: f64,
    animation: JsValue,
}

thread_local! {
    static RUNS: RefCell<Vec<Run>> = const { RefCell::new(Vec::new()) };
    static PRESS: Cell<Option<(f64, f64, f64)>> = const { Cell::new(None) };
}

fn now() -> f64 {
    js_sys::Date::now()
}

/// `element.animate(…)`, without adding a part of `web-sys` for this alone.
pub fn animate(
    element: &HtmlElement,
    property: &str,
    steps: &[String],
    lasts: f64,
) -> Result<JsValue, JsValue> {
    let frames = Object::new();
    let values: Array = steps.iter().map(JsValue::from).collect();
    Reflect::set(&frames, &property.into(), &values)?;
    let timing = Object::new();
    Reflect::set(&timing, &"duration".into(), &lasts.into())?;
    // The first step holds until the animation starts. A browser busy drawing can date the
    // start after the frame it is on, and would show that frame without the animation: the
    // element at its place, before it comes there.
    Reflect::set(&timing, &"fill".into(), &"backwards".into())?;
    let animate: Function = Reflect::get(element, &"animate".into())?.dyn_into()?;
    animate.call2(element, &frames, &timing)
}

fn cancel(animation: &JsValue) {
    let cancel = Reflect::get(animation, &"cancel".into());
    if let Ok(Ok(cancel)) = cancel.map(JsCast::dyn_into::<Function>) {
        let _ = cancel.call0(animation);
    }
}

/// Has what was just added to the page open downwards, as one, along with what gives way to
/// it.
pub fn unfold(added: &[HtmlElement]) {
    let boxes: Vec<(f64, f64)> = added
        .iter()
        .map(|element| {
            let rect = element.get_bounding_client_rect();
            (rect.top(), rect.bottom())
        })
        .collect();
    let left = Spring::MOVE.way(1.0, 0.0);
    for (element, hidden) in added.iter().zip(hidden_below(&boxes, &left)) {
        let clips: Vec<String> = hidden
            .iter()
            .map(|below| format!("inset(0 -100vw {below:.1}px -100vw)"))
            .collect();
        // A browser without it shows the element whole.
        let _ = animate(element, "clipPath", &clips, TIME);
        let _ = animate(element, "opacity", &["0".into(), "1".into()], TIME / 2.0);
    }
}

/// How much of the end of each box, given by its top and bottom, is still under the edge that
/// goes down over all of them, for each share of its way that is left.
fn hidden_below(boxes: &[(f64, f64)], left: &[f64]) -> Vec<Vec<f64>> {
    let start = boxes.iter().map(|at| at.0).fold(f64::INFINITY, f64::min);
    let end = boxes.iter().map(|at| at.1).fold(start, f64::max);
    let hidden = |&(top, bottom): &(f64, f64)| {
        let under = |left: &f64| bottom - (end - (end - start) * left);
        left.iter()
            .map(|left| under(left).clamp(0.0, (bottom - top).max(0.0)))
            .collect()
    };
    boxes.iter().map(hidden).collect()
}

/// Has a number that was just changed come from the side it grew from.
fn roll(element: &HtmlElement, up: bool) {
    let from = if up { 0.6 } else { -0.6 };
    let steps: Vec<String> = Spring::MOVE
        .way(from, 0.0)
        .iter()
        .map(|left| format!("0 {left:.3}em"))
        .collect();
    let _ = animate(element, "translate", &steps, TIME);
    let _ = animate(element, "opacity", &["0".into(), "1".into()], TIME / 2.0);
}

/// A number that rolls to its new value. Not the first time it is seen.
#[component]
pub fn Rolling(
    #[prop(into)] value: Signal<u32>,
    /// How it is written.
    text: fn(u32) -> String,
) -> impl IntoView {
    let node = NodeRef::<leptos::html::Span>::new();
    Effect::new(move |before: Option<u32>| {
        let now = value.get();
        if let Some(before) = before.filter(|before| *before != now)
            && moves()
            && let Some(node) = node.get_untracked()
        {
            roll(&node, now > before);
        }
        now
    });
    view! { <span class="rolling" node_ref=node>{move || text(value.get())}</span> }
}

/// Puts an element at its place at once. Returns how fast it was going, in pixels a second.
fn halt(element: &Element) -> (f64, f64) {
    let run = RUNS.with_borrow_mut(|runs| {
        let at = runs
            .iter()
            .position(|run| run.element.is_same_node(Some(element)))?;
        Some(runs.swap_remove(at))
    });
    let Some(run) = run else {
        return (0.0, 0.0);
    };
    cancel(&run.animation);
    let seconds = (now() - run.start) / 1000.0;
    let speed = |from, speed| run.spring.at(from, speed, seconds).1;
    (
        speed(run.from.0, run.speed.0),
        speed(run.from.1, run.speed.1),
    )
}

/// How far under its place an element is drawn while it is on its way there.
fn shift_of(element: &Element) -> f64 {
    let moves = RUNS.with_borrow(|runs| {
        let mut all = runs.iter();
        all.any(|run| run.element.is_same_node(Some(element)))
    });
    if !moves {
        return 0.0;
    }
    let style = window().get_computed_style(element).ok().flatten();
    style
        .and_then(|style| style.get_property_value("translate").ok())
        .map_or(0.0, |translate| down_of(&translate))
}

/// The second length of a `translate`: `none`, `4px`, `4px 12.5px`.
fn down_of(translate: &str) -> f64 {
    let down = translate.split_whitespace().nth(1);
    down.and_then(|down| down.strip_suffix("px")?.parse().ok())
        .unwrap_or(0.0)
}

/// The top and bottom of the place of an element on the screen, where it may still be going.
/// The layout knows nothing of what moves: what is measured to scroll must not either.
pub fn at_rest(element: &Element) -> (f64, f64) {
    let rect = element.get_bounding_client_rect();
    let shift = shift_of(element);
    (rect.top() - shift, rect.bottom() - shift)
}

/// Brings an element to its place from `from` pixels away, where it is going at `speed`, then
/// calls `then`, unless it was sent elsewhere meanwhile.
pub fn bring(
    element: &HtmlElement,
    from: (f64, f64),
    speed: (f64, f64),
    spring: Spring,
    then: impl FnOnce() + 'static,
) {
    halt(element);
    let is_there = from.0.abs() < CLOSE && from.1.abs() < CLOSE;
    if is_there || !moves() {
        return then();
    }
    let steps: Vec<String> = spring
        .way(from.0, speed.0)
        .into_iter()
        .zip(spring.way(from.1, speed.1))
        .map(|(x, y)| format!("{x:.2}px {y:.2}px")) // not translated
        .collect();
    // Purely for the eye: a browser without it shows everything at its place.
    let Ok(animation) = animate(element, "translate", &steps, TIME) else {
        return then();
    };
    let id = super::unique();
    RUNS.with_borrow_mut(|runs| {
        runs.push(Run {
            id,
            element: element.clone(),
            from,
            speed,
            spring,
            start: now(),
            animation,
        });
    });
    set_timeout(
        move || {
            let run = RUNS.with_borrow_mut(|runs| {
                let at = runs.iter().position(|run| run.id == id)?;
                Some(runs.swap_remove(at))
            });
            if let Some(run) = run {
                then();
                cancel(&run.animation);
            }
        },
        Duration::from_secs_f64(TIME / 1000.0),
    );
}

/// Calls `f` once the page has its new shape, before anyone sees it: after the changes that
/// are on their way, and after the conversation has gone back to the line being read.
pub fn after_layout(f: impl FnOnce() + 'static) {
    let observer = std::rc::Rc::new(RefCell::new(None::<web_sys::ResizeObserver>));
    let own = observer.clone();
    // An observer always reports once, after those created before it.
    let seen = Closure::once_into_js(move || {
        if let Some(observer) = own.borrow_mut().take() {
            observer.disconnect();
        }
        f();
    });
    let created = web_sys::ResizeObserver::new(seen.unchecked_ref());
    if let (Ok(created), Some(root)) = (created, document().document_element()) {
        created.observe(&root);
        *observer.borrow_mut() = Some(created);
    }
}

/// The elements that match, in the order of the page.
pub fn all(selector: &str) -> Vec<HtmlElement> {
    document()
        .document_element()
        .map_or_else(Vec::new, |page| matching(&page, selector))
}

/// The elements in `around` that match, in the order of the page.
pub fn matching(around: &Element, selector: &str) -> Vec<HtmlElement> {
    let Ok(found) = around.query_selector_all(selector) else {
        return Vec::new();
    };
    (0..found.length())
        .filter_map(|at| found.item(at)?.dyn_into().ok())
        .collect()
}

/// Along which way things follow the page when it changes shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Along {
    /// Left and right, by the edge of the text.
    X,
    /// Up and down.
    Y,
}

/// Where elements are on the screen, to have them slide from there once the page changed.
pub struct Places {
    along: Along,
    before: Vec<(HtmlElement, f64)>,
}

impl Places {
    pub fn of(elements: Vec<HtmlElement>, along: Along) -> Self {
        let before = if moves() {
            let place = |element: HtmlElement| {
                let at = place(&element, along);
                (element, at)
            };
            elements.into_iter().map(place).collect()
        } else {
            Vec::new()
        };
        Self { along, before }
    }

    /// Has an element come from a place on the screen where something else was.
    pub fn start(&mut self, element: &Element, at: f64) {
        let known = self
            .before
            .iter_mut()
            .find(|(known, _)| **known == *element);
        match (known, element.dyn_ref::<HtmlElement>()) {
            (Some(known), _) => known.1 = at,
            // The page lists it after the others: it is the newest.
            (None, Some(element)) if moves() => self.before.push((element.clone(), at)),
            _ => {}
        }
    }

    /// Slides what moved. Call it from [`after_layout`].
    pub fn play(self) {
        let Self { along, mut before } = self;
        before.retain(|(element, _)| element.is_connected());
        // All reads, then all writes: the page is laid out once.
        let moving: Vec<_> = before
            .iter()
            .map(|(element, _)| moving(element, along))
            .collect();
        let speeds: Vec<_> = moving.iter().map(|element| halt(element)).collect();
        let moved: Vec<f64> = before
            .iter()
            .map(|(element, at)| at - place(element, along))
            .collect();
        let own = own_moves(&moved, |inner, outer| {
            inner != outer && before[outer].0.contains(Some(&before[inner].0))
        });
        for ((element, speed), by) in moving.iter().zip(speeds).zip(own) {
            let (from, speed) = match along {
                Along::X => ((by, 0.0), (speed.0, 0.0)),
                Along::Y => ((0.0, by), (0.0, speed.1)),
            };
            bring(element, from, speed, Spring::MOVE, || ());
        }
    }
}

/// What moves in the place of an element. The conversation goes up and down with the view it
/// scrolls in: the view gets shorter, and would hide the lines that are on their way.
fn moving(element: &HtmlElement, along: Along) -> HtmlElement {
    let view = match along {
        Along::X => None,
        Along::Y => element.parent_element(),
    };
    view.filter(|view| view.class_list().contains("timeline"))
        .and_then(|view| view.dyn_into().ok())
        .unwrap_or_else(|| element.clone())
}

fn place(element: &HtmlElement, along: Along) -> f64 {
    let rect = element.get_bounding_client_rect();
    match along {
        Along::Y => rect.top(),
        Along::X => rect.left() + padding(element),
    }
}

/// Free space at the left of the text of an element.
fn padding(element: &Element) -> f64 {
    let style = window().get_computed_style(element).ok().flatten();
    style
        .and_then(|style| style.get_property_value("padding-left").ok())
        .and_then(|padding| padding.strip_suffix("px")?.parse().ok())
        .unwrap_or(0.0)
}

/// What each element has to move by itself, when those around it take it along.
fn own_moves(moved: &[f64], is_in: impl Fn(usize, usize) -> bool) -> Vec<f64> {
    let nearest = |inner: usize| {
        let around = (0..moved.len()).filter(|&outer| is_in(inner, outer));
        // The page lists what is around before what is inside.
        around.max()
    };
    (0..moved.len())
        .map(|at| moved[at] - nearest(at).map_or(0.0, |outer| moved[outer]))
        .collect()
}

/// Has something that is about to be taken out of the page fade away where it is. What
/// fades is a picture of it, which nothing waits for and nobody can press.
pub fn leave(element: &HtmlElement) {
    let rect = element.get_bounding_client_rect();
    if !fades() || rect.width() == 0.0 || is_under_dialog(element) {
        return;
    }
    let _ = leave_at(element, &rect);
}

/// Whether a dialog that stays open would hide the picture. It is not a layer of its own:
/// the browser works out the style of the whole page each time one opens or closes.
fn is_under_dialog(element: &Element) -> bool {
    let open = all("dialog[open]");
    open.iter()
        .any(|dialog| !dialog.is_same_node(Some(element)))
}

fn leave_at(element: &HtmlElement, rect: &web_sys::DomRect) -> Result<(), JsValue> {
    // Inside the sidebar the same names are other colours.
    let page = element
        .closest("[data-app-sidebar], .app")?
        .or_else(|| document().body().map(Into::into))
        .ok_or(JsValue::NULL)?;
    // An open dialog is only shown where it was: its content moves to a plain box.
    let copy = element.clone_node_with_deep(true)?;
    let ghost = plain_box(&format!("{} ghost", element.class_name()))?;
    if let Some(style) = element.get_attribute("style") {
        ghost.set_attribute("style", &style)?;
    }
    while let Some(child) = copy.first_child() {
        ghost.append_child(&child)?;
    }
    for name in ["id", "autofocus", "data-area", "data-part", "data-layer"] {
        for inner in matching(&ghost, &format!("[{name}]")) {
            inner.remove_attribute(name)?;
        }
    }
    for (name, length) in [
        ("left", rect.left()),
        ("top", rect.top()),
        ("width", rect.width()),
        ("height", rect.height()),
    ] {
        let style = ghost.style();
        style.set_property_with_priority(name, &format!("{length}px"), "important")?;
    }
    if element.tag_name() == "DIALOG" {
        let behind = plain_box("ghost ghost-backdrop")?;
        page.append_child(&behind)?;
    }
    page.append_child(&ghost)?;
    // A list keeps showing the entries it showed.
    let boxes = "[role=listbox], [role=menu], .scroll-fade, .dialog-body";
    let (from, to) = (element.query_selector(boxes)?, ghost.query_selector(boxes)?);
    if let (Some(from), Some(to)) = (from, to) {
        to.set_scroll_top(from.scroll_top());
    }
    ghost.set_scroll_top(element.scroll_top());
    Ok(())
}

/// A box for the eye only, which goes by itself.
fn plain_box(class: &str) -> Result<HtmlElement, JsValue> {
    let made: HtmlElement = document().create_element("div")?.unchecked_into();
    made.set_class_name(class);
    made.set_attribute("aria-hidden", "true")?;
    made.set_attribute("inert", "")?;
    let gone = made.clone();
    set_timeout(move || gone.remove(), LEAVE);
    Ok(made)
}

/// Has the element of a component [`leave`] when the component goes.
pub fn leave_on_cleanup<E>(node: NodeRef<E>)
where
    E: leptos::html::ElementType,
    E::Output: JsCast + Clone + 'static,
{
    on_cleanup(move || {
        if let Some(element) = node.try_get_untracked().flatten() {
            leave(element.unchecked_ref());
        }
    });
}

/// Remembers what the user presses, for what it opens to grow from there. Once for the page.
pub fn watch_presses() {
    let press = window_event_listener(leptos::ev::pointerdown, |event| {
        let at = (f64::from(event.client_x()), f64::from(event.client_y()));
        PRESS.set(Some((at.0, at.1, now())));
    });
    on_cleanup(move || press.remove());
}

/// Has all turning gears step on the same beat. Once for the page.
///
/// A CSS animation starts when its element appears, so gears shown one after the other step at
/// different instants, and the page is drawn again for each: two dozen of them have it drawn at
/// every frame of the screen instead of 8 times a second. From the same starting time, they all
/// change in the same picture.
pub fn keep_in_step() {
    let started = window_event_listener(leptos::ev::animationstart, |event| {
        // `spin` in `styles/base.css`.
        if event.animation_name() == "spin"
            && let Some(target) = event.target()
        {
            from_the_start(&target);
        }
    });
    on_cleanup(move || started.remove());
}

/// Counts the turns of an element from the moment the page was opened.
fn from_the_start(element: &JsValue) -> Option<()> {
    let get: Function = Reflect::get(element, &"getAnimations".into())
        .ok()?
        .dyn_into()
        .ok()?;
    let animations: Array = get.call0(element).ok()?.dyn_into().ok()?;
    for animation in animations.iter() {
        let name = Reflect::get(&animation, &"animationName".into()).ok()?;
        // Another one, which ends, would jump to its end.
        if name.as_string().as_deref() == Some("spin") {
            Reflect::set(&animation, &"startTime".into(), &0.into()).ok()?;
        }
    }
    Some(())
}

/// Has an element in the middle of the screen grow from what was just pressed.
pub fn grow_from_press(element: &HtmlElement) {
    let Some((x, y, at)) = PRESS.get() else {
        return;
    };
    if now() - at > PRESS_LASTS {
        return;
    }
    // Where it is at rest: the box on screen is smaller while it grows.
    let (width, height) = (element.offset_width(), element.offset_height());
    let left = f64::from(element.offset_left());
    let top = f64::from(element.offset_top());
    let origin = grows_from((x - left, y - top), (width.into(), height.into()));
    let _ = element.style().set_property("--origin", &origin);
}

/// The point of a box that something at `at` pulls it from: no farther than its edges.
fn grows_from(at: (f64, f64), size: (f64, f64)) -> String {
    let within = |at: f64, size: f64| at.clamp(0.0, size.max(0.0)).round();
    format!("{}px {}px", within(at.0, size.0), within(at.1, size.1)) // not translated
}

/// The edge of its area that something slides in from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Right,
    Bottom,
}

/// Something that slides in from an edge of the window and back out. It stays in the page
/// until it is out, with the class `leaving`, for which the styles give its place to the rest
/// at once. Opened or closed again on the way, it turns around where it is.
#[derive(Clone, Copy)]
pub struct Slide {
    pub drawn: RwSignal<bool>,
    pub leaving: RwSignal<bool>,
    selector: &'static str,
    edge: Edge,
}

impl Slide {
    /// `selector` finds the element once it is drawn.
    pub fn new(shown: bool, selector: &'static str, edge: Edge) -> Self {
        Self {
            drawn: RwSignal::new(shown),
            leaving: RwSignal::new(false),
            selector,
            edge,
        }
    }

    /// Opens or closes, sliding if `slides`. `around` finds what gives way to it.
    pub fn set(self, shown: bool, slides: bool, around: &str) {
        let was_drawn = self.drawn.get_untracked();
        if !(slides && moves()) {
            self.leaving.set(false);
            self.drawn.set(shown);
            return;
        }
        if !shown && !was_drawn {
            return;
        }
        let along = match self.edge {
            Edge::Right => Along::X,
            Edge::Bottom => Along::Y,
        };
        let places = Places::of(all(around), along);
        let before = self.element().map(|element| self.at(&element));
        self.leaving.set(!shown);
        self.drawn.set(true);
        after_layout(move || {
            places.play();
            let Some(element) = self.element() else {
                return;
            };
            let speed = halt(&element);
            let rect = element.get_bounding_client_rect();
            let from = match (before, self.edge) {
                (Some(before), _) => before - self.at(&element),
                (None, Edge::Right) => rect.width(),
                (None, Edge::Bottom) => rect.height(),
            };
            let (from, speed) = match self.edge {
                Edge::Right => ((from, 0.0), (speed.0, 0.0)),
                Edge::Bottom => ((0.0, from), (0.0, speed.1)),
            };
            bring(&element, from, speed, Spring::MOVE, move || {
                if self.leaving.try_get_untracked() == Some(true) {
                    self.drawn.set(false);
                    self.leaving.set(false);
                }
            });
        });
    }

    fn element(self) -> Option<HtmlElement> {
        let found = document().query_selector(self.selector).ok()??;
        found.dyn_into().ok()
    }

    fn at(self, element: &HtmlElement) -> f64 {
        let rect = element.get_bounding_client_rect();
        match self.edge {
            Edge::Right => rect.left(),
            Edge::Bottom => rect.top(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spring_starts_where_things_are_and_ends_at_their_place() {
        for spring in [Spring::MOVE, Spring::THROW] {
            for (from, speed) in [(540.0, 0.0), (-256.0, 900.0), (0.0, -2000.0), (1.0, 0.0)] {
                let (at, going) = spring.at(from, speed, 0.0);
                assert_eq!(at, from);
                assert!((going - speed).abs() < 1e-6, "{going}");
                let way = spring.way(from, speed);
                assert_eq!(way.len(), STEPS as usize + 1);
                assert_eq!(way[0], from);
                assert!(way[STEPS as usize].abs() < 1e-9, "{way:?}");
            }
        }
    }

    #[test]
    fn a_translate_says_how_far_down_it_goes() {
        assert_eq!(down_of("none"), 0.0);
        assert_eq!(down_of("4px"), 0.0);
        assert_eq!(down_of("0px 611.25px"), 611.25);
        assert_eq!(down_of("-3px -8px"), -8.0);
        assert_eq!(down_of("0px 1e-05px 0px"), 1e-5);
        assert_eq!(down_of("0px 50%"), 0.0);
        assert_eq!(down_of(""), 0.0);
    }

    #[test]
    fn what_opens_never_goes_past_its_place() {
        let way = Spring::MOVE.way(540.0, 0.0);
        assert!(way.windows(2).all(|pair| pair[1] <= pair[0]), "{way:?}");
        // Most of the way in a tenth of a second or two, so that nobody waits.
        assert!(way[12] < 54.0, "{way:?}");
        // What a finger threw does, a little.
        let least = Spring::THROW
            .way(300.0, 0.0)
            .into_iter()
            .fold(0.0, f64::min);
        assert!((-10.0..-0.5).contains(&least), "{least}");
    }

    #[test]
    fn the_speed_is_that_of_the_way() {
        for spring in [Spring::MOVE, Spring::THROW] {
            let (before, _) = spring.at(300.0, -500.0, 0.0999);
            let (after, _) = spring.at(300.0, -500.0, 0.1001);
            let (_, speed) = spring.at(300.0, -500.0, 0.1);
            assert!(((after - before) / 0.0002 - speed).abs() < 1.0);
        }
    }

    /// What the styles animate goes along with what moves from here.
    #[test]
    fn the_styles_have_the_same_spring() {
        let tokens = include_str!("../../styles/tokens.css");
        let value = |name: &str| {
            let (_, rest) = tokens.split_once(&format!("  {name}: ")).expect(name);
            rest.split_once(';').expect("an end").0.to_owned()
        };
        assert_eq!(value("--spring-time"), format!("{TIME}ms"));
        assert_eq!(value("--leave"), format!("{}ms", LEAVE.as_millis()));
        let steps: Vec<String> = Spring::MOVE
            .way(1.0, 0.0)
            .into_iter()
            .step_by(2)
            .map(|left| {
                let done = format!("{:.3}", 1.0 - left);
                done.trim_end_matches('0').trim_end_matches('.').to_owned()
            })
            .collect();
        let written = value("--spring").replace('\n', " ");
        let written: Vec<&str> = written.split_whitespace().collect();
        assert_eq!(written.join(" "), format!("linear({})", steps.join(", ")));
    }

    #[test]
    fn what_unfolds_shows_down_to_a_single_edge() {
        let boxes = [(100.0, 150.0), (150.0, 200.0)];
        let hidden = hidden_below(&boxes, &[1.0, 0.75, 0.25, 0.0]);
        assert_eq!(hidden[0], [50.0, 25.0, 0.0, 0.0]);
        assert_eq!(hidden[1], [50.0, 50.0, 25.0, 0.0]);
        assert_eq!(hidden_below(&[(5.0, 5.0)], &[1.0, 0.0]), [[0.0, 0.0]]);
        assert!(hidden_below(&[], &[1.0]).is_empty());
    }

    #[test]
    fn what_is_inside_moves_only_by_the_rest() {
        // A part, a line in it, another part.
        let is_in = |inner, outer| (inner, outer) == (1, 0);
        assert_eq!(own_moves(&[10.0, 30.0, 40.0], is_in), [10.0, 20.0, 40.0]);
        assert_eq!(own_moves(&[], is_in), [0.0; 0]);
        // Of two around it, the nearest one takes it along.
        let nested = |inner, outer| inner > outer;
        assert_eq!(own_moves(&[5.0, 7.0, 7.0], nested), [5.0, 2.0, 0.0]);
    }

    #[test]
    fn a_dialog_grows_from_the_side_of_what_was_pressed() {
        assert_eq!(grows_from((-300.0, 40.4), (500.0, 200.0)), "0px 40px");
        assert_eq!(grows_from((900.0, 900.0), (500.0, 200.0)), "500px 200px");
        assert_eq!(grows_from((10.0, 10.0), (0.0, 0.0)), "0px 0px");
    }
}
