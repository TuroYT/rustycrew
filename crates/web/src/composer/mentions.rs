//! What `@`, `/`, `$` and `#` offer while typing, in a drawer on top of the composer.
//! Styles: `styles/composer.css`.

use super::input::{AppCommand, Ask};
use super::text::Trigger;
use crate::app::App;
use crate::fuzzy;
use crate::panel::FileIcon;
use crate::ui::{Badge, BadgeKind, Glyph, Icon, PrMark};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::rpc::Rpc;
use rustycrew_proto::{AgentInfo, Driver, PrState, PrSummary, Skill, SkillSource};

/// Files and pull requests shown at most.
pub const FOUND_SHOWN: u32 = 30;
/// Typing is searched once it pauses this long.
const PAUSE_MS: u32 = 120;
/// Commands and skills shown at most, for an agent with a long list.
const COMMANDS_SHOWN: usize = 60;

/// Where the message is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The screen that starts a thread.
    Start,
    Thread,
    /// A conversation beside a thread.
    Side,
}

/// What choosing a line does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Mention this path.
    File(String),
    /// Mention this skill.
    Skill(String),
    /// Write this instead of what was typed: a command of the agent, or a pull request.
    Text(String),
    /// Run this command of the app now.
    App(AppCommand),
}

/// What stands before a line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Face {
    Icon(Icon),
    /// The mark of the file at this path.
    File(String),
    Pr(PrState),
}

/// One line of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub pick: Pick,
    pub face: Face,
    pub name: String,
    /// Indices of the characters of `name` that matched the query.
    pub name_marks: Vec<usize>,
    pub detail: String,
    pub detail_marks: Vec<usize>,
    /// Where a skill comes from.
    pub badge: Option<(Icon, String)>,
    /// Why the line cannot be chosen.
    pub off: Option<String>,
}

impl Entry {
    fn new(pick: Pick, face: Face, name: String, detail: String) -> Self {
        Self {
            pick,
            face,
            name,
            name_marks: Vec::new(),
            detail,
            detail_marks: Vec::new(),
            badge: None,
            off: None,
        }
    }
}

/// A file path as a file name and the folder it is in, with the matches in each.
pub fn file_entry(path: &str, query: &str) -> Entry {
    let marks = fuzzy::find(query, path)
        .map(|found| found.chars)
        .unwrap_or_default();
    let (dir, name) = split_path(path);
    // Indices count characters of the whole path.
    let dir_chars = dir.chars().count();
    let name_marks = marks
        .iter()
        .filter(|at| **at >= dir_chars)
        .map(|at| at - dir_chars)
        .collect();
    let detail_marks = marks.into_iter().filter(|at| *at < dir_chars).collect();
    let face = if path.ends_with('/') {
        Face::Icon(Icon::Folder)
    } else {
        Face::File(path.to_owned())
    };
    Entry {
        name_marks,
        detail_marks,
        ..Entry::new(
            Pick::File(path.to_owned()),
            face,
            name.to_owned(),
            dir.to_owned(),
        )
    }
}

/// `src/ui/` and `button.rs` for `src/ui/button.rs`. The folder keeps its last slash, and
/// one that is mentioned itself is named by its last part.
pub fn split_path(path: &str) -> (&str, &str) {
    let body = path.strip_suffix('/').unwrap_or(path);
    match body.rfind('/') {
        Some(at) => path.split_at(at + 1),
        None => ("", path),
    }
}

/// The commands that match what was typed after the slash: those of the app, those of the
/// agent, then the skills.
pub fn slash_entries(
    query: &str,
    agent: Option<&AgentInfo>,
    skills: &[Skill],
    place: Place,
    first: bool,
) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    let can_plan = agent.is_some_and(|agent| agent.capabilities.plan);
    for (name, detail) in AppCommand::ALL {
        let command = match name {
            "new" if place == Place::Thread => AppCommand::New,
            "fork" if place == Place::Thread => AppCommand::Fork,
            "side" if place == Place::Thread => AppCommand::Side(Ask::default()),
            "clear" if place != Place::Start => AppCommand::Clear,
            "plan" => AppCommand::Plan,
            "model" => AppCommand::Model(None),
            "usage-limits" => AppCommand::UsageLimits,
            _ => continue,
        };
        let icon = match command {
            AppCommand::New => Icon::SquarePen,
            AppCommand::Fork => Icon::GitFork,
            AppCommand::Side(_) => Icon::MessageCircle,
            AppCommand::Clear => Icon::Eraser,
            AppCommand::Plan => Icon::ListTodo,
            AppCommand::Model(_) => Icon::Bot,
            AppCommand::UsageLimits => Icon::Gauge,
        };
        let off = (command == AppCommand::Plan && !can_plan).then(|| {
            let who = agent.map_or(t!("This agent", "Cet agent"), |agent| agent.name.as_str());
            tf!("{who} has no plan mode", "{who} n’a pas de mode plan")
        });
        all.push(Entry {
            off,
            ..Entry::new(
                Pick::App(command),
                Face::Icon(icon),
                format!("/{name}"),
                detail.get().to_owned(),
            )
        });
    }
    // An agent reads its commands at the start of a message only.
    let commands = agent.filter(|_| first).map(|agent| &agent.commands);
    for command in commands.into_iter().flatten() {
        // The app answers these itself, and skills have their own lines.
        let known = AppCommand::ALL
            .iter()
            .any(|(name, _)| *name == command.name)
            || command.name == "btw"
            || skills.iter().any(|skill| skill.name == command.name);
        if known {
            continue;
        }
        let detail = [&command.description, &command.argument_hint]
            .into_iter()
            .find(|text| !text.trim().is_empty())
            .map_or(
                t!("Run provider command", "Lancer la commande du fournisseur"),
                String::as_str,
            );
        all.push(Entry::new(
            Pick::Text(format!("/{}", command.name)),
            Face::Icon(Icon::SquareTerminal),
            format!("/{}", command.name),
            detail.to_owned(),
        ));
    }
    all.extend(skills.iter().map(|skill| skill_entry(skill, agent, first)));
    ranked(query, all)
}

/// The skills that match what was typed after the dollar.
pub fn skill_entries(
    query: &str,
    skills: &[Skill],
    agent: Option<&AgentInfo>,
    first: bool,
) -> Vec<Entry> {
    let all = skills
        .iter()
        .map(|skill| {
            let mut entry = skill_entry(skill, agent, first);
            entry.name.clone_from(&skill.name);
            if let Some((_, name)) = &mut entry.badge {
                *name = tf!("{name} Skill", "Skill · {name}");
            }
            entry
        })
        .collect();
    ranked(query, all)
}

fn skill_entry(skill: &Skill, agent: Option<&AgentInfo>, first: bool) -> Entry {
    let (icon, source) = match skill.source {
        SkillSource::App => (Icon::Blocks, t!("App", "Application")),
        SkillSource::Project => (Icon::Folder, common::PROJECT.get()),
        SkillSource::Personal => (Icon::UserRound, t!("Personal", "Personnel")),
        SkillSource::System => (Icon::Settings, t!("System", "Système")),
        SkillSource::Provider => (Icon::Package, t!("Provider", "Fournisseur")),
        SkillSource::Unknown => (Icon::Package, t!("Other", "Autre")),
    };
    // Claude Code runs a skill as a command, which has to come first.
    let as_command = first && agent.is_some_and(|agent| agent.driver == Driver::Claude);
    let pick = if as_command {
        Pick::Text(format!("/{}", skill.name))
    } else {
        Pick::Skill(skill.name.clone())
    };
    Entry {
        badge: Some((icon, source.to_owned())),
        ..Entry::new(
            pick,
            Face::Icon(Icon::Blocks),
            format!("/skill:{}", skill.name),
            skill.description.clone(),
        )
    }
}

/// Best matches first, with the letters that matched. Everything, in order, without a query.
fn ranked(query: &str, all: Vec<Entry>) -> Vec<Entry> {
    // The sign before the name is not what one types after it.
    let bare = |entry: &Entry| {
        let name = entry.name.as_str();
        let name = name
            .strip_prefix("/skill:")
            .or_else(|| name.strip_prefix('/'))
            .unwrap_or(name);
        (
            entry.name.chars().count() - name.chars().count(),
            name.to_owned(),
        )
    };
    let mut found: Vec<Entry> = fuzzy::rank(query, all, |entry| {
        format!("{} {}", bare(entry).1, entry.detail)
    })
    .into_iter()
    .map(|(mut entry, found)| {
        // Marks are over the bare name, then a space, then the detail.
        let (sign, name) = bare(&entry);
        let name_len = name.chars().count();
        let (name_marks, rest): (Vec<usize>, Vec<usize>) =
            found.chars.iter().partition(|at| **at < name_len);
        entry.name_marks = name_marks.into_iter().map(|at| at + sign).collect();
        entry.detail_marks = rest
            .into_iter()
            .filter(|at| *at > name_len)
            .map(|at| at - name_len - 1)
            .collect();
        entry
    })
    .collect();
    found.truncate(COMMANDS_SHOWN);
    found
}

/// A pull request. What is written is its number, which agents and GitHub both read.
pub fn pr_entry(pr: &PrSummary) -> Entry {
    Entry::new(
        Pick::Text(format!("#{}", pr.number)),
        Face::Pr(pr.state),
        format!("#{}", pr.number),
        pr.title.clone(),
    )
}

/// The next line that can be chosen, going round. Stays where it is when none can.
pub fn step(current: usize, enabled: &[bool], by: isize) -> usize {
    let len = enabled.len() as isize;
    if len == 0 {
        return 0;
    }
    (1..=len)
        .map(|n| (current as isize + n * by).rem_euclid(len) as usize)
        .find(|at| enabled[*at])
        .unwrap_or(current)
}

/// The line to start on: the first that can be chosen.
pub fn first_enabled(enabled: &[bool]) -> usize {
    enabled.iter().position(|on| *on).unwrap_or(0)
}

/// Things looked up on the server as the user types.
pub struct Lookup<T: Send + Sync + 'static> {
    pub found: RwSignal<Vec<T>>,
    pub loading: RwSignal<bool>,
    pub failed: RwSignal<Option<String>>,
    /// Number of the last call. An older answer is dropped.
    latest: StoredValue<u64>,
}

// Derived, they would ask the same of what is looked up.
impl<T: Send + Sync + 'static> Copy for Lookup<T> {}
impl<T: Send + Sync + 'static> Clone for Lookup<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T: Send + Sync + 'static> Lookup<T> {
    pub fn new() -> Self {
        Self {
            found: RwSignal::new(Vec::new()),
            loading: RwSignal::new(false),
            failed: RwSignal::new(None),
            latest: StoredValue::new(0),
        }
    }

    /// Forgets what was found and any call on its way.
    pub fn clear(&self) {
        self.latest.update_value(|latest| *latest += 1);
        self.found.set(Vec::new());
        self.loading.set(false);
        self.failed.set(None);
    }

    /// Asks, after a short pause when `paused` so that fast typing makes one call. What was
    /// found before stays until the answer comes.
    pub fn ask<R: Rpc<Output = Vec<T>> + 'static>(&self, app: App, call: R, paused: bool) {
        let this = *self;
        this.latest.update_value(|latest| *latest += 1);
        let mine = this.latest.get_value();
        this.loading.set(true);
        spawn_local(async move {
            if paused {
                gloo_timers::future::TimeoutFuture::new(PAUSE_MS).await;
            }
            if this.latest.try_get_value() != Some(mine) {
                return;
            }
            let answer = app.net.call(call).await;
            if this.latest.try_get_value() != Some(mine) {
                return;
            }
            let (found, failed) = match answer {
                Ok(found) => (found, None),
                Err(error) => (Vec::new(), Some(error.message)),
            };
            let _ = this.found.try_set(found);
            let _ = this.failed.try_set(failed);
            let _ = this.loading.try_set(false);
        });
    }
}

/// The words of a list with nothing in it.
pub fn nothing(trigger: Trigger, query: &str, loading: bool, failed: Option<&str>) -> String {
    match (trigger, loading, failed) {
        (Trigger::At, true, _) => t!(
            "Searching workspace files...",
            "Recherche dans les fichiers…"
        )
        .into(),
        (Trigger::Hash, true, _) => {
            t!("Finding pull request...", "Recherche de la pull request…").into()
        }
        (Trigger::Dollar, true, _) => {
            t!("Searching workspace skills...", "Recherche des skills…").into()
        }
        (Trigger::At, _, Some(why)) => tf!(
            "The files could not be searched: {why}",
            "Impossible de chercher dans les fichiers : {why}"
        ),
        (Trigger::Hash, _, Some(why)) => tf!(
            "The pull requests could not be read: {why}",
            "Impossible de lire les pull requests : {why}"
        ),
        (Trigger::Dollar, _, Some(why)) => tf!(
            "The skills could not be read: {why}",
            "Impossible de lire les skills : {why}"
        ),
        (Trigger::At, ..) => t!(
            "No matching files or folders.",
            "Aucun fichier ni dossier trouvé."
        )
        .into(),
        (Trigger::Hash, ..) if query.is_empty() => t!(
            "No pull requests found in this repository.",
            "Aucune pull request dans ce dépôt."
        )
        .into(),
        (Trigger::Hash, ..) => tf!(
            "No pull request matches {query}.",
            "Aucune pull request ne correspond à {query}."
        ),
        (Trigger::Dollar, ..) => t!(
            "No skills found. Try / to browse provider commands.",
            "Aucun skill trouvé. Tapez / pour voir les commandes du fournisseur."
        )
        .into(),
        (Trigger::Slash, ..) => t!("No matching command.", "Aucune commande trouvée.").into(),
    }
}

/// The names of the lists, for screen readers.
pub fn title(trigger: Trigger) -> &'static str {
    match trigger {
        Trigger::At => t!("Files and folders", "Fichiers et dossiers"),
        Trigger::Hash => t!("Pull requests", "Pull requests"),
        Trigger::Slash => t!("Commands", "Commandes"),
        Trigger::Dollar => t!("Skills", "Skills"),
    }
}

/// The list above the field. The field keeps the focus and handles the keys.
#[component]
pub fn Suggest(
    #[prop(into)] label: Signal<&'static str>,
    /// Used to build the ids the field points to.
    id: u64,
    #[prop(into)] entries: Signal<Vec<Entry>>,
    /// Shown instead of the lines when there are none.
    #[prop(into)]
    empty: Signal<String>,
    /// The line the keys are on.
    current: RwSignal<usize>,
    #[prop(into)] on_pick: Callback<usize>,
) -> impl IntoView {
    Effect::new(move || {
        let line = format!("suggest-{id}-{}", current.get());
        if let Some(line) = document().get_element_by_id(&line) {
            crate::ui::scroll_to(&line);
        }
    });
    let rows = move || {
        entries
            .get()
            .into_iter()
            .enumerate()
            .map(|(at, entry)| {
                let is_current = Memo::new(move |_| current.get() == at);
                let is_off = entry.off.is_some();
                view! {
                    <div
                        class="suggest-item" role="option" id=format!("suggest-{id}-{at}")
                        class:current=is_current
                        aria-selected=move || if is_current.get() { "true" } else { "false" }
                        aria-disabled=is_off.then_some("true")
                        // The field must keep the focus.
                        on:mousedown=|event| event.prevent_default()
                        on:pointermove=move |_| {
                            if current.get_untracked() != at {
                                current.set(at);
                            }
                        }
                        on:click=move |_| on_pick.run(at)
                    >
                        {match entry.face {
                            Face::Icon(icon) => view! { <Glyph icon/> }.into_any(),
                            Face::File(path) => view! { <FileIcon path=&path/> }.into_any(),
                            Face::Pr(state) => view! { <PrMark state=Signal::stored(state)/> }.into_any(),
                        }}
                        <span class="suggest-name" dir="ltr">{marked(&entry.name, &entry.name_marks)}</span>
                        <span class="suggest-detail" dir="auto">
                            {match entry.off {
                                Some(why) => why.into_any(),
                                None => marked(&entry.detail, &entry.detail_marks).into_any(),
                            }}
                        </span>
                        {entry.badge.map(|(icon, name)| view! {
                            <Badge kind=BadgeKind::Secondary small=true><Glyph icon/>{name}</Badge>
                        })}
                    </div>
                }
            })
            .collect_view()
    };
    view! {
        <div class="shelf-banner suggest" role="listbox" aria-label=label id=format!("suggest-{id}")>
            {rows}
            <Show when=move || entries.with(Vec::is_empty)>
                <p class="suggest-empty" role="status">{move || empty.get()}</p>
            </Show>
        </div>
    }
}

/// Text with the matched characters wrapped in `<mark>`.
fn marked(text: &str, marks: &[usize]) -> impl IntoView + use<> {
    fuzzy::runs(text, marks)
        .into_iter()
        .map(|(run, hit)| {
            if hit {
                view! { <mark>{run}</mark> }.into_any()
            } else {
                run.into_any()
            }
        })
        .collect_view()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::{Capabilities, Driver, SlashCommand};

    fn agent(commands: &[(&str, &str, &str)]) -> AgentInfo {
        AgentInfo {
            id: "a".into(),
            name: "Claude Code".into(),
            driver: Driver::Claude,
            status: rustycrew_proto::AgentStatus::Ready,
            version: None,
            models: Vec::new(),
            default_model: None,
            commands: commands
                .iter()
                .map(|(name, description, hint)| SlashCommand {
                    name: (*name).into(),
                    description: (*description).into(),
                    argument_hint: (*hint).into(),
                })
                .collect(),
            capabilities: Capabilities::default(),
        }
    }

    fn names(entries: &[Entry]) -> Vec<&str> {
        entries.iter().map(|entry| entry.name.as_str()).collect()
    }

    #[test]
    fn paths_split_into_folder_and_name() {
        assert_eq!(split_path("src/ui/button.rs"), ("src/ui/", "button.rs"));
        assert_eq!(split_path("Cargo.toml"), ("", "Cargo.toml"));
        assert_eq!(split_path("dir/"), ("", "dir/"));
        assert_eq!(split_path("a/dir/"), ("a/", "dir/"));
        assert_eq!(split_path(""), ("", ""));
    }

    #[test]
    fn matches_are_shared_between_the_folder_and_the_name() {
        let entry = file_entry("src/ui/button.rs", "button");
        assert_eq!(entry.name, "button.rs");
        assert_eq!(entry.name_marks, [0, 1, 2, 3, 4, 5]);
        assert!(entry.detail_marks.is_empty());

        let entry = file_entry("src/ui/button.rs", "ui bu");
        assert_eq!(entry.detail_marks, [4, 5]);
        assert_eq!(entry.name_marks, [0, 1]);

        // Characters, not bytes, however wide they are.
        let entry = file_entry("été/🦀/lisez.md", "lis");
        assert_eq!(entry.detail, "été/🦀/");
        assert_eq!(entry.name_marks, [0, 1, 2]);

        let none = file_entry("a/b.rs", "zzz");
        assert!(none.name_marks.is_empty() && none.detail_marks.is_empty());
        assert!(file_entry("a/b.rs", "").name_marks.is_empty());
    }

    fn skill(name: &str, source: SkillSource) -> Skill {
        Skill {
            name: name.into(),
            description: "What it does".into(),
            source,
            path: None,
            agent: "a".into(),
        }
    }

    #[test]
    fn commands_of_the_app_then_of_the_agent_then_skills() {
        let claude = agent(&[
            ("compact", "Free context", ""),
            ("review", "", "<pr>"),
            ("odd", " ", ""),
            // The app answers this one, and the next one is a skill.
            ("model", "Its own", ""),
            ("tidy", "Its own", ""),
        ]);
        let skills = [skill("tidy", SkillSource::Project)];
        let all = slash_entries("", Some(&claude), &skills, Place::Thread, true);
        assert_eq!(
            names(&all),
            [
                "/new",
                "/fork",
                "/side",
                "/clear",
                "/plan",
                "/model",
                "/usage-limits",
                "/compact",
                "/review",
                "/odd",
                "/skill:tidy"
            ]
        );
        assert_eq!(all[8].detail, "<pr>");
        assert_eq!(all[9].detail, "Run provider command");
        assert_eq!(all[10].badge, Some((Icon::Folder, "Project".into())));
        // In the middle of a message an agent does not read its commands.
        let later = slash_entries("", Some(&claude), &skills, Place::Thread, false);
        assert_eq!(
            names(&later),
            [
                "/new",
                "/fork",
                "/side",
                "/clear",
                "/plan",
                "/model",
                "/usage-limits",
                "/skill:tidy"
            ]
        );
    }

    #[test]
    fn a_side_conversation_has_no_other_beside_it() {
        // The app answers `/btw` itself, in the place of the agent.
        let claude = agent(&[("btw", "Its own", "")]);
        let all = slash_entries("", Some(&claude), &[], Place::Side, true);
        assert_eq!(names(&all), ["/clear", "/plan", "/model", "/usage-limits"]);
    }

    #[test]
    fn a_new_thread_has_nothing_to_fork_or_leave() {
        let all = slash_entries("", None, &[], Place::Start, true);
        assert_eq!(names(&all), ["/plan", "/model", "/usage-limits"]);
    }

    #[test]
    fn plan_is_explained_when_the_agent_has_none() {
        let claude = agent(&[]);
        let all = slash_entries("pla", Some(&claude), &[], Place::Thread, true);
        assert_eq!(all[0].off.as_deref(), Some("Claude Code has no plan mode"));
        let nobody = slash_entries("pla", None, &[], Place::Thread, true);
        assert!(
            nobody[0]
                .off
                .as_deref()
                .is_some_and(|why| why.starts_with("This agent"))
        );
    }

    #[test]
    fn a_skill_is_a_command_for_claude_and_a_mention_elsewhere() {
        let skills = [skill("tidy", SkillSource::App)];
        let mut someone = agent(&[]);
        let pick = |agent: &AgentInfo, first| {
            skill_entries("", &skills, Some(agent), first)[0]
                .pick
                .clone()
        };
        assert_eq!(pick(&someone, true), Pick::Text("/tidy".into()));
        assert_eq!(pick(&someone, false), Pick::Skill("tidy".into()));
        someone.driver = Driver::Codex;
        assert_eq!(pick(&someone, true), Pick::Skill("tidy".into()));
        let shown = &skill_entries("tid", &skills, Some(&someone), true)[0];
        assert_eq!(
            (shown.name.as_str(), &shown.name_marks[..]),
            ("tidy", &[0, 1, 2][..])
        );
        assert_eq!(shown.badge, Some((Icon::Blocks, "App Skill".into())));
    }

    #[test]
    fn typing_narrows_the_commands_and_marks_the_letters() {
        let claude = agent(&[("compact", "Free context", ""), ("zap", "Frobnicate", "")]);
        let find = |query: &str| slash_entries(query, Some(&claude), &[], Place::Thread, true);
        // After the slash, so one more than in `compact`.
        assert_eq!(names(&find("com"))[0], "/compact");
        assert_eq!(find("com")[0].name_marks, [1, 2, 3]);
        let other = find("frobn");
        assert_eq!(names(&other), ["/zap"]);
        assert!(other[0].name_marks.is_empty());
        assert_eq!(other[0].detail_marks, [0, 1, 2, 3, 4]);
        assert!(find("zzzz").is_empty());
        // The prefix of a skill is no part of its name.
        let skills = [skill("été", SkillSource::System)];
        let found = slash_entries("ét", Some(&claude), &skills, Place::Thread, true);
        assert_eq!(found[0].name_marks, [7, 8]);
    }

    #[test]
    fn a_very_long_list_is_cut() {
        let many: Vec<Skill> = (0..200)
            .map(|n| skill(&format!("skill-{n}"), SkillSource::App))
            .collect();
        assert_eq!(skill_entries("", &many, None, true).len(), COMMANDS_SHOWN);
    }

    #[test]
    fn an_empty_list_says_what_it_looked_for() {
        let words = |query: &str, loading, failed| nothing(Trigger::Hash, query, loading, failed);
        assert_eq!(words("", true, None), "Finding pull request...");
        assert_eq!(words("12", false, None), "No pull request matches 12.");
        assert!(words("", false, None).starts_with("No pull requests found"));
        assert!(words("", false, Some("gh is missing.")).ends_with("gh is missing."));
    }

    #[test]
    fn the_keys_go_round_and_skip_what_cannot_be_chosen() {
        let enabled = [true, false, true, true];
        assert_eq!(step(0, &enabled, 1), 2);
        assert_eq!(step(3, &enabled, 1), 0);
        assert_eq!(step(0, &enabled, -1), 3);
        assert_eq!(step(2, &enabled, -1), 0);
        assert_eq!(step(1, &[false, false], 1), 1);
        assert_eq!(step(0, &[], 1), 0);
        assert_eq!(step(0, &[true], 1), 0);
        assert_eq!(first_enabled(&[false, true]), 1);
        assert_eq!(first_enabled(&[false]), 0);
        assert_eq!(first_enabled(&[]), 0);
    }
}
