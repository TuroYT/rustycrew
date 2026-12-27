//! The browser in the right panel of a thread, which the person and the agent share.

use crate::{BrowserTabId, Millis, ThreadId};
use serde::{Deserialize, Serialize};

/// A page of a thread. It stays while the browser itself sleeps or is gone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrowserTab {
    pub id: BrowserTabId,
    pub thread_id: ThreadId,
    /// [`Self::BLANK`] for one that has not been anywhere.
    pub url: String,
    pub title: String,
    pub state: BrowserState,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    /// Why the last page did not open, for people.
    pub error: Option<String>,
    /// Something that happened and needs no answer, such as a refused download.
    pub notice: Option<String>,
    pub viewport: Viewport,
    /// In percent.
    pub zoom: u16,
    pub dark: bool,
    /// The page waits for an answer and does nothing meanwhile.
    pub dialog: Option<PageDialog>,
    /// The choices of a list the person opened on the page.
    pub menu: Option<PageMenu>,
    /// The person took control: the agent may look but not act.
    pub held: bool,
    /// The agent is using the page now.
    pub agent_acts: bool,
    pub created_at: Millis,
}

impl BrowserTab {
    /// The address of a tab that has not been anywhere.
    pub const BLANK: &str = "about:blank";

    pub fn new(id: BrowserTabId, thread_id: ThreadId, created_at: Millis) -> Self {
        Self {
            id,
            thread_id,
            url: Self::BLANK.into(),
            title: String::new(),
            state: BrowserState::Asleep,
            can_go_back: false,
            can_go_forward: false,
            error: None,
            notice: None,
            viewport: Viewport::Fill,
            zoom: 100,
            dark: false,
            dialog: None,
            menu: None,
            held: false,
            agent_acts: false,
            created_at,
        }
    }

    pub fn is_blank(&self) -> bool {
        self.url == Self::BLANK
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserState {
    Ready,
    Loading,
    /// Nobody used the browser for a while. It wakes up when somebody looks.
    Asleep,
    /// The browser or this page ended by itself.
    Crashed,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// How large a page is laid out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Viewport {
    /// As large as the panel.
    #[default]
    Fill,
    Phone,
    Tablet,
    Size {
        width: u32,
        height: u32,
    },
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

impl Viewport {
    /// Width and height on the screen, unless it follows the panel.
    pub fn size(self) -> Option<(u32, u32)> {
        match self {
            Self::Fill | Self::Unknown => None,
            Self::Phone => Some((390, 844)),
            Self::Tablet => Some((820, 1180)),
            Self::Size { width, height } => Some((width, height)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageDialog {
    pub kind: DialogKind,
    pub message: String,
    /// What a prompt starts with.
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DialogKind {
    Alert,
    Confirm,
    Prompt,
    /// The page asks before it is left.
    Leave,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// A list of choices, which the picture of the page does not show. Places are in pixels of
/// the page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageMenu {
    pub options: Vec<MenuOption>,
    pub chosen: Option<usize>,
    pub area: PageArea,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuOption {
    pub label: String,
    pub disabled: bool,
}

/// A part of what is visible, in pixels of the page.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageArea {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A picture of the page, for a client that watches it. The next one comes after
/// [`BrowserSeen`](crate::rpc::BrowserSeen).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BrowserFrame {
    pub number: u64,
    /// A JPEG in base64.
    pub data: String,
    /// The size of the page shown, in its own pixels: the measure of every place in it.
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BrowserMove {
    /// An address, or words to search for.
    To {
        text: String,
    },
    Back,
    Forward,
    Reload,
    Stop,
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

/// What a person does on a page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PageInput {
    Mouse {
        action: MouseAction,
        x: f64,
        y: f64,
        /// As in `MouseEvent.button`.
        button: u8,
        buttons: u8,
        clicks: u8,
        #[serde(default)]
        held: HeldKeys,
    },
    Wheel {
        x: f64,
        y: f64,
        dx: f64,
        dy: f64,
        #[serde(default)]
        held: HeldKeys,
    },
    /// Named as in `KeyboardEvent`.
    Key {
        down: bool,
        key: String,
        code: String,
        #[serde(default)]
        repeat: bool,
        #[serde(default)]
        held: HeldKeys,
        /// `KeyboardEvent.keyCode`: what the key counts for on this keyboard.
        #[serde(default)]
        number: Option<u16>,
        /// It types although Alt is held, as the Option key of a Mac has it.
        #[serde(default)]
        alt_types: bool,
    },
    /// Pasted, or finished by an input method.
    Text { text: String },
    /// What an input method shows until it is finished. Empty takes it back.
    Compose { text: String },
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseAction {
    Move,
    Down,
    Up,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HeldKeys {
    pub alt: bool,
    pub ctrl: bool,
    pub meta: bool,
    pub shift: bool,
}

/// What a person changes on how a page is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserLook {
    pub viewport: Option<Viewport>,
    pub zoom: Option<u16>,
    pub dark: Option<bool>,
}

/// The browser that this machine uses.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserHost {
    pub name: Option<String>,
    pub path: Option<String>,
    /// Why there is none, and what to do about it.
    pub problem: Option<String>,
}

/// A program of the thread that answers on a port of this machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevServer {
    pub port: u16,
    /// The name of the program.
    pub program: String,
}

/// An element that the person pointed at.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageElement {
    pub selector: String,
    pub text: String,
    /// The start of its HTML.
    pub html: String,
    pub area: PageArea,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowserSettings {
    /// The program to use. Empty takes the first one found on the machine.
    pub path: String,
    /// The address of a search, with `%s` for the words.
    pub search: String,
    /// Agents may use the browser. A project can say otherwise.
    pub agents: bool,
}

impl BrowserSettings {
    /// The searches to choose from: name and address.
    pub const SEARCHES: [(&str, &str); 4] = [
        ("DuckDuckGo", "https://duckduckgo.com/?q=%s"),
        ("Google", "https://www.google.com/search?q=%s"),
        ("Bing", "https://www.bing.com/search?q=%s"),
        ("Startpage", "https://www.startpage.com/sp/search?query=%s"),
    ];
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            path: String::new(),
            search: Self::SEARCHES[0].1.into(),
            agents: true,
        }
    }
}
