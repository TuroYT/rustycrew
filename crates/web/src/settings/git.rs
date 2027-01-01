//! Settings: git.

use super::config::{agent_options, model_options};
use super::controls::{Block, Row, Server, SwitchRow, TextRow, Words, locked};
use super::index;
use super::save::{Status, use_saver};
use crate::app::use_app;
use crate::net::Connection;
use crate::paths::is_absolute;
use crate::ui::{Badge, BadgeKind, Button, Icon, Kind, Select, SelectOption, Size, Skeleton};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::rpc::SourceToolsGet;
use rustycrew_proto::{AgentId, GhTool, MAX_BOTS, SourceTools, WriterConfig, is_login};

const MAX_PREFIX_CHARS: usize = 40;

/// A prefix that git accepts at the start of a branch name, such as `crew/`.
fn check_prefix(text: &str) -> Result<String, String> {
    let prefix = text.trim();
    let bad_char = prefix
        .chars()
        .find(|c| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(*c));
    let problem = if prefix.chars().count() > MAX_PREFIX_CHARS {
        Some(tf!(
            "Use at most {MAX_PREFIX_CHARS} characters.",
            "Utilisez au plus {MAX_PREFIX_CHARS} caractères."
        ))
    } else if let Some(c) = bad_char {
        Some(tf!(
            "Git branch names cannot contain {}.",
            "Les noms de branche Git ne peuvent pas contenir {}.",
            describe(c)
        ))
    } else if prefix.starts_with(['-', '/', '.']) {
        Some(
            t!(
                "A branch name cannot start with -, / or a dot.",
                "Un nom de branche ne peut pas commencer par -, / ou un point."
            )
            .to_owned(),
        )
    } else if ["..", "@{", "//", "/."]
        .iter()
        .any(|bad| prefix.contains(bad))
    {
        Some(
            t!("A branch name cannot contain .., @{, // or a component that starts with a dot.", "Un nom de branche ne peut contenir ni .., ni @{, ni //, ni une partie commençant par un point.")
                .to_owned(),
        )
    } else if prefix.ends_with('.') || prefix.ends_with(".lock") {
        Some(
            t!(
                "A branch name cannot end with a dot or .lock.",
                "Un nom de branche ne peut pas finir par un point ou .lock."
            )
            .to_owned(),
        )
    } else {
        None
    };
    problem.map_or_else(|| Ok(prefix.to_owned()), Err)
}

fn describe(c: char) -> String {
    if c.is_whitespace() {
        "spaces".to_owned()
    } else if c.is_control() {
        t!("control characters", "de caractères de contrôle").to_owned()
    } else {
        format!("\"{c}\"")
    }
}

/// An absolute path, a path under the home folder, or nothing.
fn check_folder(text: &str) -> Result<String, String> {
    let folder = text.trim();
    let is_known = is_absolute(folder) || folder == "~" || folder.starts_with("~/");
    if folder.is_empty() || is_known {
        Ok(folder.to_owned())
    } else {
        Err(
            t!("Use an absolute path such as /home/you/worktrees or D:\\worktrees, or leave it empty.", "Utilisez un chemin absolu comme /home/vous/worktrees ou D:\\worktrees, ou laissez vide.")
                .to_owned(),
        )
    }
}

/// Names of bots, apart from each other by commas or spaces, as GitHub shows them or not.
fn bots_in(text: &str) -> Vec<String> {
    let mut bots: Vec<String> = Vec::new();
    for name in text.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let name = name.trim_start_matches('@').trim_end_matches("[bot]");
        if !name.is_empty() && !bots.iter().any(|known| known.eq_ignore_ascii_case(name)) {
            bots.push(name.to_owned());
        }
    }
    bots
}

fn check_bots(text: &str) -> Result<String, String> {
    let bots = bots_in(text);
    if let Some(bad) = bots.iter().find(|bot| !is_login(bot)) {
        return Err(tf!(
            "{bad} is not the name of a GitHub account.",
            "{bad} n’est pas le nom d’un compte GitHub."
        ));
    }
    if bots.len() > MAX_BOTS {
        return Err(tf!(
            "Name {MAX_BOTS} bots at most.",
            "Indiquez {MAX_BOTS} robots au plus."
        ));
    }
    Ok(bots.join(", "))
}

/// The writer of titles and commit messages, and instructions for them.
#[component]
pub fn SourceControl() -> impl IntoView {
    let app = use_app();
    view! {
        <Show when=move || app.shell.full_access()><Tools/></Show>
        <Block title={t!("Titles and commit messages", "Titres et messages de commit")}>
            <Writer/>
            <TextRow
                words=&index::GIT_INSTRUCTIONS lines=5
                binding=Server::new(|s| s.commit_instructions.clone(), |s, v| s.commit_instructions = v)
            />
        </Block>
        <Block title={t!("Pull requests", "Pull requests")}>
            <SwitchRow
                entry=&index::WATCH_PULL_REQUESTS
                binding=Server::new(|s| s.watch_pull_requests, |s, v| s.watch_pull_requests = v)
            />
            <SwitchRow
                entry=&index::WAKE_ON_CHECKS
                binding=Server::new(|s| s.wake_on_checks, |s, v| s.wake_on_checks = v)
            />
            <SwitchRow
                entry=&index::WAKE_ON_REVIEWS
                binding=Server::new(|s| s.wake_on_reviews, |s, v| s.wake_on_reviews = v)
            />
            <TextRow
                words=&index::WAKE_BOTS placeholder="coderabbitai" mono=true check=check_bots
                binding=Server::new(|s| s.wake_bots.join(", "), |s, v| s.wake_bots = bots_in(&v))
            />
        </Block>
    }
}

/// What a program is called, what is known of it, and its state in a word.
type ToolRow = (&'static str, String, BadgeKind, &'static str);

fn git_row(version: Option<&str>) -> ToolRow {
    match version {
        Some(version) => ("Git", version.to_owned(), BadgeKind::Success, t!("Available", "Disponible")),
        None => (
            "Git",
            t!("Install Git on the server, then scan again: threads need it for branches and changes.", "Installez Git sur le serveur, puis relancez l’analyse : les fils en ont besoin pour les branches et les changements.")
                .to_owned(),
            BadgeKind::Error,
            t!("Not found", "Introuvable"),
        ),
    }
}

fn gh_row(gh: Option<&GhTool>) -> ToolRow {
    const NAME: &str = "GitHub";
    let Some(gh) = gh else {
        let hint = t!(
            "Install the GitHub CLI, gh, on the server to open and follow pull requests.",
            "Installez la GitHub CLI, gh, sur le serveur pour ouvrir et suivre des pull requests."
        );
        return (
            NAME,
            hint.to_owned(),
            BadgeKind::Secondary,
            t!("Not found", "Introuvable"),
        );
    };
    let version = format!("gh {}", gh.version);
    match gh.signed_in {
        Some(true) => (
            NAME,
            version,
            BadgeKind::Success,
            t!("Authenticated", "Authentifié"),
        ),
        Some(false) => (
            NAME,
            tf!(
                "{version}. Run gh auth login on the server, then scan again.",
                "{version}. Lancez gh auth login sur le serveur, puis relancez l’analyse."
            ),
            BadgeKind::Warning,
            t!("Not authenticated", "Non authentifié"),
        ),
        None => (
            NAME,
            version,
            BadgeKind::Secondary,
            t!("Status unknown", "État inconnu"),
        ),
    }
}

/// What the server found to work with repositories.
#[component]
fn Tools() -> impl IntoView {
    let app = use_app();
    let found = RwSignal::new(None::<Result<SourceTools, String>>);
    let scanning = RwSignal::new(false);
    let scan = move || {
        scanning.set(true);
        let reply = app.net.call(SourceToolsGet {});
        spawn_local(async move {
            let answer = reply.await.map_err(|error| error.message);
            let _ = found.try_set(Some(answer));
            let _ = scanning.try_set(false);
        });
    };
    let live = Memo::new(move |_| app.net.status.with(|status| *status == Connection::Live));
    // Without an answer, asks again when the connection is back.
    Effect::new(move || {
        live.get();
        if !matches!(found.get_untracked(), Some(Ok(_))) {
            scan();
        }
    });
    let row = |(title, hint, kind, state): ToolRow| {
        let words = Words::Text {
            title: Signal::stored(title.to_owned()),
            hint: Signal::stored(hint),
        };
        view! { <Row words><Badge kind>{state}</Badge></Row> }
    };
    let waiting = |title: &str| {
        let words = Words::Text {
            title: Signal::stored(title.to_owned()),
            hint: Signal::stored(t!("Scanning the server", "Analyse du serveur").to_owned()),
        };
        view! { <Row words><Skeleton width="4.5rem" height="1.125rem"/></Row> }
    };
    view! {
        <Block
            title={t!("Server environment", "Environnement du serveur")}
            actions=move || view! {
                <Button
                    kind=Kind::Ghost size=Size::Xs icon=Icon::RefreshCw busy=scanning
                    on:click=move |_| scan()
                >
                    {t!("Scan again", "Relancer l’analyse")}
                </Button>
            }
        >
            {move || found.with(|found| match found {
                None => view! { {waiting("Git")}{waiting("GitHub")} }.into_any(),
                Some(Ok(tools)) => view! {
                    {row(git_row(tools.git.as_deref()))}{row(gh_row(tools.gh.as_ref()))}
                }
                .into_any(),
                Some(Err(why)) => view! {
                    <p class="settings-empty" role="alert">
                        {tf!("Could not scan the server environment. {why}", "Impossible d’analyser l’environnement du serveur. {why}")}
                    </p>
                }
                .into_any(),
            })}
        </Block>
    }
}

/// Names and places of the branches that threads work on.
#[component]
pub fn Worktrees() -> impl IntoView {
    let example = match untrack(|| use_app().shell.is_on_windows()) {
        true => r"D:\worktrees",
        false => "/home/you/worktrees",
    };
    view! {
        <Block title={t!("Branches and worktrees", "Branches et worktrees")}>
            <TextRow
                words=&index::GIT_BRANCH_PREFIX placeholder="crew/" mono=true check=check_prefix
                binding=Server::new(|s| s.branch_prefix.clone(), |s, v| s.branch_prefix = v)
            />
            <TextRow
                words=&index::GIT_WORKTREE_ROOT placeholder=example mono=true check=check_folder
                binding=Server::new(|s| s.worktree_root.clone(), |s, v| s.worktree_root = v)
            />
        </Block>
    }
}

/// Which agent names threads and drafts commit messages.
#[component]
fn Writer() -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let locked = locked();
    let status = RwSignal::new(Status::Idle);
    let writer = Memo::new(move |_| app.shell.settings.with(|s| s.writer.clone()));
    let changed = Signal::derive(move || writer.with(Option::is_some));
    let agents = Signal::derive(move || {
        let current = writer.with(|w| w.as_ref().map(|w| w.agent.clone()));
        let mut options = vec![SelectOption::new("", common::DEFAULT.get())];
        app.shell
            .agents
            .with(|agents| options.extend(agent_options(agents, current.as_ref())));
        options
    });
    let models = Signal::derive(move || {
        let writer = writer.get();
        let agent = writer.as_ref().and_then(|w| app.shell.agent(&w.agent));
        app.shell.settings.with(|settings| {
            model_options(
                agent.as_ref(),
                &settings.agents,
                writer.as_ref().and_then(|w| w.model.as_deref()),
            )
        })
    });
    let pick_agent = move |id: String| {
        saver.apply(status, move |settings| {
            settings.writer = (!id.is_empty()).then(|| WriterConfig {
                agent: AgentId::new(id),
                model: None,
            });
        });
    };
    let pick_model = move |model: String| {
        saver.apply(status, move |settings| {
            if let Some(writer) = &mut settings.writer {
                writer.model = (!model.is_empty()).then_some(model);
            }
        });
    };
    view! {
        <Row
            words=&index::GIT_WRITER changed status
            on_reset=move |()| saver.apply(status, |settings| settings.writer = None)
        >
            <div class="config-picker">
                <Select
                    label={t!("Writer", "Rédacteur")} disabled=locked options=agents size=Size::Sm
                    value=Signal::derive(move || writer.with(|w| w.as_ref().map(|w| w.agent.to_string()).unwrap_or_default()))
                    on_change=pick_agent
                />
                <Show when=move || writer.with(Option::is_some)>
                    <Select
                        label={t!("Writer model", "Modèle du rédacteur")} disabled=locked options=models size=Size::Sm
                        value=Signal::derive(move || writer.with(|w| w.as_ref().and_then(|w| w.model.clone()).unwrap_or_default()))
                        on_change=pick_model
                    />
                </Show>
            </div>
        </Row>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_tool_says_its_state() {
        let state = |(_, hint, _, state): ToolRow| (hint, state);
        assert_eq!(
            state(git_row(Some("2.52.0"))),
            ("2.52.0".into(), "Available")
        );
        assert_eq!(state(git_row(None)).1, "Not found");
        assert_eq!(state(gh_row(None)).1, "Not found");
        let gh = |signed_in| {
            state(gh_row(Some(&GhTool {
                version: "2.81.0".into(),
                signed_in,
            })))
        };
        assert_eq!(gh(Some(true)), ("gh 2.81.0".into(), "Authenticated"));
        assert_eq!(gh(None), ("gh 2.81.0".into(), "Status unknown"));
        let (hint, state) = gh(Some(false));
        assert_eq!(state, "Not authenticated");
        assert!(hint.contains("gh auth login"), "{hint}");
    }

    #[test]
    fn names_of_bots_are_read_as_people_write_them() {
        assert_eq!(check_bots("").unwrap(), "");
        assert_eq!(
            check_bots(" @coderabbitai[bot], copilot;\nCopilot ,").unwrap(),
            "coderabbitai, copilot"
        );
        assert!(check_bots("ok, é").is_err());
        let many = |n: usize| (0..n).map(|n| format!("b{n} ")).collect::<String>();
        assert!(check_bots(&many(MAX_BOTS)).is_ok());
        assert!(check_bots(&many(MAX_BOTS + 1)).is_err());
    }

    #[test]
    fn prefixes_git_accepts() {
        for ok in [
            "",
            "crew/",
            " crew/ ",
            "t3-",
            "team/crew/",
            "a.b/",
            "é/",
            "x",
        ] {
            assert!(check_prefix(ok).is_ok(), "{ok:?}");
        }
        assert_eq!(check_prefix(" crew/ ").unwrap(), "crew/");
    }

    #[test]
    fn prefixes_git_refuses() {
        for bad in [
            "my crew/", "a\tb", "-x/", "/x", ".x/", "a..b", "a@{b", "a//b", "a/.b", "x.", "x.lock",
            "a~", "a^", "a:", "a?", "a*", "a[", "a\\", "a\u{7f}",
        ] {
            assert!(check_prefix(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_length_limit_counts_characters_not_bytes() {
        let at_limit = "é".repeat(MAX_PREFIX_CHARS);
        assert!(at_limit.len() > MAX_PREFIX_CHARS);
        assert!(check_prefix(&at_limit).is_ok());
        assert!(check_prefix(&"é".repeat(MAX_PREFIX_CHARS + 1)).is_err());
    }

    #[test]
    fn folders_are_absolute_or_empty() {
        for ok in ["", "  ", "/srv/w", "~", "~/w", "C:\\w", "d:/w"] {
            assert!(check_folder(ok).is_ok(), "{ok:?}");
        }
        for bad in ["w", "./w", "../w", "~user/w", ":/w", "1:/w"] {
            assert!(check_folder(bad).is_err(), "{bad:?}");
        }
    }
}
