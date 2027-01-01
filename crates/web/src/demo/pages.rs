//! A pretend browser: it draws one page, whose buttons bring up what pages can ask.

use super::{Answer, Demo, data, ok};
use crate::net::receive;
use leptos::prelude::*;
use rustycrew_proto::rpc::*;
use rustycrew_proto::*;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use wasm_bindgen::JsCast;

#[derive(Default)]
pub struct Pages {
    /// The room each page has on screen, and pixels of the screen for each.
    rooms: RefCell<HashMap<BrowserTabId, (f64, f64, f64)>>,
    frames: Cell<u64>,
    currency: Cell<usize>,
}

const SITE: &str = "http://localhost:5173/";
const CURRENCIES: [&str; 3] = ["Euro", "US dollar", "Japanese yen"];

pub fn tab(now: Millis, id: &str, thread: &str) -> BrowserTab {
    BrowserTab {
        url: SITE.into(),
        title: "Ledger".into(),
        state: BrowserState::Ready,
        ..BrowserTab::new(id.into(), thread.into(), now)
    }
}

fn demo_release() -> NewerRelease {
    NewerRelease {
        version: "9.0.0".into(),
        url: "https://github.com/TuroYT/rustycrew/releases".into(),
    }
}

/// The buttons of the page: where they are, and what they say.
static BUTTONS: [(PageArea, &str); 3] = [
    (button(24.0), "Delete"),
    (button(124.0), "Currency"),
    (button(224.0), "Export"),
];

const fn button(x: f64) -> PageArea {
    PageArea {
        x,
        y: 132.0,
        width: 92.0,
        height: 32.0,
    }
}

fn pressed(x: f64, y: f64) -> Option<&'static (PageArea, &'static str)> {
    BUTTONS.iter().find(|(area, _)| {
        (area.x..area.x + area.width).contains(&x) && (area.y..area.y + area.height).contains(&y)
    })
}

/// The page as a data address of the type asked for.
fn draw(
    tab: &BrowserTab,
    currency: &str,
    (width, height, scale): (f64, f64, f64),
) -> Option<String> {
    let canvas: web_sys::HtmlCanvasElement =
        document().create_element("canvas").ok()?.dyn_into().ok()?;
    canvas.set_width((width * scale) as u32);
    canvas.set_height((height * scale) as u32);
    let pen: web_sys::CanvasRenderingContext2d = canvas.get_context("2d").ok()??.dyn_into().ok()?;
    pen.scale(scale, scale).ok()?;
    let (ground, ink, quiet) = if tab.dark {
        ("#14181b", "#eef1f3", "#2a3136")
    } else {
        ("#ffffff", "#171b1f", "#e6eaed")
    };
    let fill = |colour: &str, x, y, w, h| {
        pen.set_fill_style_str(colour);
        pen.fill_rect(x, y, w, h);
    };
    let write = |font: &str, text: &str, x, y| {
        pen.set_fill_style_str(ink);
        pen.set_font(font);
        let _ = pen.fill_text(text, x, y);
    };
    fill(ground, 0.0, 0.0, width, height);
    write("600 24px sans-serif", "Ledger", 24.0, 52.0);
    write(
        "14px sans-serif",
        "Money in and out of the workshop",
        24.0,
        80.0,
    );
    write("12px sans-serif", currency, 24.0, 112.0);
    for (area, label) in &BUTTONS {
        fill(quiet, area.x, area.y, area.width, area.height);
        write("13px sans-serif", label, area.x + 12.0, area.y + 21.0);
    }
    for (row, name) in ["Timber", "Varnish", "Two tables", "Rent", "A chair"]
        .into_iter()
        .enumerate()
    {
        let y = 204.0 + row as f64 * 40.0;
        write("14px sans-serif", name, 24.0, y);
        fill(quiet, 24.0, y + 14.0, width - 48.0, 1.0);
    }
    canvas.to_data_url_with_type("image/jpeg").ok()
}

/// What follows the comma of a data address.
fn data_of(address: Option<String>) -> String {
    address
        .and_then(|address| Some(address.split_once(',')?.1.to_owned()))
        .unwrap_or_default()
}

impl Demo {
    fn page(&self, id: &BrowserTabId) -> Result<BrowserTab, RpcError> {
        let tabs = self.app.shell.browser_tabs;
        tabs.with_untracked(|tabs| tabs.iter().find(|tab| tab.id == *id).cloned())
            .ok_or_else(|| super::missing("page"))
    }

    /// Changes a page and draws it again.
    fn turn(&self, id: &BrowserTabId, change: impl FnOnce(&mut BrowserTab)) -> Answer {
        let mut tab = self.page(id)?;
        change(&mut tab);
        self.shell(ShellChange::BrowserTab { tab });
        self.picture(id)?;
        ok(())
    }

    fn extent(&self, tab: &BrowserTab) -> Option<(f64, f64, f64)> {
        let (width, height, scale) = self.pages.rooms.borrow().get(&tab.id).copied()?;
        let (width, height) = match tab.viewport {
            Viewport::Phone => (390.0, 844.0),
            Viewport::Tablet => (820.0, 1180.0),
            _ => (width, height),
        };
        let zoom = f64::from(tab.zoom) / 100.0;
        Some((
            (width / zoom).round(),
            (height / zoom).round(),
            scale * zoom,
        ))
    }

    fn drawn(&self, tab: &BrowserTab, extent: (f64, f64, f64)) -> String {
        data_of(draw(tab, CURRENCIES[self.pages.currency.get()], extent))
    }

    fn picture(&self, id: &BrowserTabId) -> Result<(), RpcError> {
        let tab = self.page(id)?;
        let Some(extent) = self.extent(&tab) else {
            return Ok(());
        };
        self.pages.frames.set(self.pages.frames.get() + 1);
        let frame = BrowserFrame {
            number: self.pages.frames.get(),
            data: self.drawn(&tab, extent),
            width: extent.0,
            height: extent.1,
        };
        receive(
            self.app,
            ServerFrame::Browser {
                tab_id: id.clone(),
                frame,
            },
        );
        Ok(())
    }

    fn press(&self, id: &BrowserTabId, input: &PageInput) -> Answer {
        let PageInput::Mouse {
            action: MouseAction::Down,
            x,
            y,
            ..
        } = input
        else {
            return ok(());
        };
        let Some((area, label)) = pressed(*x, *y) else {
            return ok(());
        };
        self.turn(id, |tab| match *label {
            "Delete" => {
                tab.dialog = Some(PageDialog {
                    kind: DialogKind::Confirm,
                    message: "Delete the entry \"Varnish\"?".into(),
                    text: String::new(),
                });
            }
            "Export" => {
                tab.notice = Some(
                    "The page wanted to download ledger.csv. Downloads are off in this browser: open the page in your own to get the file."
                        .into(),
                );
            }
            _ => {
                tab.menu = Some(PageMenu {
                    options: CURRENCIES
                        .iter()
                        .map(|label| MenuOption {
                            label: (*label).into(),
                            disabled: *label == "US dollar",
                        })
                        .collect(),
                    chosen: Some(self.pages.currency.get()),
                    area: *area,
                });
            }
        })
    }

    /// The calls about pages. Gives back those that are about something else.
    pub(super) fn browse(&self, now: Millis, call: Call) -> Result<Answer, Box<Call>> {
        Ok(match call {
            Call::BrowserHostGet(_) if super::asks_for("nobrowser") => ok(BrowserHost {
                name: None,
                path: None,
                problem: Some("No browser was found on this machine. RustyCrew uses the one you have: Google Chrome, Chromium, Microsoft Edge or Brave. Install one of them, or give its path in Settings, General, Browser.".into()),
            }),
            Call::BrowserHostGet(_) => ok(BrowserHost {
                name: Some("Chromium".into()),
                path: Some("/usr/bin/chromium".into()),
                problem: None,
            }),
            Call::AwakeGet(_) => ok(Awake {
                held: true,
                problem: None,
            }),
            // A newer release only when asked for, so that no other screen shows its notice.
            Call::UpdateGet(_) => ok(UpdateStatus {
                newer: super::asks_for("update").then(demo_release),
                checked_at: Some(now),
            }),
            Call::UpdateCheck(_) => ok(UpdateStatus {
                newer: Some(demo_release()),
                checked_at: Some(now),
            }),
            Call::DevServersList(_) if super::asks_for("noserver") => ok(Vec::<DevServer>::new()),
            Call::DevServersList(_) => ok(data::dev_servers()),
            Call::BrowserOpen(call) => {
                let tab = BrowserTab {
                    url: call.address.unwrap_or_else(|| BrowserTab::BLANK.into()),
                    state: BrowserState::Ready,
                    ..BrowserTab::new(self.unique("page").as_str().into(), call.thread_id, now)
                };
                self.shell(ShellChange::BrowserTab { tab: tab.clone() });
                ok(tab)
            }
            Call::BrowserClose(call) => {
                self.shell(ShellChange::BrowserTabRemoved { id: call.id });
                ok(())
            }
            Call::BrowserGo(call) => self.turn(&call.id, |tab| {
                tab.error = None;
                match call.to {
                    BrowserMove::To { text } if text.contains("nothing") => {
                        tab.error = Some("Nothing answers at localhost:9. Is the server running?".into());
                        tab.url = "http://localhost:9/".into();
                    }
                    BrowserMove::To { text } => {
                        tab.can_go_back = !tab.is_blank();
                        tab.url = text;
                        tab.title = "Ledger".into();
                    }
                    BrowserMove::Back => (tab.can_go_back, tab.can_go_forward) = (false, true),
                    BrowserMove::Forward => (tab.can_go_back, tab.can_go_forward) = (true, false),
                    _ => {}
                }
            }),
            Call::BrowserWatch(call) => {
                let room = (f64::from(call.width), f64::from(call.height), call.scale);
                self.pages.rooms.borrow_mut().insert(call.id.clone(), room);
                self.picture(&call.id).and_then(ok)
            }
            Call::BrowserUnwatch(call) => {
                self.pages.rooms.borrow_mut().remove(&call.id);
                ok(())
            }
            Call::BrowserSeen(_) => ok(()),
            Call::BrowserInput(call) => call
                .input
                .iter()
                .try_fold(Value::Null, |_, input| self.press(&call.id, input)),
            Call::BrowserLookSet(call) => self.turn(&call.id, |tab| {
                tab.viewport = call.look.viewport.unwrap_or(tab.viewport);
                tab.zoom = call.look.zoom.unwrap_or(tab.zoom);
                tab.dark = call.look.dark.unwrap_or(tab.dark);
            }),
            Call::BrowserHold(call) => self.turn(&call.id, |tab| {
                tab.held = call.held;
                tab.agent_acts = false;
            }),
            Call::BrowserDialogAnswer(call) => self.turn(&call.id, |tab| tab.dialog = None),
            Call::BrowserMenuPick(call) => {
                if let Some(index) = call.index {
                    self.pages.currency.set(index);
                }
                self.turn(&call.id, |tab| tab.menu = None)
            }
            Call::BrowserNoticeDismiss(call) => self.turn(&call.id, |tab| tab.notice = None),
            Call::BrowserPicture(call) => self.page(&call.id).and_then(|tab| {
                let extent = self.extent(&tab).unwrap_or((800.0, 600.0, 1.0));
                ok(self.drawn(&tab, extent))
            }),
            Call::BrowserCopy(_) => ok("Two tables"),
            Call::BrowserElementAt(call) => ok(pressed(call.x, call.y).map(|(area, label)| PageElement {
                selector: format!("main > button.{}", label.to_lowercase()),
                text: (*label).into(),
                html: format!("<button class=\"{}\">{label}</button>", label.to_lowercase()),
                area: *area,
            })),
            other => return Err(Box::new(other)),
        })
    }
}
