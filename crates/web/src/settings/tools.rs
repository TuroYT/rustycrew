//! Settings: the MCP servers that every agent gets, and the servers and skills that each agent
//! works with.

use super::agents::{lines, pairs_text, parse_env};
use super::controls::{Block, Dynamic, Row, SwitchRow, Words, locked};
use super::index;
use super::save::{Note, Status, use_saver};
use crate::app::use_app;
use crate::ui::{
    Button, Choice, Dialog, Icon, IconButton, Kind, Question, Segmented, Select, SelectOption,
    Size, TextField,
};
use leptos::prelude::*;
use leptos::task::spawn_local;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::rpc::AgentToolsGet;
use rustycrew_proto::{
    AgentId, AgentSettings, AgentTools, Driver, HIDDEN, McpServer, ProjectId, Settings,
    SkillSource, ToolOrigin, ToolServer, ToolSkill, valid_mcp_name,
};
use std::collections::BTreeMap;

/// From this many skills on, a field finds one.
const MANY: usize = 12;

/// `Name: value` lines. A value shown as [`HIDDEN`] is accepted for a stored header only, as in
/// [`parse_env`].
fn parse_headers(
    text: &str,
    stored: &BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, String> {
    let mut headers = BTreeMap::new();
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        if line.trim().is_empty() {
            continue;
        }
        let pair = line
            .split_once(':')
            .map(|(name, value)| (name.trim(), value.trim()));
        let Some((name, value)) = pair.filter(|(name, _)| !name.is_empty()) else {
            return Err(tf!(
                "Line {number}: write it as Name: value.",
                "Ligne {number} : écrivez-la sous la forme Nom: valeur."
            ));
        };
        if value == HIDDEN && !stored.contains_key(name) {
            return Err(tf!(
                "Line {number}: {name} has no stored value to keep. Type its value.",
                "Ligne {number} : {name} n’a aucune valeur enregistrée à conserver. Saisissez sa valeur."
            ));
        }
        if headers.insert(name.to_owned(), value.to_owned()).is_some() {
            return Err(tf!(
                "Line {number}: {name} appears twice.",
                "Ligne {number} : {name} apparaît deux fois."
            ));
        }
    }
    Ok(headers)
}

/// What the fields of the dialog hold.
struct Draft {
    remote: bool,
    command: String,
    args: String,
    env: String,
    url: String,
    headers: String,
}

impl Draft {
    /// The server, without what belongs to the other kind.
    fn server(&self, known: &McpServer) -> Result<McpServer, String> {
        let mut server = McpServer {
            enabled: known.enabled,
            ..McpServer::default()
        };
        if self.remote {
            let url = self.url.trim();
            if !url.starts_with("http://") && !url.starts_with("https://") {
                return Err(t!(
                    "Enter an address that starts with http:// or https://.",
                    "Saisissez une adresse qui commence par http:// ou https://."
                )
                .into());
            }
            server.url = url.to_owned();
            server.headers = parse_headers(&self.headers, &known.headers)?;
        } else {
            let command = self.command.trim();
            if command.is_empty() {
                return Err(t!(
                    "Enter the command that starts the server.",
                    "Saisissez la commande qui lance le serveur."
                )
                .into());
            }
            if command.contains(' ') && !command.contains(['/', '\\']) {
                return Err(t!(
                    "Enter the program alone. Its arguments go below, one per line.",
                    "Saisissez le programme seul. Ses arguments vont en dessous, un par ligne."
                )
                .into());
            }
            server.command = command.to_owned();
            server.args = lines(&self.args);
            server.env = parse_env(&self.env, &known.env)?;
        }
        Ok(server)
    }
}

fn check_name(name: &str, settings: &Settings) -> Result<(), String> {
    if !valid_mcp_name(name) {
        return Err(t!("Use lowercase letters, digits, - and _, starting with a letter. Names that start with rustycrew are taken.", "Utilisez des minuscules, des chiffres, - et _, en commençant par une lettre. Les noms qui commencent par rustycrew sont réservés.").into());
    }
    if settings.mcp_servers.contains_key(name) {
        return Err(tf!(
            "A server called {name} already exists.",
            "Un serveur nommé {name} existe déjà."
        ));
    }
    Ok(())
}

/// The program or the address, for a row.
fn summary(server: &McpServer) -> String {
    if !server.url.is_empty() {
        // What follows the question mark may be a key.
        return server.url.split('?').next().unwrap_or_default().to_owned();
    }
    let words = std::iter::once(&server.command).chain(&server.args);
    words.map(String::as_str).collect::<Vec<_>>().join(" ")
}

fn set_off(names: &mut Vec<String>, name: &str, off: bool) {
    names.retain(|known| known != name);
    if off {
        names.push(name.to_owned());
    }
}

/// Whether the agent starts with something: on unless its name is in one of the two lists.
fn switch(
    agent: &AgentId,
    name: &str,
    list: fn(&AgentSettings) -> &Vec<String>,
    list_mut: fn(&mut AgentSettings) -> &mut Vec<String>,
) -> Dynamic<bool> {
    let (reads, writes) = (agent.clone(), agent.clone());
    let (wanted, changed) = (name.to_owned(), name.to_owned());
    Dynamic::new(
        true,
        move |settings| {
            let agent = settings.agents.get(&reads);
            !agent.is_some_and(|agent| list(agent).contains(&wanted))
        },
        move |settings, on| {
            let agent = settings.agents.entry(writes.clone()).or_default();
            set_off(list_mut(agent), &changed, !on);
            Ok(())
        },
    )
}

fn plain(title: String, hint: String) -> Words {
    Words::Text {
        title: Signal::stored(title),
        hint: Signal::stored(hint),
    }
}

/// MCP servers and skills. Data: `Settings::mcp_servers`, `AgentToolsGet`.
#[component]
pub fn Tools() -> impl IntoView {
    view! {
        <Servers/>
        <OfAgent/>
    }
}

#[component]
fn Servers() -> impl IntoView {
    let app = use_app();
    let locked = locked();
    let names = Memo::new(move |_| {
        let settings = app.shell.settings;
        settings.with(|all| all.mcp_servers.keys().cloned().collect::<Vec<_>>())
    });
    // The dialog, for a new server or a known one.
    let editing = RwSignal::new(None::<Option<String>>);
    view! {
        <Block title={t!("Servers for every agent", "Serveurs pour tous les agents")}>
            <Row words=&index::MCP_SERVERS>
                <Button size=Size::Sm icon=Icon::Plus disabled=locked on:click=move |_| editing.set(Some(None))>
                    {t!("Add server", "Ajouter un serveur")}
                </Button>
            </Row>
            <For each=move || names.get() key=String::clone let:name>
                <ServerRow name editing/>
            </For>
        </Block>
        {move || editing.get().map(|name| view! {
            <ServerDialog name on_close=move || editing.set(None)/>
        })}
    }
}

#[component]
fn ServerRow(name: String, editing: RwSignal<Option<Option<String>>>) -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let locked = locked();
    let status = RwSignal::new(Status::Idle);
    let server = {
        let name = name.clone();
        Memo::new(move |_| {
            let settings = app.shell.settings;
            settings.with(|all| all.mcp_servers.get(&name).cloned().unwrap_or_default())
        })
    };
    let words = Words::Text {
        title: Signal::stored(name.clone()),
        hint: Signal::derive(move || server.with(summary)),
    };
    let toggle = {
        let name = name.clone();
        move |on: bool| {
            let name = name.clone();
            saver.apply(status, move |settings| {
                if let Some(server) = settings.mcp_servers.get_mut(&name) {
                    server.enabled = on;
                }
            });
        }
    };
    let remove = {
        let name = name.clone();
        move |_| {
            let gone = name.clone();
            app.ui.ask(
                Question::new(
                    tf!("Remove {}?", "Supprimer {} ?", name),
                    t!("Agents start without it from their next message. Its variables and headers are deleted.", "Les agents démarrent sans lui dès leur prochain message. Ses variables et ses en-têtes sont supprimés."),
                ),
                vec![Choice::danger(t!("Remove server", "Supprimer le serveur"), move || {
                    let gone = gone.clone();
                    saver.apply(RwSignal::new(Status::Idle), move |settings| {
                        settings.mcp_servers.remove(&gone);
                        // A later server of this name starts turned on everywhere.
                        for agent in settings.agents.values_mut() {
                            set_off(&mut agent.mcp_off, &gone, false);
                        }
                    });
                })],
            );
        }
    };
    let (edited, label) = (name.clone(), name.clone());
    let (edit_label, remove_label) = (
        tf!("Edit {}", "Modifier {}", name),
        tf!("Remove {}", "Supprimer {}", name),
    );
    view! {
        <Row words status>
            <IconButton
                icon=Icon::Pencil label=edit_label size=Size::Sm disabled=locked
                on:click=move |_| editing.set(Some(Some(edited.clone())))
            />
            <IconButton icon=Icon::Trash2 label=remove_label size=Size::Sm disabled=locked on:click=remove/>
            <input
                type="checkbox" role="switch" class="toggle"
                aria-label=tf!("Give {} to the agents", "Donner {} aux agents", label)
                prop:checked=move || server.with(|server| server.enabled)
                disabled=locked
                on:change=move |event| toggle(event_target_checked(&event))
            />
        </Row>
    }
}

#[component]
fn ServerDialog(name: Option<String>, #[prop(into)] on_close: Callback<()>) -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let is_new = name.is_none();
    let known = name.as_ref().and_then(|name| {
        let settings = app.shell.settings;
        settings.with_untracked(|all| all.mcp_servers.get(name).cloned())
    });
    let known = known.unwrap_or_default();
    let title = name
        .clone()
        .unwrap_or_else(|| t!("Add MCP server", "Ajouter un serveur MCP").into());
    let id = RwSignal::new(name.unwrap_or_default());
    let remote = RwSignal::new(!known.url.is_empty());
    let command = RwSignal::new(known.command.clone());
    let args = RwSignal::new(known.args.join("\n"));
    let env = RwSignal::new(pairs_text(&known.env, "="));
    let url = RwSignal::new(known.url.clone());
    let headers = RwSignal::new(pairs_text(&known.headers, ": "));
    let status = RwSignal::new(Status::Idle);
    let problem = RwSignal::new(None::<String>);
    let known = StoredValue::new(known);
    let save = move || {
        problem.set(None);
        let name = id.get_untracked().trim().to_owned();
        if is_new {
            let checked = app
                .shell
                .settings
                .with_untracked(|all| check_name(&name, all));
            if let Err(text) = checked {
                return problem.set(Some(text));
            }
        }
        let draft = Draft {
            remote: remote.get_untracked(),
            command: command.get_untracked(),
            args: args.get_untracked(),
            env: env.get_untracked(),
            url: url.get_untracked(),
            headers: headers.get_untracked(),
        };
        let server = match known.with_value(|known| draft.server(known)) {
            Ok(server) => server,
            Err(text) => return problem.set(Some(text)),
        };
        saver.save(
            status,
            move |settings| {
                if is_new {
                    check_name(&name, settings)?;
                }
                settings.mcp_servers.insert(name, server);
                Ok(())
            },
            move || on_close.run(()),
        );
    };
    let footer = move || {
        view! {
            <Note status/>
            <Button on:click=move |_| on_close.run(())>{common::CANCEL.get()}</Button>
            <Button kind=Kind::Primary busy=Signal::derive(move || status.get() == Status::Saving) on:click=move |_| save()>
                {if is_new { t!("Add server", "Ajouter le serveur") } else { t!("Save", "Enregistrer") }}
            </Button>
        }
        .into_any()
    };
    view! {
        <Dialog title on_close=move |()| on_close.run(()) footer=Box::new(footer)>
            <Segmented
                label={t!("Kind of server", "Type de serveur")} value=remote
                on_change=move |next| {
                    problem.set(None);
                    remote.set(next);
                }
                options=vec![
                    (false, t!("Program", "Programme")),
                    (true, t!("Web address", "Adresse web")),
                ]
            />
            {is_new.then(|| view! {
                <TextField
                    label={common::NAME.get()} value=id mono=true autofocus=true placeholder="docs"
                    hint={t!("Lowercase letters, digits, - and _. It cannot be changed later.", "Minuscules, chiffres, - et _. Il ne pourra plus être changé.")}
                />
            })}
            <Show
                when=move || remote.get()
                fallback=move || view! {
                    <TextField
                        label={common::COMMAND.get()} value=command mono=true placeholder="npx"
                        hint={t!("The program alone, on the computer of the server.", "Le programme seul, sur l’ordinateur du serveur.")}
                    />
                    <Lines
                        id="mcp-args" label={t!("Arguments", "Arguments")} value=args
                        hint={t!("One per line, without quotes.", "Un par ligne, sans guillemets.")}
                    />
                    <Lines
                        id="mcp-env" label={t!("Variables", "Variables")} value=env
                        hint={t!("NAME=value, one per line. Put keys here and not in the arguments: they are not shown again.", "NOM=valeur, une par ligne. Mettez les clés ici et pas dans les arguments : elles ne sont plus affichées ensuite.")}
                    />
                }
            >
                <TextField
                    label={t!("Address", "Adresse")} value=url mono=true placeholder="https://example.com/mcp"
                />
                <Lines
                    id="mcp-headers" label={t!("Headers", "En-têtes")} value=headers
                    hint={t!("Name: value, one per line. Put keys here and not in the address: they are not shown again. A server that asks you to sign in on a page does not work from here.", "Nom: valeur, un par ligne. Mettez les clés ici et pas dans l’adresse : elles ne sont plus affichées ensuite. Un serveur qui demande de se connecter sur une page ne marche pas depuis ici.")}
                />
            </Show>
            {move || problem.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
        </Dialog>
    }
}

#[component]
fn Lines(
    id: &'static str,
    label: &'static str,
    value: RwSignal<String>,
    hint: &'static str,
) -> impl IntoView {
    let note = format!("{id}-note");
    view! {
        <div class="field">
            <label for=id>{label}</label>
            <textarea
                id=id class="input mono" rows="3" bind:value=value spellcheck="false"
                autocapitalize="none" autocomplete="off" aria-describedby=note.clone()
            ></textarea>
            <p class="note" id=note>{hint}</p>
        </div>
    }
}

#[derive(Clone, PartialEq)]
enum Load {
    Loading,
    Ready(AgentTools),
    Failed(String),
}

#[component]
fn OfAgent() -> impl IntoView {
    let app = use_app();
    if !untrack(|| app.shell.full_access()) {
        return view! {
            <p class="settings-empty">
                {t!("A read-only device cannot list what the agents work with. Use a device with full access.", "Un appareil en lecture seule ne peut pas lister ce que les agents utilisent. Utilisez un appareil avec accès complet.")}
            </p>
        }
        .into_any();
    }
    let picked = RwSignal::new(None::<AgentId>);
    let project = RwSignal::new(String::new());
    let agents = Signal::derive(move || {
        app.shell.agents.with(|all| {
            all.iter()
                .map(|agent| SelectOption::new(agent.id.to_string(), agent.name.clone()))
                .collect::<Vec<_>>()
        })
    });
    let agent = Memo::new(move |_| {
        app.shell.agents.with(|all| {
            let known = picked
                .get()
                .filter(|id| all.iter().any(|agent| agent.id == *id));
            known.or_else(|| all.first().map(|agent| agent.id.clone()))
        })
    });
    let projects = Signal::derive(move || {
        let every = SelectOption::new("", t!("No project", "Aucun projet"));
        let all = app.shell.projects.get().into_iter();
        let all = all.map(|project| SelectOption::new(project.id.to_string(), project.name));
        std::iter::once(every).chain(all).collect::<Vec<_>>()
    });
    // What the answer depends on. Turning something off changes nothing in it that is shown.
    let asked = Memo::new(move |_| {
        let agent = agent.get()?;
        let (servers, entry) = app.shell.settings.with(|all| {
            let entry = all.agents.get(&agent);
            let entry = entry.map(|entry| (entry.driver, entry.env.clone()));
            (all.mcp_servers.clone(), entry)
        });
        let project = Some(project.get())
            .filter(|id| !id.is_empty())
            .map(ProjectId::new);
        Some((agent, project, servers, entry))
    });
    let tools = RwSignal::new(Load::Loading);
    // Only the newest request may fill the list: an older one may answer late.
    let latest = StoredValue::new(0u32);
    let load = move || {
        let Some((agent, project_id, ..)) = asked.get_untracked() else {
            return;
        };
        let ticket = latest.get_value().wrapping_add(1);
        latest.set_value(ticket);
        let reply = app.net.call(AgentToolsGet { agent, project_id });
        spawn_local(async move {
            let answer = match reply.await {
                Ok(tools) => Load::Ready(tools),
                Err(error) => Load::Failed(error.message),
            };
            if latest.try_get_value() == Some(ticket) {
                let _ = tools.try_set(answer);
            }
        });
    };
    Effect::new(
        move |before: Option<Option<(AgentId, Option<ProjectId>)>>| {
            let now = asked.get().map(|(agent, project, ..)| (agent, project));
            // Another agent: its list must not stand under the name of the last one.
            if before.is_some_and(|before| before != now) {
                tools.set(Load::Loading);
            }
            load();
            now
        },
    );
    view! {
        <Block title={t!("What an agent works with", "Ce qu’utilise un agent")}>
            <Show
                when=move || agent.get().is_some()
                fallback=|| view! { <p class="settings-empty">{t!("No provider was found.", "Aucun fournisseur trouvé.")}</p> }
            >
                <Row words=&index::TOOLS_OF_AGENT>
                    <Select
                        options=agents label={t!("Provider", "Fournisseur")}
                        value=Signal::derive(move || agent.get().map(|id| id.to_string()).unwrap_or_default())
                        on_change=move |id: String| picked.set(Some(AgentId::new(id)))
                    />
                    <Select
                        options=projects label={common::PROJECT.get()} value=project
                        on_change=move |id| project.set(id)
                    />
                </Row>
            </Show>
        </Block>
        {move || {
            let agent = agent.get()?;
            Some(match tools.get() {
                Load::Loading => view! {
                    <p class="settings-empty" role="status">{t!("Reading…", "Lecture…")}</p>
                }.into_any(),
                Load::Failed(error) => view! {
                    <div class="settings-empty">
                        <p role="alert">{error}</p>
                        <Button size=Size::Sm on:click=move |_| load()>{common::TRY_AGAIN.get()}</Button>
                    </div>
                }.into_any(),
                Load::Ready(tools) => view! { <Listed agent tools/> }.into_any(),
            })
        }}
    }
    .into_any()
}

#[component]
fn Listed(agent: AgentId, tools: AgentTools) -> impl IntoView {
    let app = use_app();
    let info = app
        .shell
        .agents
        .with_untracked(|all| all.iter().find(|one| one.id == agent).cloned());
    let driver = info.as_ref().map_or(Driver::Unknown, |info| info.driver);
    let name = info.map_or_else(|| agent.to_string(), |info| info.name);
    let own_is_known = matches!(driver, Driver::Claude | Driver::Codex);
    let AgentTools {
        servers,
        skills,
        problems,
    } = tools;
    let no_servers = servers.is_empty();
    let servers = {
        let agent = agent.clone();
        let rows = servers
            .into_iter()
            .map(move |server| server_row(&agent, server));
        rows.collect_view()
    };
    let many = skills.len() > MANY;
    let wanted = RwSignal::new(String::new());
    let skills = StoredValue::new(skills);
    let found = Memo::new(move |_| {
        let wanted = wanted.get().trim().to_lowercase();
        skills.with_value(|all| {
            let all = all.iter().enumerate();
            all.filter(|(_, skill)| matches_skill(skill, &wanted))
                .map(|(at, _)| at)
                .collect::<Vec<_>>()
        })
    });
    view! {
        {(!problems.is_empty()).then(|| view! {
            <div class="agent-advice" role="status">
                <p>{tf!("Some files of {} could not be read, so this list may not be complete.", "Certains fichiers de {} n’ont pas pu être lus : cette liste est peut-être incomplète.", name)}</p>
                {problems.into_iter().map(|problem| view! { <p class="setup-command" dir="auto">{problem}</p> }).collect_view()}
            </div>
        })}
        <Block title={t!("MCP servers", "Serveurs MCP")}>
            {servers}
            {no_servers.then(|| view! { <p class="srow-plain">{t!("It starts without any server.", "Il démarre sans aucun serveur.")}</p> })}
            {(!own_is_known).then(|| view! {
                <p class="srow-plain">{tf!("Servers that are set up in {} itself are not shown here.", "Les serveurs configurés dans {} lui-même n’apparaissent pas ici.", name)}</p>
            })}
        </Block>
        <Block title={t!("Skills", "Compétences")}>
            {many.then(|| view! {
                <TextField label={t!("Find a skill", "Trouver une compétence")} value=wanted/>
            })}
            <For each=move || found.get() key=|at| *at let:at>
                {skills.with_value(|all| all.get(at).cloned()).map(|skill| skill_row(&agent, skill))}
            </For>
            {move || found.with(Vec::is_empty).then(|| view! {
                <p class="srow-plain">{if wanted.with(|text| text.trim().is_empty()) {
                    t!("No skill was found in its folders.", "Aucune compétence trouvée dans ses dossiers.")
                } else {
                    t!("No skill has these words.", "Aucune compétence ne contient ces mots.")
                }}</p>
            })}
        </Block>
    }
}

fn matches_skill(skill: &ToolSkill, wanted: &str) -> bool {
    let skill = &skill.skill;
    wanted.split_whitespace().all(|word| {
        skill.name.to_lowercase().contains(word) || skill.description.to_lowercase().contains(word)
    })
}

fn server_row(agent: &AgentId, server: ToolServer) -> AnyView {
    let origin = match server.origin {
        ToolOrigin::Here => t!("From the list above", "De la liste ci-dessus"),
        ToolOrigin::Personal => t!(
            "From your own files of the agent",
            "De vos fichiers de l’agent"
        ),
        ToolOrigin::Project => t!("From the project", "Du projet"),
        ToolOrigin::Unknown => common::UNKNOWN_STATE.get(),
    };
    let kind = match server.remote {
        true => t!("web address", "adresse web"),
        false => t!("program", "programme"),
    };
    let mut hint = format!("{origin}, {kind}");
    if !server.can_switch {
        hint.push_str(t!(
            ". Its name has characters that keep it from being turned off here.",
            ". Son nom contient des caractères qui empêchent de le désactiver ici."
        ));
        return view! { <Row words=plain(server.name, hint)>""</Row> }.into_any();
    }
    let binding = switch(agent, &server.name, |a| &a.mcp_off, |a| &mut a.mcp_off);
    view! { <SwitchRow entry=plain(server.name, hint) binding/> }.into_any()
}

fn skill_row(agent: &AgentId, skill: ToolSkill) -> AnyView {
    let ToolSkill { skill, key, .. } = skill;
    let source = match skill.source {
        SkillSource::Project => t!("Project", "Projet"),
        SkillSource::Personal => t!("Personal", "Personnelle"),
        SkillSource::App | SkillSource::Provider | SkillSource::System => {
            t!("Built in", "Intégrée")
        }
        SkillSource::Unknown => common::UNKNOWN_STATE.get(),
    };
    let hint = match skill.description.is_empty() {
        true => source.to_owned(),
        false => format!("{source}. {}", skill.description),
    };
    let words = plain(skill.name, hint);
    match key {
        Some(key) => {
            let binding = switch(agent, &key, |a| &a.skills_off, |a| &mut a.skills_off);
            view! { <SwitchRow entry=words binding/> }.into_any()
        }
        None => view! { <Row words>""</Row> }.into_any(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(all: &[(&str, &str)]) -> BTreeMap<String, String> {
        all.iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect()
    }

    fn draft(remote: bool) -> Draft {
        Draft {
            remote,
            command: " npx ".into(),
            args: "-y\n\na b\n".into(),
            env: "KEY=x=y".into(),
            url: " https://example.com/mcp ".into(),
            headers: "Authorization: Bearer a:b".into(),
        }
    }

    #[test]
    fn a_server_keeps_only_what_belongs_to_its_kind() {
        let known = McpServer {
            enabled: false,
            ..McpServer::default()
        };
        let program = draft(false).server(&known).unwrap();
        assert_eq!((program.command.as_str(), program.args.len()), ("npx", 2));
        assert_eq!(program.env, pairs(&[("KEY", "x=y")]));
        assert!(program.url.is_empty() && program.headers.is_empty() && !program.enabled);
        let web = draft(true).server(&known).unwrap();
        assert_eq!(web.url, "https://example.com/mcp");
        assert_eq!(web.headers, pairs(&[("Authorization", "Bearer a:b")]));
        assert!(web.command.is_empty() && web.args.is_empty() && web.env.is_empty());
    }

    #[test]
    fn a_server_that_cannot_start_is_refused() {
        let known = McpServer::default();
        for command in ["", "  ", "npx -y docs"] {
            let draft = Draft {
                command: command.into(),
                ..draft(false)
            };
            assert!(draft.server(&known).is_err(), "{command:?}");
        }
        let spaced = Draft {
            command: "/opt/my tools/docs".into(),
            ..draft(false)
        };
        assert!(spaced.server(&known).is_ok());
        for url in ["", "example.com", "file:///x", "javascript:alert(1)"] {
            let draft = Draft {
                url: url.into(),
                ..draft(true)
            };
            assert!(draft.server(&known).is_err(), "{url:?}");
        }
    }

    #[test]
    fn headers_are_read_line_by_line() {
        let stored = pairs(&[("X-Key", HIDDEN)]);
        assert_eq!(parse_headers("", &stored), Ok(BTreeMap::new()));
        assert_eq!(
            parse_headers(&pairs_text(&stored, ": "), &stored),
            Ok(stored.clone())
        );
        assert_eq!(parse_headers("A:\r\n", &stored), Ok(pairs(&[("A", "")])));
        for (text, needle) in [
            ("A: 1\nbroken", "Line 2"),
            (": x", "Line 1"),
            ("A: 1\nA: 2", "twice"),
        ] {
            assert!(
                parse_headers(text, &stored).unwrap_err().contains(needle),
                "{text:?}"
            );
        }
        let moved = format!("X-Other: {HIDDEN}");
        assert!(parse_headers(&moved, &stored).is_err());
    }

    #[test]
    fn names_are_checked_before_they_are_sent() {
        let mut settings = Settings::default();
        settings
            .mcp_servers
            .insert("docs".into(), McpServer::default());
        assert!(check_name("other", &settings).is_ok());
        for bad in ["docs", "", "Docs", "rustycrew"] {
            assert!(check_name(bad, &settings).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_row_does_not_show_what_follows_the_address() {
        let mut server = McpServer {
            url: "https://x/mcp?key=s3cret".into(),
            ..McpServer::default()
        };
        assert_eq!(summary(&server), "https://x/mcp");
        server.url.clear();
        server.command = "npx".into();
        server.args = vec!["-y".into(), "docs".into()];
        assert_eq!(summary(&server), "npx -y docs");
    }

    #[test]
    fn a_name_is_in_the_list_once_or_not_at_all() {
        let mut names = vec!["a".to_owned()];
        set_off(&mut names, "b", true);
        set_off(&mut names, "b", true);
        assert_eq!(names, ["a", "b"]);
        set_off(&mut names, "a", false);
        set_off(&mut names, "gone", false);
        assert_eq!(names, ["b"]);
    }
}
