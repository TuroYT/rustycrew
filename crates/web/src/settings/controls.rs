//! The pieces every settings page is made of: sections, grouped rows and the controls
//! that save as soon as they change.
//!
//! A row is tied to a value by a [`Binding`]. The row compares it to the default, shows
//! the reset arrow when they differ, and writes the new value when the control changes.

use super::index::Entry;
use super::save::{Note, Saver, Status, use_saver};
use crate::app::{App, use_app};
use crate::prefs::PrefsData;
use crate::ui::{Glyph, Icon, Segmented, Select, SelectOption, Size, unique};
use leptos::children::ViewFn;
use leptos::prelude::*;
use rustycrew_proto::Settings;

/// True on a device that may not change anything on the server.
pub fn locked() -> Signal<bool> {
    let app = use_app();
    Signal::derive(move || !app.shell.full_access())
}

/// What a binding needs to read and write.
#[derive(Clone, Copy)]
pub struct Ctx {
    pub app: App,
    pub saver: Saver,
}

impl Ctx {
    pub fn get() -> Self {
        Self {
            app: use_app(),
            saver: use_saver(),
        }
    }
}

/// A value shown by a row, with its default.
pub trait Binding<T>: Copy + Send + Sync + 'static {
    /// Whether it is saved on the server. Those rows are locked on a read-only device.
    const SHARED: bool;
    /// Tracked.
    fn read(self, ctx: Ctx) -> T;
    fn default_value(self) -> T;
    fn write(self, ctx: Ctx, status: RwSignal<Status>, value: T);
}

/// A preference of this device.
pub struct Pref<T: 'static> {
    get: fn(&PrefsData) -> T,
    set: fn(&mut PrefsData, T),
}

impl<T> Clone for Pref<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Pref<T> {}

impl<T> Pref<T> {
    pub const fn new(get: fn(&PrefsData) -> T, set: fn(&mut PrefsData, T)) -> Self {
        Self { get, set }
    }
}

impl<T: Send + Sync + 'static> Binding<T> for Pref<T> {
    const SHARED: bool = false;
    fn read(self, ctx: Ctx) -> T {
        ctx.app.prefs.with(self.get)
    }
    fn default_value(self) -> T {
        (self.get)(&PrefsData::default())
    }
    fn write(self, ctx: Ctx, _status: RwSignal<Status>, value: T) {
        ctx.app.prefs.update(|prefs| (self.set)(prefs, value));
    }
}

/// A setting stored on the server and shared by every device.
pub struct Server<T: 'static> {
    get: fn(&Settings) -> T,
    set: fn(&mut Settings, T),
}

impl<T> Clone for Server<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Server<T> {}

impl<T> Server<T> {
    pub const fn new(get: fn(&Settings) -> T, set: fn(&mut Settings, T)) -> Self {
        Self { get, set }
    }
}

impl<T: Send + Sync + 'static> Binding<T> for Server<T> {
    const SHARED: bool = true;
    fn read(self, ctx: Ctx) -> T {
        ctx.app.shell.settings.with(self.get)
    }
    fn default_value(self) -> T {
        (self.get)(&Settings::default())
    }
    fn write(self, ctx: Ctx, status: RwSignal<Status>, value: T) {
        let set = self.set;
        ctx.saver
            .apply(status, move |settings| set(settings, value));
    }
}

type Reader<T> = std::sync::Arc<dyn Fn(&Settings) -> T + Send + Sync>;
type Writer<T> = std::sync::Arc<dyn Fn(&mut Settings, T) -> Result<(), String> + Send + Sync>;

/// A setting of the server found by something known only at run time, such as the id of an
/// agent. Its writer may refuse a value; the message shows in the row.
pub struct Dynamic<T: Send + Sync + 'static> {
    read: StoredValue<Reader<T>>,
    write: StoredValue<Writer<T>>,
    default: StoredValue<T>,
}

impl<T: Send + Sync> Clone for Dynamic<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: Send + Sync> Copy for Dynamic<T> {}

impl<T: Send + Sync + Clone + 'static> Dynamic<T> {
    pub fn new(
        default: T,
        read: impl Fn(&Settings) -> T + Send + Sync + 'static,
        write: impl Fn(&mut Settings, T) -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            read: StoredValue::new(std::sync::Arc::new(read)),
            write: StoredValue::new(std::sync::Arc::new(write)),
            default: StoredValue::new(default),
        }
    }
}

impl<T: Send + Sync + Clone + 'static> Binding<T> for Dynamic<T> {
    const SHARED: bool = true;
    fn read(self, ctx: Ctx) -> T {
        let read = self.read.get_value();
        ctx.app.shell.settings.with(|settings| read(settings))
    }
    fn default_value(self) -> T {
        self.default.get_value()
    }
    fn write(self, ctx: Ctx, status: RwSignal<Status>, value: T) {
        let write = self.write.get_value();
        ctx.saver
            .save(status, move |settings| write(settings, value), || {});
    }
}

fn disabled_for<T, B: Binding<T>>(ctx: Ctx) -> Signal<bool> {
    Signal::derive(move || B::SHARED && !ctx.app.shell.full_access())
}

/// The choices of a type that lists them all, in their order.
pub fn choices<T: Copy>(all: &[T], label: fn(T) -> &'static str) -> Vec<(T, &'static str)> {
    all.iter().map(|value| (*value, label(*value))).collect()
}

/// A titled part of a page. Its children are rows, which this draws as one card.
#[component]
pub fn Block(
    #[prop(optional)] title: &'static str,
    #[prop(optional)] description: &'static str,
    /// Controls at the right of the title.
    #[prop(optional, into)]
    actions: Option<ViewFn>,
    /// Without it the children are not wrapped in the card, for lists with their own look.
    #[prop(default = true)]
    card: bool,
    children: Children,
) -> impl IntoView {
    view! {
        <section class="sblock">
            {(!title.is_empty() || actions.is_some()).then(|| view! {
                <header class="sblock-head">
                    <div>
                        {(!title.is_empty()).then(|| view! { <h2>{title}</h2> })}
                        {(!description.is_empty()).then(|| view! { <p>{description}</p> })}
                    </div>
                    {actions.map(|actions| actions.run())}
                </header>
            })}
            <div class:srows=card>{children()}</div>
        </section>
    }
}

/// The text of a row, from the list of searchable rows or written on the spot.
#[derive(Clone)]
pub enum Words {
    Entry(&'static Entry),
    Text {
        title: Signal<String>,
        hint: Signal<String>,
    },
}

impl Words {
    pub fn title(&self) -> Signal<String> {
        match self {
            Self::Entry(entry) => Signal::stored(entry.title.to_owned()),
            Self::Text { title, .. } => *title,
        }
    }
    fn hint(&self) -> Signal<String> {
        match self {
            Self::Entry(entry) => Signal::stored(entry.hint.to_owned()),
            Self::Text { hint, .. } => *hint,
        }
    }
    fn anchor(&self) -> Option<&'static str> {
        match self {
            Self::Entry(entry) => Some(entry.id),
            Self::Text { .. } => None,
        }
    }
}

impl From<&'static Entry> for Words {
    fn from(entry: &'static Entry) -> Self {
        Self::Entry(entry)
    }
}

/// One row: title and description at the left, the control at the right (below the text on
/// a narrow row, or when `wide`).
#[component]
pub fn Row(
    #[prop(into)] words: Words,
    /// Whether the value differs from its default.
    #[prop(optional, into)]
    changed: Signal<bool>,
    #[prop(optional, into)] on_reset: Option<Callback<()>>,
    #[prop(optional)] status: Option<RwSignal<Status>>,
    /// The control takes the whole width, below the text.
    #[prop(optional)]
    wide: bool,
    /// Under the description, for a state or a problem.
    #[prop(optional, into)]
    note: Option<ViewFn>,
    children: Children,
) -> impl IntoView {
    let id = format!("row-{}", unique());
    let title_id = format!("{id}-title");
    let hint_id = format!("{id}-hint");
    let title = words.title();
    let hint = words.hint();
    let anchor = words.anchor();
    view! {
        <div
            class="srow" class:srow-wide=wide id=anchor role="group"
            aria-labelledby=title_id.clone() aria-describedby=hint_id.clone()
        >
            <div class="srow-text">
                <h3 id=title_id.clone()>
                    <span>{move || title.get()}</span>
                    <Show when=move || changed.get() && on_reset.is_some()>
                        <button
                            type="button" class="reset"
                            aria-label=move || format!("Reset {} to default", title.get())
                            data-tip="Reset to default"
                            on:click=move |_| {
                                if let Some(reset) = on_reset {
                                    reset.run(());
                                }
                            }
                        >
                            <Glyph icon=Icon::Undo2/>
                        </button>
                    </Show>
                    {status.map(|status| view! { <Note status/> })}
                </h3>
                <p id=hint_id.clone() class="srow-hint" hidden=move || hint.with(String::is_empty)>
                    {move || hint.get()}
                </p>
                {note.map(|note| view! { <div class="srow-note">{move || note.run()}</div> })}
            </div>
            <div class="srow-control">{children()}</div>
        </div>
    }
}

/// Reads a binding as a signal and tells whether it differs from its default.
fn track<T, B>(binding: B, ctx: Ctx) -> (Memo<T>, Memo<bool>)
where
    T: PartialEq + Clone + Send + Sync + 'static,
    B: Binding<T>,
{
    let value = Memo::new(move |_| binding.read(ctx));
    let changed = Memo::new(move |_| value.get() != binding.default_value());
    (value, changed)
}

/// A switch.
#[component]
pub fn SwitchRow<B: Binding<bool>>(
    #[prop(into)] entry: Words,
    binding: B,
    /// The row cannot be used, and why, if that is not already clear.
    #[prop(optional, into)]
    disabled: Signal<bool>,
) -> impl IntoView {
    let ctx = Ctx::get();
    let status = RwSignal::new(Status::Idle);
    let (value, changed) = track(binding, ctx);
    let locked = disabled_for::<bool, B>(ctx);
    let title = entry.title();
    view! {
        <Row
            words=entry changed status
            on_reset=move |()| binding.write(ctx, status, binding.default_value())
        >
            <input
                type="checkbox" role="switch" class="toggle"
                aria-label=move || title.get()
                prop:checked=value
                disabled=move || locked.get() || disabled.get()
                on:change=move |event| binding.write(ctx, status, event_target_checked(&event))
            />
        </Row>
    }
}

/// One choice among a few, in a menu.
#[component]
pub fn ChoiceRow<T, B>(
    entry: &'static Entry,
    binding: B,
    options: Vec<(T, &'static str)>,
) -> impl IntoView
where
    T: Copy + PartialEq + Send + Sync + 'static,
    B: Binding<T>,
{
    let ctx = Ctx::get();
    let status = RwSignal::new(Status::Idle);
    let (value, changed) = track(binding, ctx);
    let locked = disabled_for::<T, B>(ctx);
    let choices: Vec<SelectOption> = options
        .iter()
        .enumerate()
        .map(|(at, (_, label))| SelectOption::new(at.to_string(), *label))
        .collect();
    let values: Vec<T> = options.iter().map(|(value, _)| *value).collect();
    let position = {
        let values = values.clone();
        move || {
            let now = value.get();
            values
                .iter()
                .position(|other| *other == now)
                .unwrap_or(0)
                .to_string()
        }
    };
    let pick = move |at: String| {
        if let Some(picked) = at.parse::<usize>().ok().and_then(|at| values.get(at)) {
            binding.write(ctx, status, *picked);
        }
    };
    view! {
        <Row
            words=entry changed status
            on_reset=move |()| binding.write(ctx, status, binding.default_value())
        >
            <Select
                options=choices value=Signal::derive(position) on_change=pick
                label=entry.title size=Size::Sm disabled=locked
            />
        </Row>
    }
}

/// A few choices, all visible.
#[component]
pub fn SegmentedRow<T, B>(
    entry: &'static Entry,
    binding: B,
    options: Vec<(T, &'static str)>,
) -> impl IntoView
where
    T: Copy + PartialEq + Send + Sync + 'static,
    B: Binding<T>,
{
    let ctx = Ctx::get();
    let status = RwSignal::new(Status::Idle);
    let (value, changed) = track(binding, ctx);
    let locked = disabled_for::<T, B>(ctx);
    view! {
        <Row
            words=entry changed status
            on_reset=move |()| binding.write(ctx, status, binding.default_value())
        >
            <Segmented
                label=entry.title options value=value disabled=locked
                on_change=move |next| binding.write(ctx, status, next)
            />
        </Row>
    }
}

/// A slider with its value, in percent or milliseconds.
#[component]
pub fn SliderRow<B: Binding<u16>>(
    entry: &'static Entry,
    binding: B,
    min: u16,
    max: u16,
    step: u16,
    /// Written after the number.
    unit: &'static str,
) -> impl IntoView {
    let ctx = Ctx::get();
    let status = RwSignal::new(Status::Idle);
    let (value, changed) = track(binding, ctx);
    view! {
        <Row
            words=entry changed status
            on_reset=move |()| binding.write(ctx, status, binding.default_value())
        >
            <div class="slider">
                <output class="slider-value">{move || format!("{}{unit}", value.get())}</output>
                <input
                    type="range" min=min max=max step=step aria-label=entry.title
                    style=move || format!(
                        "--fill: {}%",
                        (f64::from(value.get().saturating_sub(min)) / f64::from((max - min).max(1)) * 100.0).round()
                    )
                    prop:value=move || value.get().to_string()
                    on:input=move |event| {
                        if let Ok(next) = event_target_value(&event).parse::<u16>() {
                            binding.write(ctx, status, next.clamp(min, max));
                        }
                    }
                />
            </div>
        </Row>
    }
}

/// Returns the cleaned text, or why it cannot be saved.
pub type Check = fn(&str) -> Result<String, String>;

/// A short text saved when the field loses the focus or Enter is pressed. Escape puts the
/// stored text back.
#[component]
pub fn TextRow<B: Binding<String>>(
    #[prop(into)] words: Words,
    binding: B,
    /// Checks and cleans the text. The message of an error is shown in the row.
    #[prop(optional)]
    check: Option<Check>,
    #[prop(optional)] mono: bool,
    #[prop(default = "")] placeholder: &'static str,
    /// Several lines, saved on blur or Ctrl+Enter.
    #[prop(optional)]
    lines: u8,
) -> impl IntoView {
    let ctx = Ctx::get();
    let status = RwSignal::new(Status::Idle);
    let (value, changed) = track(binding, ctx);
    let locked = disabled_for::<String, B>(ctx);
    let draft = RwSignal::new(value.get_untracked());
    // Follows the stored text unless the user is in the middle of an edit.
    let editing = RwSignal::new(false);
    Effect::new(move |_| {
        let stored = value.get();
        if !editing.get_untracked() {
            draft.set(stored);
        }
    });
    let title = words.title();
    let multiline = lines > 0;
    let commit = move || {
        let _ = editing.try_set(false);
        let text = draft.get_untracked();
        let text = match check {
            Some(check) => match check(&text) {
                Ok(clean) => clean,
                Err(message) => {
                    status.set(Status::Failed(message));
                    return;
                }
            },
            None => text.trim().to_owned(),
        };
        if text == value.get_untracked() {
            let _ = draft.try_set(text);
            status.set(Status::Idle);
            return;
        }
        let _ = draft.try_set(text.clone());
        binding.write(ctx, status, text);
    };
    let revert = move || {
        editing.set(false);
        draft.set(value.get_untracked());
        status.set(Status::Idle);
    };
    let on_key = move |event: web_sys::KeyboardEvent| match event.key().as_str() {
        "Escape" if editing.get_untracked() => {
            event.prevent_default();
            event.stop_propagation();
            revert();
        }
        "Enter" if lines == 0 || event.ctrl_key() || event.meta_key() => {
            event.prevent_default();
            commit();
        }
        _ => {}
    };
    let control = if lines > 0 {
        view! {
            <textarea
                class="input" class:mono=mono rows=lines placeholder=placeholder
                autocomplete="off" spellcheck="false"
                aria-label=move || title.get()
                disabled=locked prop:value=move || draft.get()
                on:input=move |event| {
                    editing.set(true);
                    draft.set(event_target_value(&event));
                }
                on:blur=move |_| commit() on:keydown=on_key
            ></textarea>
        }
        .into_any()
    } else {
        view! {
            <input
                type="text" class="input input-sm" class:mono=mono placeholder=placeholder
                autocomplete="off" autocapitalize="none" spellcheck="false"
                aria-label=move || title.get()
                disabled=locked prop:value=move || draft.get()
                on:input=move |event| {
                    editing.set(true);
                    draft.set(event_target_value(&event));
                }
                on:blur=move |_| commit() on:keydown=on_key
            />
        }
        .into_any()
    };
    view! {
        <Row
            words changed status wide=multiline
            on_reset=move |()| {
                editing.set(false);
                binding.write(ctx, status, binding.default_value());
            }
        >
            {control}
        </Row>
    }
}

/// A whole number saved when the field loses the focus or Enter is pressed.
#[component]
pub fn NumberRow<B: Binding<u32>>(
    entry: &'static Entry,
    binding: B,
    max: u32,
    /// Written after the field.
    unit: &'static str,
) -> impl IntoView {
    let ctx = Ctx::get();
    let status = RwSignal::new(Status::Idle);
    let (value, changed) = track(binding, ctx);
    let locked = disabled_for::<u32, B>(ctx);
    let draft = RwSignal::new(value.get_untracked().to_string());
    let editing = RwSignal::new(false);
    Effect::new(move |_| {
        let stored = value.get();
        if !editing.get_untracked() {
            draft.set(stored.to_string());
        }
    });
    let commit = move || {
        let _ = editing.try_set(false);
        match parse_whole(&draft.get_untracked(), max) {
            Ok(number) if number == value.get_untracked() => {
                let _ = draft.try_set(number.to_string());
            }
            Ok(number) => binding.write(ctx, status, number),
            Err(message) => status.set(Status::Failed(message)),
        }
    };
    view! {
        <Row
            words=entry changed status
            on_reset=move |()| {
                editing.set(false);
                binding.write(ctx, status, binding.default_value());
            }
        >
            <div class="number">
                <input
                    type="text" inputmode="numeric" class="input input-sm mono" aria-label=entry.title
                    autocomplete="off" disabled=locked prop:value=move || draft.get()
                    on:input=move |event| {
                        editing.set(true);
                        draft.set(event_target_value(&event));
                    }
                    on:blur=move |_| commit()
                    on:keydown=move |event| {
                        if event.key() == "Enter" {
                            event.prevent_default();
                            commit();
                        }
                    }
                />
                <span>{unit}</span>
            </div>
        </Row>
    }
}

/// A whole number from 0 to `max`, written with digits only.
pub fn parse_whole(text: &str, max: u32) -> Result<u32, String> {
    let wrong = || format!("Enter a whole number from 0 to {max}.");
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(wrong());
    }
    text.parse::<u32>()
        .ok()
        .filter(|number| *number <= max)
        .ok_or_else(wrong)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_numbers_stay_in_range() {
        for (text, expected) in [
            ("7", Some(7)),
            (" 14 ", Some(14)),
            ("0", Some(0)),
            ("007", Some(7)),
            ("3650", Some(3650)),
            ("3651", None),
            ("", None),
            ("  ", None),
            ("-1", None),
            ("+1", None),
            ("1.5", None),
            ("1e3", None),
            ("seven", None),
            ("99999999999999999999", None),
            ("\u{0663}", None),
        ] {
            assert_eq!(parse_whole(text, 3650).ok(), expected, "{text:?}");
        }
        assert!(parse_whole("x", 3650).unwrap_err().contains("0 to 3650"));
    }
}
