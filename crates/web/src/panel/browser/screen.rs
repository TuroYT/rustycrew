//! The picture of a page, and the hidden field that receives the keys.

use super::Page;
use super::ask::Menu;
use super::input::Hands;
use super::pick::Pick;
use super::place::{Extent, fit};
use crate::state::pages::{Room, Sight, WatchKey};
use crate::ui::float::on_resize;
use crate::ui::{Button, Kind, Size, Spinner};
use leptos::html;
use leptos::prelude::*;
use leptos::tachys::html::attribute::custom::custom_attribute;
use rustycrew_i18n::t;
use rustycrew_proto::{BrowserFrame, RpcError, Viewport};
use std::time::Duration;
use wasm_bindgen::JsCast;
use web_sys::{ClipboardEvent, InputEvent};

/// The page takes its new size once the border of the panel has rested this long.
const SETTLES: Duration = Duration::from_millis(120);

/// The picture, `Copy` for its handlers. Everything fails quietly once it is unmounted.
#[derive(Clone, Copy)]
struct Screen {
    page: Page,
    stage: NodeRef<html::Div>,
    image: NodeRef<html::Img>,
    /// Width and height of the room there is.
    room: RwSignal<Extent>,
    /// The size of the page of the last picture. Zero before the first one.
    extent: RwSignal<Extent>,
    problem: RwSignal<Option<RpcError>>,
    watch: StoredValue<Option<WatchKey>>,
    /// The picture that is being put on the screen.
    number: StoredValue<u64>,
    resizes: StoredValue<u64>,
}

impl Screen {
    fn receive(self, sight: Sight) {
        match sight {
            Sight::Begins => {
                self.problem.try_set(None);
            }
            Sight::Failed(error) => {
                self.problem.try_set(Some(error));
            }
            Sight::Picture(frame) => self.show(frame),
        }
    }

    fn show(self, frame: BrowserFrame) {
        let Some(Some(image)) = self.image.try_get_untracked() else {
            return;
        };
        self.number.set_value(frame.number);
        let extent = (frame.width, frame.height);
        if self.extent.get_untracked() != extent {
            self.extent.set(extent);
        }
        image.set_src(&format!("data:image/jpeg;base64,{}", frame.data));
    }

    fn seen(self) {
        if let (Some(id), Some(number)) =
            (self.page.id.try_get_value(), self.number.try_get_value())
        {
            self.page.app.pages.seen(&id, number);
        }
    }

    fn measure(self) -> Option<Room> {
        let stage = self.stage.try_get_untracked()??;
        let (width, height) = (stage.client_width(), stage.client_height());
        // Zero while a parent is hidden.
        if width <= 0 || height <= 0 {
            return None;
        }
        let room = (f64::from(width), f64::from(height));
        if self.room.get_untracked() != room {
            self.room.set(room);
        }
        Some(Room {
            width: width.unsigned_abs(),
            height: height.unsigned_abs(),
            scale: window().device_pixel_ratio(),
        })
    }

    /// Watches the page, or tells how large it is now. A hidden window has nobody looking.
    fn look(self) {
        let Some(room) = self.measure().filter(|_| !document().hidden()) else {
            return;
        };
        let pages = self.page.app.pages;
        match self.watch.try_get_value() {
            Some(Some(key)) => pages.resize(&key, room),
            Some(None) => {
                let key = pages.watch(&self.page.id(), room, move |sight| self.receive(sight));
                self.watch.set_value(Some(key));
            }
            None => {}
        }
    }

    fn look_soon(self) {
        // The picture follows the panel at once.
        self.measure();
        if self.watch.with_value(Option::is_none) {
            return self.look();
        }
        self.resizes.update_value(|count| *count += 1);
        let asked = self.resizes.get_value();
        set_timeout(
            move || {
                if self.resizes.try_get_value() == Some(asked) {
                    self.look();
                }
            },
            SETTLES,
        );
    }

    fn look_away(self) {
        if let Some(Some(key)) = self.watch.try_update_value(Option::take) {
            self.page.app.pages.unwatch(&key);
        }
    }
}

/// A page, watched for as long as it is mounted and the window shows.
#[component]
pub fn Screen(page: Page) -> impl IntoView {
    let screen = Screen {
        page,
        stage: NodeRef::new(),
        image: NodeRef::new(),
        room: RwSignal::new((0.0, 0.0)),
        extent: RwSignal::new((0.0, 0.0)),
        problem: RwSignal::new(None),
        watch: StoredValue::new(None),
        number: StoredValue::new(0),
        resizes: StoredValue::new(0),
    };
    on_resize(screen.stage, move || {
        if screen.resizes.try_get_value().is_some() {
            screen.look_soon();
        }
    });
    Effect::new(move || {
        if screen.stage.get().is_some() {
            screen.look();
        }
    });
    let hidden = window_event_listener(leptos::ev::visibilitychange, move |_| {
        if document().hidden() {
            screen.look_away();
        } else {
            screen.look();
        }
    });
    on_cleanup(move || {
        hidden.remove();
        screen.look_away();
    });
    let look = page.read(|tab| (tab.viewport, tab.zoom));
    let fills = Memo::new(move |_| look.get().0.size().is_none());
    let size = Memo::new(move |_| {
        let (viewport, zoom) = look.get();
        let drawn = drawn(viewport, zoom, screen.extent.get());
        fit(screen.room.get(), drawn, fills.get())
    });
    let waits = Memo::new(move |_| screen.extent.get().0 == 0.0);
    view! {
        <div class="browser-room" class:framed=move || !fills.get() node_ref=screen.stage>
            <Picture screen size/>
            <Show when=move || waits.get() && screen.problem.with(Option::is_none)>
                <div class="browser-waits"><Spinner label={t!("Opening the page", "Ouverture de la page")}/></div>
            </Show>
            {move || screen.problem.get().map(|error| view! { <Failure screen error/> })}
        </div>
    }
}

/// How large a page is drawn, before it is made to fit. `extent` is what is visible of it, in
/// its own pixels.
fn drawn(viewport: Viewport, zoom: u16, (width, height): Extent) -> Extent {
    if width == 0.0 {
        return (0.0, 0.0);
    }
    if let Some((width, height)) = viewport.size() {
        return (width.into(), height.into());
    }
    // The page is laid out smaller when it is zoomed in.
    let zoom = f64::from(zoom.max(1)) / 100.0;
    (width * zoom, height * zoom)
}

#[component]
fn Picture(screen: Screen, size: Memo<Extent>) -> impl IntoView {
    let page = screen.page;
    let picture = NodeRef::<html::Div>::new();
    let hands = Hands::new(page, picture, screen.extent);
    let name = page.read(super::name);
    let picking = page.picking;
    view! {
        <div
            class="browser-picture" data-keys="browser"
            class:picking=picking
            style:width=move || format!("{}px", size.get().0)
            style:height=move || format!("{}px", size.get().1)
            node_ref=picture
            on:pointerdown=move |event| if !picking.get_untracked() { hands.pointer_down(&event) }
            on:pointermove=move |event| if !picking.get_untracked() { hands.pointer_move(&event) }
            on:pointerup=move |event| if !picking.get_untracked() { hands.pointer_up(&event) }
            on:pointercancel=move |_| hands.pointer_gone()
            // The middle button would scroll here.
            on:mousedown=|event| event.prevent_default()
            on:wheel=move |event| hands.wheel(&event)
            on:contextmenu=|event| event.prevent_default()
        >
            <img
                node_ref=screen.image alt=move || t!(
                    format!("Page: {}", name.get()),
                    format!("Page : {}", name.get())
                )
                decoding="sync" draggable="false"
                on:load=move |_| screen.seen()
                on:error=move |_| screen.seen()
            />
            <textarea
                class="browser-keyboard"
                node_ref=page.keyboard
                aria-label=move || t!(
                    format!("Page: {}", name.get()),
                    format!("Page : {}", name.get())
                )
                autocomplete="off" autocapitalize="none" spellcheck="false" rows="1"
                {..custom_attribute("autocorrect", "off")}
                on:keydown=move |event| hands.key_down(&event)
                on:keyup=move |event| hands.key_up(&event)
                on:beforeinput=move |event: InputEvent| hands.before_input(&event)
                on:input=move |event| {
                    let unfinished = event.dyn_ref::<InputEvent>().is_some_and(InputEvent::is_composing);
                    if unfinished { hands.compose() } else { hands.take_typed() }
                }
                on:compositionend=move |_| hands.end_composing()
                on:paste=move |event: ClipboardEvent| {
                    event.prevent_default();
                    let text = event.clipboard_data().and_then(|data| data.get_data("text").ok());
                    hands.paste(text.unwrap_or_default());
                }
            ></textarea>
            <Menu page extent=screen.extent/>
            <Show when=move || picking.get()><Pick hands/></Show>
        </div>
    }
}

#[component]
fn Failure(screen: Screen, error: RpcError) -> impl IntoView {
    let app = screen.page.app;
    let again = move |_| {
        screen.problem.set(None);
        app.pages.again(&screen.page.id());
    };
    view! {
        <div class="empty browser-problem" role="status">
            <h2>{t!("The browser does not show this page", "Le navigateur n’affiche pas cette page")}</h2>
            <p>{error.message}</p>
            <div class="browser-actions">
                <Button size=Size::Sm on:click=again>{t!("Try again", "Réessayer")}</Button>
                <Button
                    size=Size::Sm kind=Kind::Ghost
                    on:click=move |_| crate::settings::open_row(app, "browser-path")
                >{t!("Browser settings", "Réglages du navigateur")}</Button>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_phone_is_drawn_as_a_phone_however_much_of_the_page_it_shows() {
        let wide = (980.0, 2121.0);
        assert_eq!(drawn(Viewport::Phone, 100, wide), (390.0, 844.0));
        assert_eq!(drawn(Viewport::Phone, 100, (390.0, 844.0)), (390.0, 844.0));
        assert_eq!(drawn(Viewport::Phone, 100, (0.0, 0.0)), (0.0, 0.0));
        assert_eq!(drawn(Viewport::Fill, 200, (350.0, 250.0)), (700.0, 500.0));
    }
}
