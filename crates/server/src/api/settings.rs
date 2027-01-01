//! Settings, usage and the list of devices.

use super::{Reply, accounts, invalid, mcp_servers, paths};
use crate::{Shared, util::internal};
use rustycrew_proto::{rpc::*, *};
use tokio::sync::Mutex;

const MAX_AGENTS: usize = 64;
const MAX_ENV: usize = 64;
const MAX_ARGS: usize = 64;
const MAX_MODELS: usize = 200;
pub(crate) const MAX_KEYBINDINGS: usize = 400;
pub(crate) const MAX_TEXT_CHARS: usize = 20_000;
pub(crate) const MAX_SETTLE_DAYS: u32 = 3_650;

/// Every device saves through its own connection: reading the stored copy, merging the
/// changes into it and writing it back must not interleave.
static SAVING: Mutex<()> = Mutex::const_new(());

pub async fn save(app: &Shared, device: &Device, changes: &SettingsPatch) -> Reply<Settings> {
    // The transport already refuses it. A read-only copy hides launch arguments that
    // `keep_hidden` does not put back, so saving one would wipe them.
    if device.access != Access::Full {
        return Err(RpcError::new(
            ErrorCode::Forbidden,
            "This device is read-only and cannot change settings.",
        ));
    }
    let _alone = SAVING.lock().await;
    let stored = app.store.settings().await.map_err(internal)?;
    let seen = stored.for_client(device.access);
    let mut settings = changes.apply(&seen)?.keep_hidden(&stored);
    settings.migrate_keybindings();
    let folders = accounts::settle(&mut settings, &stored)?;
    validate(app, &settings)?;
    accounts::create(&folders)?;
    app.store.settings_save(&settings).await.map_err(internal)?;
    if settings.auto_resume != stored.auto_resume {
        app.engine.ring_alarm();
    }
    // The socket of each client hides what that device may not see.
    app.hub.shell(ShellChange::Settings {
        settings: settings.clone(),
    });
    if settings.agents != stored.agents {
        // Probing takes a while and publishes by itself as it goes.
        let app = app.clone();
        tokio::spawn(async move {
            app.catalog.refresh(&app).await;
        });
    }
    Ok(settings.for_client(device.access))
}

fn validate(app: &Shared, settings: &Settings) -> Reply<()> {
    check_prefix(&settings.branch_prefix)?;
    check_path("The worktree folder", &settings.worktree_root, true)?;
    check_path("The shell", &settings.shell, false)?;
    if settings.settle_after_days > MAX_SETTLE_DAYS {
        return Err(invalid(format!(
            "Threads can settle after {MAX_SETTLE_DAYS} days at most. Use 0 to turn it off."
        )));
    }
    let presets = &settings.snooze_presets;
    if presets.len() > MAX_SNOOZE_PRESETS || !presets.iter().all(|preset| preset.is_valid()) {
        return Err(invalid(format!(
            "The snooze menu takes {MAX_SNOOZE_PRESETS} options at most, each from 1 minute to a year, or at a time of day."
        )));
    }
    if settings.commit_instructions.chars().count() > MAX_TEXT_CHARS {
        return Err(invalid(format!(
            "The instructions for commit messages can have {MAX_TEXT_CHARS} characters at most."
        )));
    }
    check_bots(&settings.wake_bots)?;
    check_dictation(&settings.dictation)?;
    check_agents(settings)?;
    mcp_servers::check(settings)?;
    check_keybindings(settings)?;
    check_known_agent(
        app,
        settings,
        &settings.default_config.agent,
        "default agent",
    )?;
    if let Some(writer) = &settings.writer {
        check_known_agent(app, settings, &writer.agent, "agent that writes texts")?;
    }
    Ok(())
}

fn check_bots(bots: &[String]) -> Reply<()> {
    if bots.len() > MAX_BOTS {
        return Err(invalid(format!("Name {MAX_BOTS} bots at most.")));
    }
    match bots.iter().find(|bot| !is_login(bot)) {
        Some(bad) => Err(invalid(format!(
            "“{}” is not the name of a GitHub account.",
            crate::util::first_chars(bad, 60)
        ))),
        None => Ok(()),
    }
}

fn check_dictation(dictation: &DictationSettings) -> Reply<()> {
    let is_id = crate::dictation::is_id;
    if !(dictation.live.is_empty() || is_id(&dictation.live)) || !is_id(&dictation.pieces) {
        return Err(invalid(
            "A model for dictation has a name such as elevenlabs/scribe-v3.",
        ));
    }
    let language = &dictation.language;
    let is_code =
        matches!(language.len(), 2 | 3) && language.bytes().all(|b| b.is_ascii_lowercase());
    if !language.is_empty() && !is_code {
        return Err(invalid(
            "The language for dictation is a code of two or three letters, such as fr.",
        ));
    }
    Ok(())
}

/// A branch prefix such as `crew/`: what git accepts at the start of a branch name.
pub(crate) fn check_prefix(prefix: &str) -> Reply<()> {
    let bad = prefix.starts_with(['-', '/', '.'])
        || prefix.contains("..")
        || prefix.contains("//")
        || prefix.contains("@{")
        || prefix.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        })
        || prefix.chars().count() > 40;
    if bad {
        return Err(invalid(
            "The branch prefix cannot start with - / or ., contain spaces or ~ ^ : ? * [ \\ .., and has at most 40 characters.",
        ));
    }
    Ok(())
}

/// Empty means "the default". A folder need not exist yet: it is created when used.
pub(crate) fn check_path(what: &str, value: &str, folder: bool) -> Reply<()> {
    if value.is_empty() {
        return Ok(());
    }
    if value.trim() != value || value.contains(['\0', '\n']) || value.chars().count() > 1_000 {
        return Err(invalid(format!("{what} is not a valid path.")));
    }
    if folder {
        paths::expand(value).map_err(|error| invalid(format!("{what}: {}", error.message)))?;
    }
    Ok(())
}

fn check_agents(settings: &Settings) -> Reply<()> {
    if settings.agents.len() > MAX_AGENTS {
        return Err(invalid(format!(
            "At most {MAX_AGENTS} agents can be set up."
        )));
    }
    for (id, agent) in &settings.agents {
        let name = id.as_str();
        if !is_agent_id(name) {
            return Err(invalid(format!(
                "“{name}” cannot name an agent: use lowercase letters, digits, - and _, starting with a letter."
            )));
        }
        check_agent(name, agent)?;
    }
    Ok(())
}

pub(crate) fn is_agent_id(name: &str) -> bool {
    name.len() <= 48
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
}

pub(crate) fn check_agent(name: &str, agent: &AgentSettings) -> Reply<()> {
    let text = |value: &str| value.contains('\0') || value.chars().count() > 2_000;
    if text(&agent.name) || text(&agent.command) || agent.args.iter().any(|arg| text(arg)) {
        return Err(invalid(format!(
            "The settings of the agent {name} contain text that is too long or has a null character."
        )));
    }
    if agent.args.len() > MAX_ARGS
        || agent.env.len() > MAX_ENV
        || agent.extra_models.len() > MAX_MODELS
    {
        return Err(invalid(format!(
            "The agent {name} has too many arguments, variables or models."
        )));
    }
    mcp_servers::check_off(name, agent)?;
    for (key, value) in &agent.env {
        let valid = key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !valid || text(value) {
            return Err(invalid(format!(
                "“{key}” cannot be an environment variable of the agent {name}: use letters, digits and _, not starting with a digit."
            )));
        }
    }
    if agent
        .extra_models
        .iter()
        .any(|model| model.trim().is_empty() || text(model))
    {
        return Err(invalid(format!(
            "The agent {name} has an empty model name."
        )));
    }
    Ok(())
}

fn too_long(text: &str) -> bool {
    text.chars().count() > 100 || text.contains(|c: char| c.is_control())
}

pub(crate) fn is_rule(rule: &Keybinding) -> bool {
    !rule.command.trim_start_matches('-').is_empty()
        && !too_long(&rule.command)
        && !too_long(&rule.key)
        && !rule.when.as_deref().is_some_and(too_long)
}

fn check_keybindings(settings: &Settings) -> Reply<()> {
    let bad = settings
        .keybindings
        .iter()
        .any(|(command, keys)| command.is_empty() || too_long(command) || too_long(keys));
    let rules = &settings.keybinding_rules;
    if settings.keybindings.len() > MAX_KEYBINDINGS
        || rules.len() > MAX_KEYBINDINGS
        || bad
        || !rules.iter().all(is_rule)
    {
        return Err(invalid("The keyboard shortcuts are not valid."));
    }
    Ok(())
}

/// An agent a person can run: a built-in or a custom one, set up and turned on.
fn check_known_agent(app: &Shared, settings: &Settings, id: &AgentId, what: &str) -> Reply<()> {
    if app.catalog.launch(id, settings).is_some() {
        return Ok(());
    }
    Err(invalid(format!(
        "The {what} “{id}” is not available. Choose an agent that is turned on and set up."
    )))
}

pub async fn usage(app: &Shared, call: UsageGet) -> Reply<UsageReport> {
    // A day starts at most 14 hours from UTC.
    if call.utc_offset_minutes.unsigned_abs() > 14 * 60 {
        return Err(invalid("The time zone offset is not valid."));
    }
    let rows = match call.bucket {
        UsageBucket::Day => app.store.usage(call.since, call.utc_offset_minutes).await,
        UsageBucket::Hour => {
            app.store
                .usage_by_hour(call.since, call.utc_offset_minutes)
                .await
        }
    }
    .map_err(internal)?;
    let mut limits = app.store.limits().await.map_err(internal)?;
    for limit in &mut limits {
        limit.window_ms = limit
            .window_ms
            .or_else(|| LimitWindow::length_of_label(&limit.label));
    }
    app.counting.ask();
    let history = app.counting.progress();
    Ok(UsageReport {
        rows,
        limits,
        history,
    })
}

pub async fn devices_status(app: &Shared) -> Reply<Vec<DeviceStatus>> {
    let devices = app.store.devices().await.map_err(internal)?;
    Ok(devices
        .into_iter()
        .map(|device| DeviceStatus {
            kind: DeviceKind::from_name(&device.name),
            connected: app.auth.is_connected(&device.id),
            id: device.id,
        })
        .collect())
}

pub async fn devices(app: &Shared, device: &Device) -> Reply<Vec<Device>> {
    let mut devices = app.store.devices().await.map_err(internal)?;
    for known in &mut devices {
        known.current = known.id == device.id;
    }
    Ok(devices)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_are_what_git_accepts() {
        for good in ["", "crew/", "feature-x/", "a_b/", "é/"] {
            assert!(check_prefix(good).is_ok(), "{good:?}");
        }
        for bad in [
            "-x/", "/x", ".x", "a..b", "a//b", "a b/", "a~", "a^", "a:", "a?", "a*", "a[", "a\\",
            "a@{", "a\n",
        ] {
            assert!(check_prefix(bad).is_err(), "{bad:?}");
        }
        assert!(check_prefix(&"x".repeat(40)).is_ok());
        assert!(check_prefix(&"x".repeat(41)).is_err());
    }

    #[test]
    fn paths_may_be_empty_or_start_with_a_tilde() {
        assert!(check_path("The folder", "", true).is_ok());
        assert!(check_path("The folder", "~/crew", true).is_ok());
        let absolute = if cfg!(windows) {
            r"C:\crew"
        } else {
            "/srv/crew"
        };
        assert!(check_path("The folder", absolute, true).is_ok());
        assert!(check_path("The folder", "relative", true).is_err());
        assert!(check_path("The folder", " /x", true).is_err());
        assert!(check_path("The shell", "zsh", false).is_ok());
        assert!(check_path("The shell", "a\0b", false).is_err());
    }

    #[test]
    fn agents_are_checked_one_by_one() {
        let named = |id: &str, agent: AgentSettings| Settings {
            agents: [(AgentId::new(id), agent)].into(),
            ..Settings::default()
        };
        assert!(check_agents(&named("my-agent_2", AgentSettings::default())).is_ok());
        for bad in ["", "Agent", "2agent", "a b", "é", &"a".repeat(49)] {
            assert!(
                check_agents(&named(bad, AgentSettings::default())).is_err(),
                "{bad:?}"
            );
        }
        let env = |key: &str| AgentSettings {
            env: [(key.to_owned(), "v".to_owned())].into(),
            ..AgentSettings::default()
        };
        assert!(check_agents(&named("a", env("API_KEY_2"))).is_ok());
        for bad in ["", "1KEY", "A=B", "A B", "É"] {
            assert!(check_agents(&named("a", env(bad))).is_err(), "{bad:?}");
        }
        let models = AgentSettings {
            extra_models: vec!["  ".into()],
            ..AgentSettings::default()
        };
        assert!(check_agents(&named("a", models)).is_err());
    }
}
