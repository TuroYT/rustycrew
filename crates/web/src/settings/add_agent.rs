//! Adding a provider: another account of Claude Code or Codex, or any agent that speaks the Agent
//! Client Protocol.

use super::agents::{check_new_id, lines};
use super::save::{Note, Status, use_saver};
use crate::app::use_app;
use crate::ui::{Button, Dialog, Kind, Segmented, TextField};
use leptos::prelude::*;
use rustycrew_i18n::{common, t, tf};
use rustycrew_proto::{AgentId, AgentSettings, Driver, Settings};

/// Leaves room for a few digits under the limit of an id.
const MAX_SUGGESTED: usize = 28;

/// What tells the accounts of an agent apart: the id of the entry that ships with RustyCrew and
/// the variable that names the folder of an account.
fn account_of(driver: Driver) -> Option<(&'static str, &'static str)> {
    match driver {
        Driver::Claude => Some(("claude", "CLAUDE_CONFIG_DIR")),
        Driver::Codex => Some(("codex", "CODEX_HOME")),
        Driver::Acp | Driver::Unknown => None,
    }
}

/// A free id made from a name: `claude-work` for "Work".
fn suggest_id(built_in: &str, name: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut id = built_in.to_owned();
    let words = name.split(|c: char| !c.is_ascii_alphanumeric());
    for word in words.filter(|word| !word.is_empty()) {
        let word = word.to_ascii_lowercase();
        // The name often repeats the agent: "Claude work".
        if word != built_in && id.len() + word.len() < MAX_SUGGESTED {
            id = format!("{id}-{word}");
        }
    }
    if id != built_in && !taken(&id) {
        return id;
    }
    (2..)
        .map(|number| format!("{id}-{number}"))
        .find(|id| !taken(id))
        .unwrap_or(id)
}

/// Another account of an agent, in a folder of its own.
fn account(
    settings: &Settings,
    driver: Driver,
    name: &str,
    folder: &str,
) -> Result<AgentSettings, String> {
    let (built_in, variable) = account_of(driver).ok_or_else(String::new)?;
    let folder = folder.trim();
    if folder.is_empty() {
        return Err(t!(
            "Enter the folder of the account.",
            "Saisissez le dossier du compte."
        )
        .into());
    }
    // A program that had to be named by its path is at the same place for every account.
    let program = settings.agents.get(&AgentId::new(built_in));
    let command = program.map_or("", |agent| agent.command.trim());
    Ok(AgentSettings {
        name: name.trim().to_owned(),
        driver: Some(driver),
        command: match command {
            "" => built_in.to_owned(),
            own => own.to_owned(),
        },
        env: [(variable.to_owned(), folder.to_owned())].into(),
        ..AgentSettings::default()
    })
}

#[component]
pub(super) fn AddAgent(
    #[prop(into)] on_added: Callback<AgentId>,
    #[prop(into)] on_close: Callback<()>,
) -> impl IntoView {
    let app = use_app();
    let saver = use_saver();
    let driver = RwSignal::new(Driver::Claude);
    let name = RwSignal::new(String::new());
    let command = RwSignal::new(String::new());
    let args = RwSignal::new(String::new());
    let status = RwSignal::new(Status::Idle);
    let problem = RwSignal::new(None::<String>);
    let taken = move |wanted: &str| {
        let known = app
            .shell
            .agents
            .with_untracked(|all| all.iter().any(|agent| agent.id.as_str() == wanted));
        known
            || app
                .shell
                .settings
                .with_untracked(|all| all.agents.contains_key(&AgentId::new(wanted)))
    };
    // The id and the folder follow what is above them until the user writes their own.
    let id = RwSignal::new(String::new());
    let folder = RwSignal::new(String::new());
    let suggested = StoredValue::new((String::new(), String::new()));
    Effect::new(move |_| {
        let next = match account_of(driver.get()) {
            Some((built_in, _)) => name.with(|name| suggest_id(built_in, name, taken)),
            None => String::new(),
        };
        if id.get_untracked() == suggested.get_value().0 {
            id.set(next.clone());
            suggested.update_value(|all| all.0 = next);
        }
    });
    Effect::new(move |_| {
        let next = id.with(|id| match id.trim() {
            "" => String::new(),
            id => format!("~/.{id}"),
        });
        if folder.get_untracked() == suggested.get_value().1 {
            folder.set(next.clone());
            suggested.update_value(|all| all.1 = next);
        }
    });
    let is_account = Memo::new(move |_| account_of(driver.get()).is_some());
    let add = move || {
        problem.set(None);
        let id = match check_new_id(&id.get_untracked(), taken) {
            Ok(id) => id,
            Err(text) => return problem.set(Some(text)),
        };
        let name = name.get_untracked();
        let driver = driver.get_untracked();
        let agent = if account_of(driver).is_some() {
            let folder = folder.get_untracked();
            let agent = app
                .shell
                .settings
                .with_untracked(|settings| account(settings, driver, &name, &folder));
            match agent {
                Ok(agent) => agent,
                Err(text) => return problem.set(Some(text)),
            }
        } else {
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
            AgentSettings {
                name: name.trim().to_owned(),
                driver: Some(driver),
                command,
                args: lines(&args.get_untracked()),
                ..AgentSettings::default()
            }
        };
        let added = id.clone();
        saver.save(
            status,
            move |settings| {
                if settings.agents.contains_key(&id) {
                    return Err(tf!(
                        "An agent called {id} already exists.",
                        "Un agent nommé {id} existe déjà."
                    ));
                }
                settings.agents.insert(id, agent);
                Ok(())
            },
            move || {
                on_added.run(added);
                on_close.run(());
            },
        );
    };
    let footer = move || {
        view! {
            <Note status/>
            <Button on:click=move |_| on_close.run(())>{common::CANCEL.get()}</Button>
            <Button kind=Kind::Primary busy=Signal::derive(move || status.get() == Status::Saving) on:click=move |_| add()>
                {t!("Add provider", "Ajouter un fournisseur")}
            </Button>
        }
        .into_any()
    };
    let id_field = move || {
        view! {
            <TextField
                label={t!("Id", "Identifiant")} value=id mono=true placeholder={t!("my-agent", "mon-agent")}
                hint={t!("Lowercase letters, digits, - and _. It cannot be changed later.", "Minuscules, chiffres, - et _. Il ne pourra plus être changé.")}
            />
        }
    };
    view! {
        <Dialog title={t!("Add provider", "Ajouter un fournisseur")} on_close=move |()| on_close.run(()) footer=Box::new(footer)>
            <Segmented
                label={t!("Kind of provider", "Type de fournisseur")} value=driver
                on_change=move |next| {
                    problem.set(None);
                    driver.set(next);
                }
                options=vec![
                    (Driver::Claude, "Claude Code"),
                    (Driver::Codex, "Codex"),
                    (Driver::Acp, t!("Other", "Autre")),
                ]
            />
            <p>{move || if is_account.get() {
                t!("Another account of an agent that you already use. It gets a folder of its own for its sign-in, its settings and its skills. Once it is added, sign in to it from its page.", "Un autre compte pour un agent que vous utilisez déjà. Il a son propre dossier pour sa connexion, ses réglages et ses compétences. Une fois ajouté, connectez-vous depuis sa page.")
            } else {
                t!("Any program that speaks the Agent Client Protocol over standard input and output can be added.", "Tout programme qui parle l’Agent Client Protocol sur l’entrée et la sortie standard peut être ajouté.")
            }}</p>
            <TextField
                label={common::NAME.get()} value=name autofocus=true
                placeholder={t!("Work", "Travail")}
                hint={t!("Shown in lists. Empty uses the id.", "Affiché dans les listes. Vide, l’identifiant est utilisé.")}
            />
            {id_field}
            <Show
                when=move || is_account.get()
                fallback=move || view! {
                    <TextField label={common::COMMAND.get()} value=command mono=true placeholder={t!("my-agent", "mon-agent")}/>
                    <div class="field">
                        <label for="add-agent-args">{t!("Arguments", "Arguments")}</label>
                        <textarea id="add-agent-args" class="input mono" rows="3" bind:value=args spellcheck="false"></textarea>
                        <p class="note">{t!("One per line, for example --acp.", "Un par ligne, par exemple --acp.")}</p>
                    </div>
                }
            >
                <TextField
                    label={t!("Account folder", "Dossier du compte")} value=folder mono=true
                    hint={t!("On the computer of the server. It is created if it is not there. To take over an account that you already use in a terminal, give its folder.", "Sur l’ordinateur du serveur. Il est créé s’il n’existe pas. Pour reprendre un compte que vous utilisez déjà dans un terminal, indiquez son dossier.")}
                />
            </Show>
            {move || problem.get().map(|text| view! { <p class="form-error" role="alert">{text}</p> })}
        </Dialog>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_come_from_the_name_and_are_free() {
        let suggest = |name: &str, taken: &[&str]| {
            suggest_id("claude", name, |id| id == "claude" || taken.contains(&id))
        };
        assert_eq!(suggest("", &[]), "claude-2");
        assert_eq!(suggest("", &["claude-2"]), "claude-3");
        assert_eq!(suggest("Work", &[]), "claude-work");
        assert_eq!(suggest("Work", &["claude-work"]), "claude-work-2");
        assert_eq!(suggest(" Claude (Work) ", &[]), "claude-work");
        assert_eq!(suggest("../x y", &[]), "claude-x-y");
        assert_eq!(suggest("日本", &[]), "claude-2");
        for name in ["Équipe été", "a-very-long-name that goes on and on", "9"] {
            let id = suggest(name, &[]);
            assert!(check_new_id(&id, |_| false).is_ok(), "{id}");
        }
        // Without the built-in entry, its id alone still says nothing about the account.
        assert_eq!(suggest_id("codex", "", |_| false), "codex-2");
    }

    #[test]
    fn an_account_is_the_same_program_with_another_folder() {
        let mut settings = Settings::default();
        let work = |settings: &Settings| {
            account(settings, Driver::Claude, " Work ", " ~/.claude-work ").unwrap()
        };
        let agent = work(&settings);
        assert_eq!(agent.name, "Work");
        assert_eq!(agent.driver, Some(Driver::Claude));
        assert_eq!(agent.command, "claude");
        assert_eq!(agent.env["CLAUDE_CONFIG_DIR"], "~/.claude-work");
        assert!(agent.enabled);

        let own = AgentSettings {
            command: "/opt/claude".into(),
            env: [("ANTHROPIC_API_KEY".into(), "key".into())].into(),
            ..AgentSettings::default()
        };
        settings.agents.insert("claude".into(), own);
        let agent = work(&settings);
        assert_eq!(agent.command, "/opt/claude");
        assert_eq!(agent.env.len(), 1, "the key belongs to the other account");

        let codex = account(&settings, Driver::Codex, "", "/x").unwrap();
        assert_eq!(codex.env["CODEX_HOME"], "/x");
        assert!(account(&settings, Driver::Codex, "", "  ").is_err());
        assert!(account(&settings, Driver::Acp, "", "/x").is_err());
    }
}
