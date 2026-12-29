//! Settings: agents.

use super::controls::{Block, Dynamic, SwitchRow, TextRow, Words, locked};
use super::save::{Note, Status, use_saver};
use crate::app::{App, use_app};
use crate::ui::{
    AgentLogo, Button, Choice, Dialog, Glyph, Icon, IconButton, Kind, Question, Size, TextField,
    copy,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::t;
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
            return Err(t!(
                format!("Line {number}: write it as NAME=value."),
                format!("Ligne {number} : écrivez-la sous la forme NOM=valeur.")
            ));
        };
        let name = name.trim();
        if !valid_variable(name) {
            return Err(t!(
                format!(
                    "Line {number}: {name:?} is not a variable name. Use letters, digits and underscores, not starting with a digit."
                ),
                format!(
                    "Ligne {number} : {name:?} n’est pas un nom de variable. Utilisez des lettres, des chiffres et des tirets bas, sans commencer par un chiffre."
                )
            ));
        }
        if value == HIDDEN && !stored.contains_key(name) {
            return Err(t!(
                format!("Line {number}: {name} has no stored value to keep. Type its value."),
                format!(
                    "Ligne {number} : {name} n’a aucune valeur enregistrée à conserver. Saisissez sa valeur."
                )
            ));
        }
        if env.insert(name.to_owned(), value.to_owned()).is_some() {
            return Err(t!(
                format!("Line {number}: {name} appears twice."),
                format!("Ligne {number} : {name} apparaît deux fois.")
            ));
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
            t!("Use lowercase letters, digits, - and _, starting with a letter. For example my-agent.", "Utilisez des minuscules, des chiffres, - et _, en commençant par une lettre. Par exemple mon-agent.")
                .into(),
        );
    }
    if id.chars().count() > MAX_ID_CHARS {
        return Err(t!(
            format!("Use at most {MAX_ID_CHARS} characters."),
            format!("Utilisez au plus {MAX_ID_CHARS} caractères.")
        ));
    }
    if taken(id) {
        return Err(t!(
            format!("An agent called {id} already exists."),
            format!("Un agent nommé {id} existe déjà.")
        ));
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
        Driver::Unknown => t!("Unknown protocol", "Protocole inconnu"),
    }
}

fn state_label(status: &AgentStatus) -> &'static str {
    match status {
        AgentStatus::Checking => t!("Checking", "Vérification"),
        AgentStatus::Ready => t!("Ready", "Prêt"),
        AgentStatus::Missing { .. } => t!("Not installed", "Non installé"),
        AgentStatus::SignedOut { .. } => t!("Signed out", "Déconnecté"),
        AgentStatus::Error { .. } => t!("Error", "Erreur"),
        AgentStatus::Disabled => t!("Turned off", "Désactivé"),
        AgentStatus::Unknown => t!("Unknown state", "État inconnu"),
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

fn set_name(agent: &mut AgentSettings, text: &str) -> Result<(), String> {
    agent.name = text.trim().to_owned();
    Ok(())
}

fn set_command(agent: &mut AgentSettings, text: &str) -> Result<(), String> {
    agent.command = text.trim().to_owned();
    Ok(())
}

fn set_args(agent: &mut AgentSettings, text: &str) -> Result<(), String> {
    agent.args = lines(text);
    Ok(())
}

fn set_models(agent: &mut AgentSettings, text: &str) -> Result<(), String> {
    agent.extra_models = model_ids(text);
    Ok(())
}

/// Words of a row that exists once for each agent.
fn words(title: &str, hint: &str) -> Words {
    Words::Text {
        title: Signal::stored(title.to_owned()),
        hint: Signal::stored(hint.to_owned()),
    }
}

/// A binding to a text field of the settings of one agent.
fn agent_text(
    id: &AgentId,
    read: fn(&AgentSettings) -> String,
    write: fn(&mut AgentSettings, &str) -> Result<(), String>,
) -> Dynamic<String> {
    let (reader, writer) = (id.clone(), id.clone());
    Dynamic::new(
        String::new(),
        move |settings: &Settings| settings.agents.get(&reader).map(read).unwrap_or_default(),
        move |settings: &mut Settings, text: String| write(entry(settings, &writer), &text),
    )
}

/// A switch of one agent.
fn agent_switch(
    id: &AgentId,
    read: fn(&AgentSettings) -> bool,
    write: fn(&mut AgentSettings, bool),
) -> Dynamic<bool> {
    let (reads, writes) = (id.clone(), id.clone());
    Dynamic::new(
        false,
        move |settings| settings.agents.get(&reads).is_some_and(read),
        move |settings, on| {
            write(entry(settings, &writes), on);
            Ok(())
        },
    )
}

/// Status, sign-in hints, executables, custom agents and models. Data: `Shell::agents`, `AgentsRefresh`.
#[component]
pub fn Agents() -> impl IntoView {
    let app = use_app();
    let locked = locked();
    let refreshing = RwSignal::new(false);
    let adding = RwSignal::new(false);
    let picked = RwSignal::new(None::<AgentId>);
    let ids = Memo::new(move |_| {
        app.shell
            .agents
            .with(|agents| agents.iter().map(|a| a.id.clone()).collect::<Vec<_>>())
    });
    // The one the user picked, or else the first, which also covers a removed one.
    let shown = Memo::new(move |_| {
        let list = ids.get();
        picked
            .get()
            .filter(|id| list.contains(id))
            .or_else(|| list.first().cloned())
    });
    let refresh = move |_| {
        refreshing.set(true);
        let reply = app.net.call(AgentsRefresh {});
        spawn_local(async move {
            match reply.await {
                Ok(_) => app
                    .ui
                    .toasts
                    .info(t!("Providers checked", "Fournisseurs vérifiés")),
                Err(error) => app.ui.toasts.error(error.message),
            }
            let _ = refreshing.try_set(false);
        });
    };
    view! {
        <section class="sblock">
        <header class="sblock-head">
            <div class="sblock-actions">
                <Button
                    kind=Kind::Ghost size=Size::Xs icon=Icon::RefreshCw busy=refreshing disabled=locked
                    on:click=refresh
                >
                    {t!("Check again", "Revérifier")}
                </Button>
                <IconButton
                    icon=Icon::Plus label={t!("Add provider", "Ajouter un fournisseur")} size=Size::Xs disabled=locked
                    on:click=move |_| adding.set(true)
                />
            </div>
        </header>
        <Show
            when=move || !ids.with(Vec::is_empty)
            fallback=|| view! {
                <div class="settings-empty">
                    <p>{t!("No provider was found. Install one, then check again, or add your own with a command that speaks the Agent Client Protocol.", "Aucun fournisseur trouvé. Installez-en un puis revérifiez, ou ajoutez le vôtre avec une commande qui parle l’Agent Client Protocol.")}</p>
                </div>
            }
        >
            <div class="agents-layout">
                <ul class="agents-list" aria-label={t!("Providers", "Fournisseurs")}>
                    <For each=move || ids.get() key=|id| id.clone() let:id>
                        <AgentListRow id shown picked/>
                    </For>
                    <li>
                        <button
                            type="button" class="agents-add" disabled=locked
                            on:click=move |_| adding.set(true)
                        >
                            <Glyph icon=Icon::Plus/>
                            {t!("Add provider", "Ajouter un fournisseur")}
                        </button>
                    </li>
                </ul>
                <div class="agents-detail">
                    {move || shown.get().map(|id| view! { <AgentDetail id/> })}
                </div>
            </div>
        </Show>
        </section>
        <Show when=move || adding.get()>
            <AddAgent on_close=move || adding.set(false)/>
        </Show>
    }
}

/// The state of an agent as a small dot, for list rows.
fn dot(status: &AgentStatus) -> &'static str {
    match status {
        AgentStatus::Ready => "ready",
        AgentStatus::Checking => "checking",
        AgentStatus::Missing { .. } | AgentStatus::SignedOut { .. } => "warning",
        AgentStatus::Error { .. } => "error",
        AgentStatus::Disabled | AgentStatus::Unknown => "off",
    }
}

#[component]
fn AgentListRow(
    id: AgentId,
    shown: Memo<Option<AgentId>>,
    picked: RwSignal<Option<AgentId>>,
) -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let info = {
        let id = id.clone();
        Memo::new(move |_| app.shell.agent(&id))
    };
    let name = move || info.with(|i| i.as_ref().map(|i| i.name.clone()).unwrap_or_default());
    let enabled = {
        let id = id.clone();
        Memo::new(move |_| {
            app.shell
                .settings
                .with(|s| s.agents.get(&id).is_none_or(|agent| agent.enabled))
        })
    };
    let status = RwSignal::new(Status::Idle);
    let current = {
        let id = id.clone();
        Memo::new(move |_| shown.get().as_ref() == Some(&id))
    };
    let pick = {
        let id = id.clone();
        move |_| picked.set(Some(id.clone()))
    };
    let toggle_id = id.clone();
    view! {
        <li class="agents-row" class:current=current>
            <button
                type="button" class="agents-pick" aria-current=move || current.get().then_some("true")
                on:click=pick
            >
                <span class="agents-logo"><AgentLogo agent=info/></span>
                <span class="agents-text">
                    <span class="agents-name truncate" dir="auto">{name}</span>
                    <span class="agents-line">
                        <i class=move || format!("dot dot-{}", info.with(|i| i.as_ref().map_or("off", |i| dot(&i.status))))></i>
                        <code class="truncate">
                            {move || info.with(|i| i.as_ref().and_then(|i| i.version.clone()).unwrap_or_else(|| {
                                i.as_ref().map_or("", |i| state_label(&i.status)).to_owned()
                            }))}
                        </code>
                    </span>
                </span>
            </button>
            <input
                type="checkbox" role="switch" class="toggle toggle-sm"
                aria-label=move || {t!(format!("Enable {}", name()), format!("Activer {}", name()))}
                prop:checked=enabled disabled=locked()
                on:change=move |event| {
                    let on = event_target_checked(&event);
                    let id = toggle_id.clone();
                    saver.apply(status, move |settings| entry(settings, &id).enabled = on);
                }
            />
        </li>
    }
}

#[component]
fn AgentDetail(id: AgentId) -> impl IntoView {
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
    let name = move || info.with(|i| i.as_ref().map(|i| i.name.clone()).unwrap_or_default());
    let remove = {
        let id = id.clone();
        move |_| {
            let id = id.clone();
            app.ui.ask(
                Question::new(
                    format!("Remove {}?", name()),
                    t!("Its settings are deleted. Threads that used it keep their history but cannot send new messages until you pick another agent.", "Ses réglages sont supprimés. Les fils qui l’utilisaient gardent leur historique, mais ne peuvent plus envoyer de message tant que vous n’avez pas choisi un autre agent."),
                ),
                vec![Choice::danger(t!("Remove provider", "Supprimer le fournisseur"), move || {
                    let id = id.clone();
                    saver.apply(RwSignal::new(Status::Idle), move |settings| {
                        settings.agents.remove(&id);
                    });
                })],
            );
        }
    };
    let env_id = id.clone();
    let environment = Dynamic::new(
        String::new(),
        {
            let id = env_id.clone();
            move |s: &Settings| {
                s.agents
                    .get(&id)
                    .map(|a| env_text(&a.env))
                    .unwrap_or_default()
            }
        },
        move |s: &mut Settings, text: String| {
            let agent = entry(s, &env_id);
            agent.env = parse_env(&text, &agent.env)?;
            Ok(())
        },
    );
    let set_name_text = agent_text(&id, |a| a.name.clone(), set_name);
    let command_text = agent_text(&id, |a| a.command.clone(), set_command);
    let args_text = agent_text(&id, |a| a.args.join("\n"), set_args);
    let is_claude = Memo::new(move |_| {
        info.with(|info| info.as_ref().is_some_and(|i| i.driver == Driver::Claude))
    });
    let chrome = agent_switch(&id, |a| a.chrome, |a, on| a.chrome = on);
    let code_mode = agent_switch(&id, |a| a.code_mode, |a, on| a.code_mode = on);
    let models_text = agent_text(&id, |a| a.extra_models.join("\n"), set_models);
    view! {
        <article class="provider-detail" aria-label=name>
            <header class="agent-head">
                <AgentLogo agent=info/>
                <h2 dir="auto">{name}</h2>
                {move || info.get().map(|info| {
                    let driver = driver_name(info.driver);
                    view! {
                        {(driver != info.name).then(|| view! { <span class="agent-driver">{driver}</span> })}
                        {info.version.map(|v| view! { <code class="agent-version">{v}</code> })}
                    }
                })}
                {move || info.get().map(|info| {
                    let label = state_label(&info.status);
                    view! { <span class="agent-state"><i class=format!("dot dot-{}", dot(&info.status))></i>{label}</span> }
                })}
            </header>
            {move || info.get().and_then(|info| advice(&info.status).map(str::to_owned)).map(|text| {
                let command = command_in(&text);
                view! { <AgentAdvice text command/> }
            })}
            <Block title={t!("Setup", "Configuration")}>
                <TextRow
                    words=words(t!("Display name", "Nom affiché"), t!("Empty keeps the built-in name.", "Vide, le nom d’origine est conservé."))
                    binding=set_name_text
                    placeholder={t!("Built-in name", "Nom d’origine")}
                />
                <TextRow
                    words=words(t!("Command", "Commande"), t!("The executable name or its full path. Empty uses the built-in one.", "Le nom de l’exécutable ou son chemin complet. Vide, celui d’origine est utilisé."))
                    binding=command_text
                    placeholder={t!("Built-in command", "Commande d’origine")}
                    mono=true
                />
                <TextRow
                    words=words(t!("Arguments", "Arguments"), t!("One per line, added to the ones RustyCrew passes itself.", "Un par ligne, ajoutés à ceux que RustyCrew passe lui-même."))
                    binding=args_text
                    mono=true lines=3
                />
            </Block>
            <Show when=move || is_claude.get()>
                <Block title="Claude Code">
                    <SwitchRow
                        entry=words(
                            "Claude in Chrome",
                            t!("Claude works in your own browser, with the accounts you are signed in to. It needs Chrome open on the computer that runs RustyCrew, with the Claude extension in it. A change applies from the next message of each thread.", "Claude travaille dans votre propre navigateur, avec les comptes auxquels vous êtes connecté. Il faut que Chrome soit ouvert sur l’ordinateur qui exécute RustyCrew, avec l’extension Claude. Un changement s’applique dès le prochain message de chaque fil."),
                        )
                        binding=chrome
                    />
                    <SwitchRow
                        entry=words(
                            "Code Mode",
                            t!("Claude writes a short script that calls many tools in one go, where it otherwise makes one call at a time. Experimental. Turned on, it applies to new threads. Turned off, every thread leaves it with its next message.", "Claude écrit un court script qui appelle plusieurs outils d’un coup, au lieu d’un appel à la fois. Expérimental. Activé, il s’applique aux nouveaux fils. Désactivé, chaque fil le quitte à son prochain message."),
                        )
                        binding=code_mode
                    />
                </Block>
            </Show>
            <Block title={t!("Environment", "Environnement")}>
                <TextRow
                    words=words(
                        t!("Variables", "Variables"),
                        t!("NAME=value, one per line. Values are write-only: a line that shows \u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022} keeps its stored value. Retype the value to change it, delete the line to remove it.", "NOM=valeur, une par ligne. Les valeurs sont en écriture seule : une ligne affichant \u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022} garde sa valeur enregistrée. Retapez la valeur pour la changer, effacez la ligne pour la supprimer."),
                    )
                    binding=environment mono=true lines=4
                />
            </Block>
            <Block title={t!("Models", "Modèles")}>
                <TextRow
                    words=words(t!("More models", "Autres modèles"), t!("Model ids to offer besides the ones the agent lists, one per line.", "Identifiants de modèles à proposer en plus de ceux que l’agent liste, un par ligne."))
                    binding=models_text
                    mono=true lines=3
                />
            </Block>
            <Show when=move || custom.get()>
                <div class="agent-remove">
                    <Button kind=Kind::DestructiveOutline on:click=remove.clone() disabled=locked()>{t!("Remove provider", "Supprimer le fournisseur")}</Button>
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
        untrack(|| app.shell.full_access()).then_some((project, command))
    });
    view! {
        <div class="agent-advice">
            <p dir="auto">{text}</p>
            {command.map(|command| {
                let to_copy = command.clone();
                view! {
                    <div class="agent-command">
                        <code>{command}</code>
                        <Button icon=Icon::Copy on:click=move |_| copy(app, to_copy.clone(), t!("Command", "Commande"))>{t!("Copy", "Copier")}</Button>
                        {terminal.map(|(project, command)| view! {
                            <Button icon=Icon::Terminal on:click=move |_| open(app, &project, &command)>
                                {t!("Open in a terminal", "Ouvrir dans un terminal")}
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
            return problem.set(Some(
                t!(
                    "Enter the command that starts the agent.",
                    "Saisissez la commande qui lance l’agent."
                )
                .into(),
            ));
        }
        let name = name.get_untracked().trim().to_owned();
        let args = lines(&args.get_untracked());
        saver.save(
            status,
            move |settings| {
                if settings.agents.contains_key(&id) {
                    return Err(t!(
                        format!("An agent called {id} already exists."),
                        format!("Un agent nommé {id} existe déjà.")
                    ));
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
            <Button on:click=move |_| on_close.run(())>{t!("Cancel", "Annuler")}</Button>
            <Button kind=Kind::Primary busy=Signal::derive(move || status.get() == Status::Saving) on:click=move |_| add()>
                {t!("Add provider", "Ajouter un fournisseur")}
            </Button>
        }
        .into_any()
    };
    view! {
        <Dialog title={t!("Add provider", "Ajouter un fournisseur")} on_close=move |()| on_close.run(()) footer=Box::new(footer)>
            <p>{t!("Any program that speaks the Agent Client Protocol over standard input and output can be added.", "Tout programme qui parle l’Agent Client Protocol sur l’entrée et la sortie standard peut être ajouté.")}</p>
            <TextField
                label={t!("Id", "Identifiant")} value=id mono=true placeholder={t!("my-agent", "mon-agent")} autofocus=true
                hint={t!("Lowercase letters, digits, - and _. It cannot be changed later.", "Minuscules, chiffres, - et _. Il ne pourra plus être changé.")}
            />
            <TextField label={t!("Name", "Nom")} value=name placeholder={t!("My agent", "Mon agent")} hint={t!("Shown in lists. Empty uses the id.", "Affiché dans les listes. Vide, l’identifiant est utilisé.")}/>
            <TextField label={t!("Command", "Commande")} value=command mono=true placeholder={t!("my-agent", "mon-agent")}/>
            <div class="field">
                <label for="add-agent-args">{t!("Arguments", "Arguments")}</label>
                <textarea id="add-agent-args" class="input mono" rows="3" bind:value=args spellcheck="false"></textarea>
                <p class="note">{t!("One per line, for example --acp.", "Un par ligne, par exemple --acp.")}</p>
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
