//! Settings: agents.

use super::controls::{SettingField, SwitchSetting, locked};
use super::save::{Note, Status, use_saver};
use crate::app::{App, use_app};
use crate::ui::{Button, Choice, Dialog, Glyph, Icon, Kind, Question, TextField, copy};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_proto::rpc::AgentsRefresh;
use rustycrew_proto::{AgentId, AgentSettings, AgentStatus, Driver, HIDDEN, Settings};
use std::collections::BTreeMap;

/// Ids of agents that ship with RustyCrew. Everything else was added by the user.
const BUILT_IN: [&str; 2] = ["claude", "codex"];
const MAX_ID_CHARS: usize = 32;

fn is_custom(id: &AgentId, settings: &Settings) -> bool {
    !BUILT_IN.contains(&id.as_str())
        && settings
            .agents
            .get(id)
            .is_some_and(|agent| agent.driver.is_some())
}

/// Lines of a text area, without line ends and without empty lines.
fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| line.trim_end_matches('\r'))
        .filter(|line| !line.trim().is_empty())
        .map(str::to_owned)
        .collect()
}

/// One model id per line, trimmed, each once.
fn model_ids(text: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for id in text.lines().map(str::trim).filter(|id| !id.is_empty()) {
        if !ids.iter().any(|known| known == id) {
            ids.push(id.to_owned());
        }
    }
    ids
}

fn valid_variable(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `NAME=value` lines. A value shown as [`HIDDEN`] stands for the stored one and is only
/// accepted for a name that has one: the server matches by name, so a renamed variable
/// would lose its secret and keep a placeholder.
fn parse_env(
    text: &str,
    stored: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, String> {
    let mut env = BTreeMap::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() {
            continue;
        }
        let number = index + 1;
        let Some((name, value)) = line.split_once('=') else {
            return Err(format!("Line {number}: write it as NAME=value."));
        };
        let name = name.trim();
        if !valid_variable(name) {
            return Err(format!(
                "Line {number}: {name:?} is not a variable name. Use letters, digits and underscores, not starting with a digit."
            ));
        }
        if value == HIDDEN && !stored.contains_key(name) {
            return Err(format!(
                "Line {number}: {name} has no stored value to keep. Type its value."
            ));
        }
        if env.insert(name.to_owned(), value.to_owned()).is_some() {
            return Err(format!("Line {number}: {name} appears twice."));
        }
    }
    Ok(env)
}

fn env_text(env: &BTreeMap<String, String>) -> String {
    env.iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The command to run in the first backquoted piece of a hint.
fn command_in(hint: &str) -> Option<String> {
    let start = hint.find('`')? + 1;
    let length = hint[start..].find('`')?;
    let command = hint[start..start + length].trim();
    (!command.is_empty()).then(|| command.to_owned())
}

/// A custom agent's id: lowercase, starts with a letter.
fn check_new_id(id: &str, taken: impl Fn(&str) -> bool) -> Result<AgentId, String> {
    let id = id.trim();
    let mut chars = id.chars();
    let shaped = chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if id.is_empty() || !shaped {
        return Err(
            "Use lowercase letters, digits, - and _, starting with a letter. For example my-agent."
                .into(),
        );
    }
    if id.chars().count() > MAX_ID_CHARS {
        return Err(format!("Use at most {MAX_ID_CHARS} characters."));
    }
    if taken(id) {
        return Err(format!("An agent called {id} already exists."));
    }
    Ok(AgentId::new(id))
}

fn entry<'a>(settings: &'a mut Settings, id: &AgentId) -> &'a mut AgentSettings {
    settings.agents.entry(id.clone()).or_default()
}

fn driver_name(driver: Driver) -> &'static str {
    match driver {
        Driver::Claude => "Claude Code",
        Driver::Codex => "Codex",
        Driver::Acp => "Agent Client Protocol",
    }
}

fn state_label(status: &AgentStatus) -> (&'static str, Icon) {
    match status {
        AgentStatus::Checking => ("Checking", Icon::RefreshCw),
        AgentStatus::Ready => ("Ready", Icon::Check),
        AgentStatus::Missing { .. } => ("Not installed", Icon::TriangleAlert),
        AgentStatus::SignedOut { .. } => ("Signed out", Icon::Lock),
        AgentStatus::Error { .. } => ("Error", Icon::TriangleAlert),
        AgentStatus::Disabled => ("Turned off", Icon::Pause),
    }
}

/// What to tell the user, and what to do about it.
fn advice(status: &AgentStatus) -> Option<&str> {
    match status {
        AgentStatus::Missing { hint } | AgentStatus::SignedOut { hint } => Some(hint),
        AgentStatus::Error { message } => Some(message),
        _ => None,
    }
}

/// Status, sign-in hints, executables, custom agents and models. Data: `Shell::agents`, `AgentsRefresh`.
#[component]
pub fn Agents() -> impl IntoView {
    let app = use_app();
    let locked = locked();
    let refreshing = RwSignal::new(false);
    let adding = RwSignal::new(false);
    let ids = Memo::new(move |_| {
        app.shell
            .agents
            .with(|agents| agents.iter().map(|a| a.id.clone()).collect::<Vec<_>>())
    });
    let refresh = move |_| {
        refreshing.set(true);
        let reply = app.net.call(AgentsRefresh {});
        spawn_local(async move {
            match reply.await {
                Ok(_) => app.ui.toasts.info("Agents checked"),
                Err(error) => app.ui.toasts.error(error.message),
            }
            let _ = refreshing.try_set(false);
        });
    };
    view! {
        <div class="setting-actions">
            <Button icon=Icon::RefreshCw busy=refreshing on:click=refresh disabled=locked>"Check again"</Button>
            <Button icon=Icon::Plus on:click=move |_| adding.set(true) disabled=locked>"Add an agent"</Button>
        </div>
        <Show
            when=move || !ids.with(Vec::is_empty)
            fallback=|| view! {
                <div class="settings-empty">
                    <p>"No agent was found. Install one, then check again, or add your own with a command that speaks the Agent Client Protocol."</p>
                </div>
            }
        >
            <ul class="agent-list">
                <For each=move || ids.get() key=|id| id.clone() let:id>
                    <li><AgentCard id/></li>
                </For>
            </ul>
        </Show>
        <Show when=move || adding.get()>
            <AddAgent on_close=move || adding.set(false)/>
        </Show>
    }
}

#[component]
fn AgentCard(id: AgentId) -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let info = {
        let id = id.clone();
        Memo::new(move |_| app.shell.agent(&id))
    };
    let custom = {
        let id = id.clone();
        Memo::new(move |_| app.shell.settings.with(|s| is_custom(&id, s)))
    };
    let enabled = {
        let id = id.clone();
        Signal::derive(move || {
            app.shell
                .settings
                .with(|s| s.agents.get(&id).is_none_or(|agent| agent.enabled))
        })
    };
    let name = move || info.with(|i| i.as_ref().map(|i| i.name.clone()).unwrap_or_default());
    let remove = {
        let id = id.clone();
        move |_| {
            let id = id.clone();
            app.ui.ask(
                Question::new(
                    format!("Remove {}?", name()),
                    "Its settings are deleted. Threads that used it keep their history but cannot send new messages until you pick another agent.",
                ),
                vec![Choice::danger("Remove agent", move || {
                    let id = id.clone();
                    saver.apply(RwSignal::new(Status::Idle), move |settings| {
                        settings.agents.remove(&id);
                    });
                })],
            );
        }
    };
    let field = |id: &AgentId| id.clone();
    let (id_name, id_command, id_args, id_env, id_models) =
        (field(&id), field(&id), field(&id), field(&id), field(&id));
    let (id_env_read, id_env_write) = (id_env.clone(), id_env);
    let (id_name_read, id_command_read, id_args_read, id_models_read) = (
        id_name.clone(),
        id_command.clone(),
        id_args.clone(),
        id_models.clone(),
    );
    let enable_id = id.clone();
    view! {
        <article class="agent-card" aria-label=name>
            <header>
                <h4 dir="auto">{name}</h4>
                {move || info.get().map(|info| view! {
                    <span class="agent-driver">{driver_name(info.driver)}</span>
                    {info.version.map(|v| view! { <span class="agent-version mono">{v}</span> })}
                })}
                {move || info.get().map(|info| {
                    let (label, icon) = state_label(&info.status);
                    view! { <span class="agent-state"><Glyph icon/>{label}</span> }
                })}
            </header>
            {move || info.get().and_then(|info| advice(&info.status).map(str::to_owned)).map(|text| {
                let command = command_in(&text);
                view! { <AgentAdvice text command/> }
            })}
            <SwitchSetting
                label="Offer this agent"
                hint="A turned-off agent stays configured but cannot start threads."
                checked=enabled
                change=move |settings: &mut Settings, on| entry(settings, &enable_id).enabled = on
            />
            <details class="agent-more">
                <summary>"Launch settings"</summary>
                <SettingField
                    label="Name"
                    hint="Empty keeps the built-in name."
                    read=move |s: &Settings| s.agents.get(&id_name_read).map(|a| a.name.clone()).unwrap_or_default()
                    write=move |text: &str, s: &mut Settings| {
                        entry(s, &id_name).name = text.trim().to_owned();
                        Ok(())
                    }
                />
                <SettingField
                    label="Command"
                    hint="The executable name or its full path. Empty uses the built-in one."
                    read=move |s: &Settings| s.agents.get(&id_command_read).map(|a| a.command.clone()).unwrap_or_default()
                    write=move |text: &str, s: &mut Settings| {
                        entry(s, &id_command).command = text.trim().to_owned();
                        Ok(())
                    }
                    mono=true
                />
                <SettingField
                    label="Arguments"
                    hint="One per line, added to the ones RustyCrew passes itself. Press Ctrl+Enter to save."
                    read=move |s: &Settings| {
                        s.agents.get(&id_args_read).map(|a| a.args.join("\n")).unwrap_or_default()
                    }
                    write=move |text: &str, s: &mut Settings| {
                        entry(s, &id_args).args = lines(text);
                        Ok(())
                    }
                    rows=3 mono=true
                />
                <SettingField
                    label="Environment variables"
                    hint="NAME=value, one per line. Values are write-only: a line that shows •••••• keeps its stored value. Retype the value to change it, delete the line to remove it."
                    read=move |s: &Settings| s.agents.get(&id_env_read).map(|a| env_text(&a.env)).unwrap_or_default()
                    write=move |text: &str, s: &mut Settings| {
                        let agent = entry(s, &id_env_write);
                        agent.env = parse_env(text, &agent.env)?;
                        Ok(())
                    }
                    rows=4 mono=true
                />
                <SettingField
                    label="More models"
                    hint="Model ids to offer besides the ones the agent lists, one per line."
                    read=move |s: &Settings| {
                        s.agents.get(&id_models_read).map(|a| a.extra_models.join("\n")).unwrap_or_default()
                    }
                    write=move |text: &str, s: &mut Settings| {
                        entry(s, &id_models).extra_models = model_ids(text);
                        Ok(())
                    }
                    rows=3 mono=true
                />
            </details>
            <Show when=move || custom.get()>
                <div class="setting-actions">
                    <Button kind=Kind::DestructiveOutline on:click=remove.clone() disabled=locked()>"Remove agent"</Button>
                </div>
            </Show>
        </article>
    }
}

/// The problem with an agent and, when the hint carries one, the command that fixes it.
#[component]
fn AgentAdvice(text: String, command: Option<String>) -> impl IntoView {
    let app = use_app();
    let terminal = command.clone().and_then(|command| {
        let project = app
            .shell
            .projects
            .with_untracked(|p| p.first().map(|p| p.id.clone()))?;
        app.shell.full_access().then_some((project, command))
    });
    view! {
        <div class="agent-advice">
            <p dir="auto">{text}</p>
            {command.map(|command| {
                let to_copy = command.clone();
                view! {
                    <div class="command-line">
                        <code>{command}</code>
                        <Button icon=Icon::Copy on:click=move |_| copy(app, to_copy.clone(), "Command")>"Copy"</Button>
                        {terminal.map(|(project, command)| view! {
                            <Button icon=Icon::Terminal on:click=move |_| open(app, &project, &command)>
                                "Open in a terminal"
                            </Button>
                        })}
                    </div>
                }
            })}
        </div>
    }
}

fn open(app: App, project: &rustycrew_proto::ProjectId, command: &str) {
    app.open_terminal(project, Some(command.to_owned()));
}

#[component]
fn AddAgent(#[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let id = RwSignal::new(String::new());
    let name = RwSignal::new(String::new());
    let command = RwSignal::new(String::new());
    let args = RwSignal::new(String::new());
    let status = RwSignal::new(Status::Idle);
    let problem = RwSignal::new(None::<String>);
    let add = move || {
        problem.set(None);
        let taken = |wanted: &str| {
            app.shell
                .agents
                .with_untracked(|a| a.iter().any(|a| a.id.as_str() == wanted))
        };
        let id = match check_new_id(&id.get_untracked(), taken) {
            Ok(id) => id,
            Err(text) => return problem.set(Some(text)),
        };
        let command = command.get_untracked().trim().to_owned();
        if command.is_empty() {
            return problem.set(Some("Enter the command that starts the agent.".into()));
        }
        let name = name.get_untracked().trim().to_owned();
        let args = lines(&args.get_untracked());
        saver.save(
            status,
            move |settings| {
                if settings.agents.contains_key(&id) {
                    return Err(format!("An agent called {id} already exists."));
                }
                settings.agents.insert(
                    id,
                    AgentSettings {
                        name,
                        driver: Some(Driver::Acp),
                        command,
                        args,
                        ..AgentSettings::default()
                    },
                );
                Ok(())
            },
            move || on_close.run(()),
        );
    };
    let footer = move || {
        view! {
            <Note status/>
            <Button on:click=move |_| on_close.run(())>"Cancel"</Button>
            <Button kind=Kind::Primary busy=Signal::derive(move || status.get() == Status::Saving) on:click=move |_| add()>
                "Add agent"
            </Button>
        }
        .into_any()
    };
    view! {
        <Dialog title="Add an agent" on_close=move |()| on_close.run(()) footer=Box::new(footer)>
            <p>"Any program that speaks the Agent Client Protocol over standard input and output can be added."</p>
            <TextField
                label="Id" value=id mono=true placeholder="my-agent" autofocus=true
                hint="Lowercase letters, digits, - and _. It cannot be changed later."
            />
            <TextField label="Name" value=name placeholder="My agent" hint="Shown in lists. Empty uses the id."/>
            <TextField label="Command" value=command mono=true placeholder="my-agent"/>
            <div class="field">
                <label for="add-agent-args">"Arguments"</label>
                <textarea id="add-agent-args" class="input mono" rows="3" bind:value=args spellcheck="false"></textarea>
                <p class="note">"One per line, for example --acp."</p>
            </div>
            {move || problem.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn lines_skip_blanks_and_line_ends_but_keep_inner_spaces() {
        assert_eq!(lines(""), Vec::<String>::new());
        assert_eq!(lines("\n \r\n"), Vec::<String>::new());
        assert_eq!(lines("--a\r\n\n--b c \n"), ["--a", "--b c "]);
        assert_eq!(lines("one"), ["one"]);
    }

    #[test]
    fn model_ids_are_trimmed_and_unique_in_order() {
        assert_eq!(model_ids(" b \na\nb\n\n"), ["b", "a"]);
        assert!(model_ids("  \n").is_empty());
    }

    #[test]
    fn environment_lines_round_trip() {
        let env = stored(&[("A", "1"), ("B", HIDDEN)]);
        assert_eq!(parse_env(&env_text(&env), &env), Ok(env.clone()));
        assert_eq!(parse_env("", &env), Ok(BTreeMap::new()));
        assert_eq!(parse_env("\n\n", &env), Ok(BTreeMap::new()));
    }

    #[test]
    fn values_may_hold_equals_signs_spaces_and_nothing() {
        let env = parse_env("URL=http://x/?a=b c\nEMPTY=", &stored(&[])).unwrap();
        assert_eq!(env["URL"], "http://x/?a=b c");
        assert_eq!(env["EMPTY"], "");
        assert_eq!(parse_env(" KEY =v\r\n", &stored(&[])).unwrap()["KEY"], "v");
    }

    #[test]
    fn bad_environment_lines_say_which_line_and_why() {
        let none = stored(&[]);
        for (text, needle) in [
            ("OK=1\nbroken", "Line 2: write it as NAME=value"),
            ("=x", "Line 1"),
            ("1A=x", "not a variable name"),
            ("A B=x", "not a variable name"),
            ("A=1\n\nA=2", "Line 3: A appears twice"),
        ] {
            let error = parse_env(text, &none).unwrap_err();
            assert!(error.contains(needle), "{text:?} gave {error}");
        }
    }

    #[test]
    fn a_hidden_value_needs_a_stored_one_under_the_same_name() {
        let secrets = stored(&[("API_KEY", "real")]);
        assert!(parse_env(&format!("API_KEY={HIDDEN}"), &secrets).is_ok());
        let renamed = parse_env(&format!("OTHER_KEY={HIDDEN}"), &secrets).unwrap_err();
        assert!(renamed.contains("Type its value"), "{renamed}");
        assert!(parse_env("OTHER_KEY=typed", &secrets).is_ok());
        assert!(parse_env(&format!("A={HIDDEN}"), &stored(&[])).is_err());
    }

    #[test]
    fn commands_come_from_backquotes() {
        assert_eq!(
            command_in("Run `npm i -g x` first").as_deref(),
            Some("npm i -g x")
        );
        assert_eq!(
            command_in("Run ` ` or `ls`"),
            None,
            "an empty first piece is not a command"
        );
        assert_eq!(command_in("no command here"), None);
        assert_eq!(command_in("unfinished `cmd"), None);
        assert_eq!(command_in("`é -- ü`").as_deref(), Some("é -- ü"));
    }

    #[test]
    fn new_ids_are_slugs_that_are_free() {
        let taken = |id: &str| id == "claude";
        assert_eq!(
            check_new_id(" my-agent_2 ", taken).unwrap().as_str(),
            "my-agent_2"
        );
        for bad in ["", "  ", "My", "1a", "a b", "-a", "é", "claude"] {
            assert!(check_new_id(bad, taken).is_err(), "{bad:?}");
        }
        let long = format!("a{}", "b".repeat(MAX_ID_CHARS - 1));
        assert!(check_new_id(&long, taken).is_ok());
        assert!(check_new_id(&format!("{long}b"), taken).is_err());
    }

    #[test]
    fn only_added_agents_count_as_custom() {
        let mut settings = Settings::default();
        let acp = |driver| AgentSettings {
            driver,
            ..AgentSettings::default()
        };
        settings
            .agents
            .insert("mine".into(), acp(Some(Driver::Acp)));
        settings
            .agents
            .insert("claude".into(), acp(Some(Driver::Claude)));
        settings.agents.insert("tweaked".into(), acp(None));
        assert!(is_custom(&"mine".into(), &settings));
        assert!(!is_custom(&"claude".into(), &settings));
        assert!(!is_custom(&"tweaked".into(), &settings));
        assert!(!is_custom(&"unknown".into(), &settings));
    }

    #[test]
    fn only_problems_have_advice() {
        assert_eq!(advice(&AgentStatus::Ready), None);
        assert_eq!(advice(&AgentStatus::Disabled), None);
        assert_eq!(
            advice(&AgentStatus::Missing { hint: "h".into() }),
            Some("h")
        );
        assert_eq!(
            advice(&AgentStatus::Error {
                message: "m".into()
            }),
            Some("m")
        );
    }
}
