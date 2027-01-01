//! Preferences of this device, kept in the browser.
//!
//! Only what differs from the default is stored: a better default then reaches everyone
//! who never chose otherwise.

mod look;
pub mod storage;

pub use look::Look;

use leptos::prelude::*;
use rustycrew_i18n::{Lang, t};
use rustycrew_proto::rpc::Delivery;
use rustycrew_proto::{ProjectId, RunConfig, WorkspaceKind};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Also read by the inline script of `index.html`.
pub(crate) const KEY: &str = "rustycrew.prefs";
/// Marks what was stored since only choices are.
const VERSION_KEY: &str = "version";
const VERSION: u64 = 2;

/// Names a fixed set of choices, the default one, and their text in the settings.
macro_rules! choices {
    ($(#[$doc:meta])* $name:ident, $default:ident { $($(#[$vdoc:meta])* $variant:ident = ($en:literal, $fr:literal),)+ }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($(#[$vdoc])* $variant),+ }

        impl $name {
            pub const ALL: &[Self] = &[$(Self::$variant),+];
            pub fn label(self) -> &'static str {
                match self { $(Self::$variant => t!($en, $fr)),+ }
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::$default
            }
        }
    };
}

choices! {
    /// The language of the interface. Each language is named in itself.
    Language, System {
        System = ("System", "Système"),
        English = ("English", "English"),
        French = ("Français", "Français"),
    }
}
choices! {
    /// Light or dark.
    Theme, System { System = ("System", "Système"), Light = ("Light", "Clair"), Dark = ("Dark", "Sombre"), }
}
choices! {
    /// A set of colours, see `styles/palettes.css`.
    Palette, Standard {
        Standard = ("RustyCrew", "RustyCrew"),
        Orchid = ("Orchid", "Orchidée"),
        Grove = ("Grove", "Bosquet"),
        Ocean = ("Ocean", "Océan"),
        Ember = ("Ember", "Braise"),
        Iris = ("Iris", "Iris"),
    }
}
choices! {
    SendKey, Enter {
        Enter = ("Enter", "Entrée"),
        /// Enter starts a line.
        ModEnter = ("Ctrl+Enter", "Ctrl+Entrée"),
    }
}
choices! {
    DiffLayout, Unified { Unified = ("Unified", "Unifié"), Split = ("Split", "Côte à côte"), }
}
choices! {
    /// How the panel of the crew shows who works.
    CrewView, Workshop { Workshop = ("Workshop", "Atelier"), Time = ("Time", "Temps"), }
}
choices! {
    /// Colours of added and removed lines.
    DiffColors, RedGreen { RedGreen = ("Red and green", "Rouge et vert"), BlueOrange = ("Blue and orange", "Bleu et orange"), }
}
choices! {
    /// How wide messages and the composer grow.
    ChatWidth, Comfortable { Comfortable = ("Comfortable", "Confortable"), Wide = ("Wide", "Large"), Full = ("Full width", "Pleine largeur"), }
}
choices! {
    /// How the composer shows the reasoning effort.
    EffortDisplay, Word { Word = ("Word", "Mot"), Bars = ("Bars", "Barres"), }
}
choices! {
    TimeFormat, System { System = ("System default", "Celui du système"), Twelve = ("12-hour", "12 heures"), TwentyFour = ("24-hour", "24 heures"), }
}
choices! {
    /// Where links to servers of the machine open.
    LocalLinks, Panel { Panel = ("The browser panel", "Le panneau navigateur"), Own = ("Your own browser", "Votre navigateur"), }
}
choices! {
    /// Which tool calls the conversation shows.
    ToolCalls, All {
        All = ("Show all", "Tout afficher"),
        /// Those that failed, and the running ones.
        Failures = ("Hide successful", "Masquer les réussis"),
        Hidden = ("Zen", "Zen"),
    }
}
choices! {
    /// Order of the projects in the pickers and in folder mode.
    ProjectOrder, Activity { Activity = ("Last activity", "Dernière activité"), Created = ("Date added", "Date d’ajout"), Manual = ("Manual", "Manuel"), }
}
choices! {
    /// How much things move. `Reduced` only lets them fade.
    Motion, Full { Full = ("Full", "Complètes"), Reduced = ("Reduced", "Réduites"), Off = ("Off", "Aucune"), }
}
choices! {
    /// Folded lists at the bottom of the sidebar.
    Shelf, Working { Working = ("Working", "En cours"), Snoozed = ("Snoozed", "En pause"), Settled = ("Settled", "Classés"), }
}
choices! {
    UsageMetric, Limits { Cost = ("Cost", "Coût"), Tokens = ("Tokens", "Tokens"), Limits = ("Limits", "Limites"), }
}
choices! {
    UsagePeriod, Month {
        Day = ("Past 24h", "24 h"),
        Week = ("7 days", "7 jours"),
        Month = ("30 days", "30 jours"),
        Quarter = ("90 days", "90 jours"),
        All = ("All time", "Depuis le début"),
    }
}
choices! {
    /// Blocks of the thread details card.
    DetailsItem, Workspace {
        Workspace = ("Workspace", "Espace de travail"),
        OpenIn = ("Open in editor", "Ouvrir dans l’éditeur"),
        Scripts = ("Project scripts", "Scripts du projet"),
        Branch = ("Branch", "Branche"),
        GitActions = ("Git actions", "Actions Git"),
        Changes = ("Changes", "Modifications"),
        Automations = ("Scheduled tasks", "Tâches planifiées"),
        Lineage = ("Lineage", "Filiation"),
        Tasks = ("Tasks", "Tâches"),
        Usage = ("Usage", "Utilisation"),
        Context = ("Context", "Contexte"),
    }
}

impl DetailsItem {
    /// Whether it shows until the user says otherwise.
    pub fn shown_at_first(self) -> bool {
        !matches!(
            self,
            Self::GitActions | Self::Tasks | Self::Usage | Self::Context
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrefsData {
    // Look
    pub language: Language,
    pub theme: Theme,
    /// One palette for each mode.
    pub palette_light: Palette,
    pub palette_dark: Palette,
    /// 50 to 200 percent.
    pub contrast: u16,
    /// Sizes of text in CSS pixels.
    pub interface_size: u16,
    pub prompt_size: u16,
    pub code_size: u16,
    pub terminal_font_size: u8,
    /// Font families put before the default ones. Empty for none.
    pub interface_font: String,
    pub prompt_font: String,
    pub code_font: String,
    pub terminal_font: String,
    pub font_smoothing: bool,
    pub motion: Motion,
    pub chat_width: ChatWidth,
    pub time_format: TimeFormat,

    // Frame. Sizes in CSS pixels.
    pub sidebar_open: bool,
    pub sidebar_width: f64,
    pub panel_width: f64,
    /// One panel width for every thread, instead of one for each.
    pub shared_panel_width: bool,
    pub drawer_height: f64,

    // Sidebar
    /// The threads of every machine of the account instead of those of the one on screen.
    pub all_machines: bool,
    /// Threads under their project instead of one flat list.
    pub folder_mode: bool,
    /// Working threads get a shelf of their own.
    pub working_shelf: bool,
    pub shelves_open: BTreeSet<Shelf>,
    /// Projects folded in folder mode.
    pub collapsed: BTreeSet<ProjectId>,
    /// Projects whose settled threads are listed in folder mode.
    pub settled_open: BTreeSet<ProjectId>,
    /// Shows threads of these projects only. Empty for all.
    pub project_filter: BTreeSet<ProjectId>,
    pub project_order: ProjectOrder,
    /// Projects whose past sessions were offered, and are not again.
    pub sessions_offered: BTreeSet<ProjectId>,
    /// How often each palette entry was chosen, to rank it.
    pub palette_opens: BTreeMap<String, u32>,

    // Confirmations
    pub confirm_delete: bool,
    pub confirm_archive: bool,
    pub confirm_unpin: bool,
    pub confirm_terminal_close: bool,

    // Conversation and composer
    pub send_key: SendKey,
    /// What the send key does while a turn runs. Ctrl+Enter does the other one.
    pub follow_up: Delivery,
    pub resize_images: bool,
    pub effort_display: EffortDisplay,
    /// Keeps branch and worktree controls under the composer once a thread started.
    pub composer_context: bool,
    pub tool_calls: ToolCalls,
    /// Opens a thread at the last message sent instead of its end.
    pub open_at_last_message: bool,
    pub local_links: LocalLinks,
    /// Id of the editor "Open in" uses.
    pub default_editor: Option<String>,
    /// Blocks of the details card the user showed or hid.
    pub details_items: BTreeMap<DetailsItem, bool>,
    /// Their order. Those missing come after, in the default order.
    pub details_order: Vec<DetailsItem>,

    // Code and changes
    pub wrap_code: bool,
    pub diff_layout: DiffLayout,
    pub diff_colors: DiffColors,
    pub diff_ignore_whitespace: bool,
    pub diff_files_collapsed: bool,
    pub diff_tree_open: bool,
    pub diff_tree_width: f64,
    /// Opens the changes or the pull request after a turn made some.
    pub proactive_panels: bool,
    /// `None` until the user chooses one.
    pub crew_view: Option<CrewView>,

    // Notifications
    /// Notify when a thread needs the user or ends while the page is hidden.
    pub notifications: bool,
    /// Finished turns stay quiet.
    pub notify_only_waiting: bool,
    /// A toast when another thread ends or needs something.
    pub notify_in_app: bool,
    /// A sound when a thread ends or needs something.
    pub notify_sound: bool,

    /// The newer release this device was already told about.
    pub update_seen: String,

    // Usage
    pub usage_metric: UsageMetric,
    pub usage_period: UsagePeriod,
    /// Bars fill with what was used instead of draining what is left.
    pub usage_show_used: bool,

    // Last choices in the new thread screen
    pub last_project: Option<ProjectId>,
    pub last_config: Option<RunConfig>,
    pub last_workspace: Option<WorkspaceKind>,
}

impl Default for PrefsData {
    fn default() -> Self {
        Self {
            language: Language::System,
            theme: Theme::System,
            palette_light: Palette::Standard,
            palette_dark: Palette::Standard,
            contrast: 100,
            interface_size: 16,
            prompt_size: 15,
            code_size: 13,
            terminal_font_size: 12,
            interface_font: String::new(),
            prompt_font: String::new(),
            code_font: String::new(),
            terminal_font: String::new(),
            font_smoothing: true,
            motion: Motion::Full,
            chat_width: ChatWidth::Comfortable,
            time_format: TimeFormat::System,
            sidebar_open: true,
            sidebar_width: 256.0,
            panel_width: 540.0,
            shared_panel_width: false,
            drawer_height: 280.0,
            all_machines: false,
            folder_mode: false,
            working_shelf: true,
            shelves_open: BTreeSet::new(),
            collapsed: BTreeSet::new(),
            settled_open: BTreeSet::new(),
            project_filter: BTreeSet::new(),
            project_order: ProjectOrder::Activity,
            sessions_offered: BTreeSet::new(),
            palette_opens: BTreeMap::new(),
            confirm_delete: true,
            confirm_archive: false,
            confirm_unpin: false,
            confirm_terminal_close: true,
            send_key: SendKey::Enter,
            follow_up: Delivery::Steer,
            resize_images: true,
            effort_display: EffortDisplay::Word,
            composer_context: false,
            tool_calls: ToolCalls::All,
            open_at_last_message: false,
            local_links: LocalLinks::Panel,
            default_editor: None,
            details_items: BTreeMap::new(),
            details_order: Vec::new(),
            wrap_code: true,
            diff_layout: DiffLayout::Unified,
            diff_colors: DiffColors::RedGreen,
            diff_ignore_whitespace: true,
            diff_files_collapsed: true,
            diff_tree_open: false,
            diff_tree_width: 256.0,
            proactive_panels: false,
            crew_view: None,
            notifications: false,
            notify_only_waiting: false,
            notify_in_app: false,
            notify_sound: true,
            update_seen: String::new(),
            usage_metric: UsageMetric::Limits,
            usage_period: UsagePeriod::Month,
            usage_show_used: false,
            last_project: None,
            last_config: None,
            last_workspace: None,
        }
    }
}

impl PrefsData {
    /// Keeps the numbers a slider or an older version could push out of range.
    fn checked(mut self) -> Self {
        self.contrast = self.contrast.clamp(50, 200);
        self.interface_size = self.interface_size.clamp(12, 20);
        self.prompt_size = self.prompt_size.clamp(12, 20);
        self.code_size = self.code_size.clamp(10, 18);
        self.terminal_font_size = self.terminal_font_size.clamp(8, 24);
        self
    }

    /// The palette of a mode.
    pub fn palette(&self, dark: bool) -> Palette {
        if dark {
            self.palette_dark
        } else {
            self.palette_light
        }
    }

    /// The blocks of the details card, in the order of the user.
    pub fn details(&self) -> Vec<DetailsItem> {
        let rest = DetailsItem::ALL
            .iter()
            .filter(|item| !self.details_order.contains(item));
        self.details_order.iter().chain(rest).copied().collect()
    }

    pub fn shows_detail(&self, item: DetailsItem) -> bool {
        self.details_items
            .get(&item)
            .copied()
            .unwrap_or_else(|| item.shown_at_first())
    }
}

/// What earlier versions stored for a setting nobody had touched. They kept every value,
/// so only this tells a choice from a default of the time.
fn old_defaults() -> Map<String, Value> {
    let Value::Object(old) = json!({
        "sidebar_width": 272.0,
        "panel_width": 520.0,
        "drawer_height": 260.0,
        "follow_up": "queue",
        "diff_ignore_whitespace": false,
        "wrap_code": false,
        "terminal_font_size": 13,
    }) else {
        return Map::new();
    };
    old
}

fn as_object(data: &PrefsData) -> Map<String, Value> {
    match serde_json::to_value(data) {
        Ok(Value::Object(object)) => object,
        _ => Map::new(),
    }
}

/// Reads stored preferences field by field: one unreadable value, from another
/// version for instance, falls back to its default without losing the others.
fn lenient(stored: &str) -> PrefsData {
    let Ok(Value::Object(mut stored)) = serde_json::from_str(stored) else {
        return PrefsData::default();
    };
    if stored.remove(VERSION_KEY).is_none() {
        let old = old_defaults();
        stored.retain(|key, value| old.get(key) != Some(value));
    }
    let mut kept = Map::new();
    for (key, value) in stored {
        let alone = Map::from_iter([(key.clone(), value.clone())]);
        if serde_json::from_value::<PrefsData>(Value::Object(alone)).is_ok() {
            kept.insert(key, value);
        }
    }
    serde_json::from_value::<PrefsData>(Value::Object(kept))
        .unwrap_or_default()
        .checked()
}

/// What is stored: the choices, without the defaults.
fn sparse(data: &PrefsData) -> Map<String, Value> {
    let default = as_object(&PrefsData::default());
    let mut object = as_object(data);
    object.retain(|key, value| default.get(key) != Some(value));
    object.insert(VERSION_KEY.to_owned(), VERSION.into());
    object
}

fn load() -> PrefsData {
    let mut data = storage::get(KEY).map_or_else(PrefsData::default, |text| lenient(&text));
    // Had a key of its own before.
    const OLD_TOOL_CALLS: &str = "rustycrew.tool_calls";
    if let Some(choice) = storage::get_json(OLD_TOOL_CALLS) {
        data.tool_calls = choice;
        storage::remove(OLD_TOOL_CALLS);
        storage::set(KEY, &sparse(&data));
    }
    data
}

impl Language {
    /// The language to show on a browser whose own is `system`, a tag such as `fr-FR`.
    pub fn resolve(self, system: &str) -> Lang {
        match self {
            Self::System => Lang::from_tag(system),
            Self::English => Lang::En,
            Self::French => Lang::Fr,
        }
    }
}

/// The language the preferences ask for on this device.
fn language(choice: Language) -> Lang {
    // The client of the site stays in English, as the site does, unless asked otherwise.
    let system = if cfg!(feature = "demo") {
        None
    } else {
        window().navigator().language()
    };
    choice.resolve(system.as_deref().unwrap_or_default())
}

/// Sets the language of everything shown from now on. To call before the first view.
pub(crate) fn apply_language() {
    let lang = language(load().language);
    rustycrew_i18n::set(lang);
    if let Some(root) = document().document_element() {
        let _ = root.set_attribute("lang", lang.tag());
    }
}

#[derive(Clone, Copy)]
pub struct Prefs {
    data: RwSignal<PrefsData>,
    /// Whether the page is dark now, whatever decided it.
    pub dark: Memo<bool>,
    /// Everything the stylesheets take from the preferences, for what paints by itself.
    pub look: Memo<Look>,
}

impl Prefs {
    /// Loads the preferences, applies the look and follows changes made in other tabs.
    pub fn start() -> Self {
        let data = RwSignal::new(load());
        window_event_listener(leptos::ev::storage, move |event| {
            if event.key().as_deref() == Some(KEY) {
                data.set(load());
            }
        });
        let system_dark = look::system_dark();
        let dark = Memo::new(move |_| match data.with(|p| p.theme) {
            Theme::System => system_dark.get(),
            Theme::Light => false,
            Theme::Dark => true,
        });
        let still = look::system_still();
        let look = Memo::new(move |_| data.with(|p| Look::of(p, dark.get(), still.get())));
        Effect::new(move || look.with(Look::apply));
        // Texts are written once: another language shows after the page starts again.
        Effect::new(move || {
            if language(data.with(|p| p.language)) != rustycrew_i18n::lang() {
                let _ = location().reload();
            }
        });
        Self { data, dark, look }
    }

    /// Reads and tracks. Use [`Prefs::memo`] where unrelated changes must not rerun a view.
    pub fn with<T>(&self, read: impl FnOnce(&PrefsData) -> T) -> T {
        self.data.with(read)
    }

    pub fn with_untracked<T>(&self, read: impl FnOnce(&PrefsData) -> T) -> T {
        self.data.with_untracked(read)
    }

    pub fn memo<T: PartialEq + Send + Sync + 'static>(
        &self,
        read: impl Fn(&PrefsData) -> T + Send + Sync + 'static,
    ) -> Memo<T> {
        let data = self.data;
        Memo::new(move |_| data.with(&read))
    }

    /// Changes and stores the preferences.
    pub fn update(&self, change: impl FnOnce(&mut PrefsData)) {
        self.preview(change);
        self.data
            .with_untracked(|data| storage::set(KEY, &sparse(data)));
    }

    /// Changes them without storing, for values that move with the pointer.
    pub fn preview(&self, change: impl FnOnce(&mut PrefsData)) {
        self.data.update(change);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(data: &PrefsData) -> String {
        serde_json::to_string(&sparse(data)).unwrap()
    }

    #[test]
    fn the_language_follows_the_system_until_one_is_chosen() {
        assert_eq!(Language::System.resolve("fr-FR"), Lang::Fr);
        assert_eq!(Language::System.resolve("de-DE"), Lang::En);
        assert_eq!(Language::System.resolve(""), Lang::En);
        assert_eq!(Language::English.resolve("fr-FR"), Lang::En);
        assert_eq!(Language::French.resolve("en-US"), Lang::Fr);
        let data = lenient(r#"{"version":2,"language":"french"}"#);
        assert_eq!(data.language, Language::French);
    }

    #[test]
    fn preferences_round_trip() {
        let mut data = PrefsData {
            theme: Theme::Dark,
            panel_width: 401.5,
            follow_up: Delivery::Queue,
            wrap_code: false,
            ..PrefsData::default()
        };
        data.collapsed.insert("p".into());
        data.details_items.insert(DetailsItem::Tasks, true);
        assert_eq!(lenient(&stored(&data)), data);
    }

    #[test]
    fn only_choices_are_stored() {
        assert_eq!(stored(&PrefsData::default()), r#"{"version":2}"#);
        let data = PrefsData {
            contrast: 60,
            ..PrefsData::default()
        };
        assert_eq!(sparse(&data).len(), 2);
    }

    #[test]
    fn old_defaults_give_way_to_the_new_ones() {
        let data = lenient(
            r#"{"theme":"dark","sidebar_width":272.0,"panel_width":520.0,"drawer_height":260.0,
                "follow_up":"queue","diff_ignore_whitespace":false,"wrap_code":false,
                "terminal_font_size":13,"last_panel":"git"}"#,
        );
        let expected = PrefsData {
            theme: Theme::Dark,
            ..PrefsData::default()
        };
        assert_eq!(data, expected);
        assert_eq!(data.follow_up, Delivery::Steer);
        assert!(data.diff_ignore_whitespace && data.wrap_code);
    }

    #[test]
    fn old_choices_stay() {
        let data = lenient(
            r#"{"sidebar_width":300,"follow_up":"steer","wrap_code":true,"terminal_font_size":15}"#,
        );
        assert_eq!(data.sidebar_width, 300.0);
        assert_eq!(data.terminal_font_size, 15);
        // Chosen again since, the old default is a choice.
        let data = lenient(r#"{"version":2,"follow_up":"queue","wrap_code":false}"#);
        assert_eq!(data.follow_up, Delivery::Queue);
        assert!(!data.wrap_code);
    }

    #[test]
    fn a_setting_that_is_gone_is_ignored() {
        let data = lenient(r#"{"version":2,"glass":60,"contrast":120}"#);
        let expected = PrefsData {
            contrast: 120,
            ..PrefsData::default()
        };
        assert_eq!(data, expected);
        assert_eq!(stored(&data), r#"{"contrast":120,"version":2}"#);
    }

    #[test]
    fn unreadable_values_fall_back_one_by_one() {
        let data = lenient(
            r#"{"theme":"sepia","panel_width":"wide","sidebar_width":300,"unknown":1,"shared_panel_width":true}"#,
        );
        assert_eq!(data.theme, Theme::System);
        assert_eq!(data.panel_width, 540.0);
        assert_eq!(data.sidebar_width, 300.0);
        assert!(data.shared_panel_width);
    }

    #[test]
    fn numbers_stay_in_range() {
        let data = lenient(r#"{"contrast":500,"interface_size":11,"code_size":19}"#);
        assert_eq!(data.contrast, 200);
        assert_eq!((data.interface_size, data.code_size), (12, 18));
        let data = lenient(r#"{"contrast":50,"interface_size":20,"code_size":10}"#);
        assert_eq!(data.contrast, 50);
        assert_eq!((data.interface_size, data.code_size), (20, 10));
        assert_eq!(lenient(r#"{"contrast":-1}"#).contrast, 100);
    }

    #[test]
    fn broken_storage_means_defaults() {
        for text in ["", "null", "[]", "{", "3", "{}"] {
            assert_eq!(lenient(text), PrefsData::default(), "{text}");
        }
    }

    #[test]
    fn details_keep_the_order_of_the_user_and_miss_none() {
        let mut data = PrefsData::default();
        assert_eq!(data.details(), DetailsItem::ALL);
        data.details_order = vec![DetailsItem::Changes, DetailsItem::Workspace];
        let order = data.details();
        assert_eq!(order.len(), DetailsItem::ALL.len());
        assert_eq!(order[..2], [DetailsItem::Changes, DetailsItem::Workspace]);
        assert!(data.shows_detail(DetailsItem::Changes));
        assert!(!data.shows_detail(DetailsItem::Tasks));
        data.details_items.insert(DetailsItem::Changes, false);
        assert!(!data.shows_detail(DetailsItem::Changes));
    }
}
