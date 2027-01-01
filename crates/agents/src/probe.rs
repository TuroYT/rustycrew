//! Finds out whether an agent is installed, signed in, and which models it has,
//! without starting a conversation.
//!
//! Nothing here sends a prompt, so nothing costs anything. Each probe starts the agent
//! in an empty folder, asks what it can say about itself, and ends the process.

use crate::{
    AgentError, Launch, acp, efforts,
    models::{SERVICE_TIER, claude_default, claude_models, ultracode},
    process::{Output, Process, program_name},
    rpc::{CallError, Incoming, Peer, RpcError},
};
use rustycrew_proto::*;
use serde_json::{Value, json};
use std::{path::Path, time::Duration};
use tokio::time::timeout;

/// A probe that takes longer than this has told as much as it will.
const LIMIT: Duration = Duration::from_secs(20);
/// Most pages of models read from Codex.
const MAX_PAGES: usize = 20;
/// How Codex calls the ordinary speed.
const STANDARD_TIER: &str = "default";
/// How long to wait for what the user's own configuration chooses, which nothing depends on.
const CHOICE_LIMIT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub struct Probe {
    pub status: AgentStatus,
    pub version: Option<String>,
    pub models: Vec<ModelInfo>,
    /// What runs when no model is chosen, also one that `models` does not have.
    pub default_model: Option<String>,
    pub commands: Vec<SlashCommand>,
}

impl Probe {
    fn new(status: AgentStatus) -> Self {
        Self {
            status,
            version: None,
            models: Vec::new(),
            default_model: None,
            commands: Vec::new(),
        }
    }
}

/// Gives up after 20 seconds. Never fails: problems become the status.
pub async fn probe(launch: &Launch) -> Probe {
    let mut found = Probe::new(AgentStatus::Checking);
    let folder = match tempfile::tempdir() {
        Ok(folder) => folder,
        Err(error) => {
            found.status = AgentStatus::Error {
                message: format!(
                    "Could not make a temporary folder to look at the agent in: {error}"
                ),
            };
            return found;
        }
    };
    let search = detect(launch, folder.path(), &mut found);
    // What it did say before that stays.
    if timeout(LIMIT, search).await.is_err() && found.status == AgentStatus::Checking {
        found.status = AgentStatus::Error {
            message: format!(
                "{} did not answer within {} seconds.",
                program_name(&launch.command),
                LIMIT.as_secs()
            ),
        };
    }
    found
}

async fn detect(launch: &Launch, folder: &Path, found: &mut Probe) {
    match launch.driver {
        Driver::Claude => claude(launch, folder, found).await,
        Driver::Codex => codex(launch, folder, found).await,
        Driver::Acp => acp::detect(launch, folder, found).await,
        Driver::Unknown => {
            found.status = AgentStatus::Error {
                message: crate::UNKNOWN_DRIVER.into(),
            };
        }
    }
}

/// What a failure to start means for the user.
pub(crate) fn unavailable(error: &AgentError) -> AgentStatus {
    match error {
        AgentError::NotFound(command) => AgentStatus::Missing {
            hint: format!(
                "{command} is not installed or not on PATH. Install it, or give its full path in the agent's settings."
            ),
        },
        error => AgentStatus::Error {
            message: error.to_string(),
        },
    }
}

/// An agent process and the words said to it.
struct Talk {
    process: Process,
    peer: Peer,
}

impl Talk {
    fn start(
        launch: &Launch,
        arguments: &[&str],
        folder: &Path,
        versioned: bool,
        found: &mut Probe,
    ) -> Option<Self> {
        let arguments: Vec<String> = arguments
            .iter()
            .map(|argument| (*argument).to_owned())
            .collect();
        match Process::spawn(launch, &arguments, folder) {
            Ok(process) => {
                let peer = Peer::new(process.outbox(), versioned);
                Some(Self { process, peer })
            }
            Err(error) => {
                found.status = unavailable(&error);
                None
            }
        }
    }

    /// Sends a request and reads until its answer arrives. Whatever the agent asks of
    /// us meanwhile is refused.
    async fn call(&mut self, method: &str, params: Value) -> Result<Value, Failed> {
        let answer = self.peer.request(method, params);
        tokio::pin!(answer);
        loop {
            tokio::select! {
                biased;
                result = &mut answer => return result.map_err(|error| match error {
                    CallError::Rpc(error) => Failed::Refused(error),
                    CallError::Closed => Failed::Ended("the agent ended before answering".to_owned()),
                }),
                output = self.process.next() => match output {
                    Output::Line(line) => {
                        if let Some(Incoming::Request { id, method, .. }) = self.peer.receive(&line) {
                            self.peer.respond(&id, Err(RpcError::method_not_found(&method)));
                        }
                    }
                    Output::Exited(exit) => return Err(Failed::Ended(exit.describe())),
                },
            }
        }
    }
}

enum Failed {
    /// The agent answered with an error.
    Refused(RpcError),
    /// The process ended, with what it left to say.
    Ended(String),
}

impl Failed {
    fn status(&self, agent: &str) -> AgentStatus {
        let message = match self {
            Self::Refused(error) => format!("{agent} refused the connection: {}", error.message),
            Self::Ended(text) => text.clone(),
        };
        AgentStatus::Error { message }
    }
}

/// Asks a control request of Claude Code. The error says why there is no answer.
async fn claude_answer(process: &mut Process, id: &str, request: Value) -> Result<Value, String> {
    let request = json!({ "type": "control_request", "request_id": id, "request": request });
    if process.outbox().send(request.to_string()).is_err() {
        return Err("Claude Code closed its input at once.".to_owned());
    }
    loop {
        match process.next().await {
            Output::Line(line) => {
                let Ok(mut frame) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if frame["type"] == "control_response" && frame["response"]["request_id"] == id {
                    return Ok(frame["response"].take());
                }
            }
            Output::Exited(exit) => return Err(exit.describe()),
        }
    }
}

/// Claude Code. Its `initialize` control request answers with the version, the models
/// and the commands, and makes no model call. `--strict-mcp-config` keeps it from
/// starting the user's own MCP servers.
async fn claude(launch: &Launch, folder: &Path, found: &mut Probe) {
    let arguments = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--strict-mcp-config",
    ];
    let Some(mut talk) = Talk::start(launch, &arguments, folder, false, found) else {
        return;
    };
    let answer = match claude_answer(
        &mut talk.process,
        "probe",
        json!({ "subtype": "initialize" }),
    )
    .await
    {
        Ok(answer) => answer,
        Err(message) => {
            found.status = AgentStatus::Error { message };
            return;
        }
    };
    if answer["subtype"] != "success" {
        let why = answer["error"].as_str().unwrap_or("it gave no reason");
        found.status = AgentStatus::Error {
            message: format!("Claude Code refused to start: {why}"),
        };
        return;
    }
    let answer = &answer["response"];
    found.version = text(&answer["claude_code_version"]);
    found.models = claude_models(&answer["models"]);
    found.default_model = claude_default(&answer["models"]);
    found.commands = claude_commands(&answer["commands"]);
    // Only the account's token source is read: the rest is the user's own business.
    found.status = if answer["account"]["tokenSource"] == "none" {
        AgentStatus::SignedOut {
            hint: "Claude Code is not signed in. Run `claude auth login` in a terminal on the machine that runs RustyCrew, then try again.".to_owned(),
        }
    } else {
        AgentStatus::Ready
    };
    if found.status == AgentStatus::Ready && !found.models.is_empty() {
        // The rows only tell the default of the account, not what the environment or the
        // settings of the user put in its place.
        let ask = json!({ "subtype": "get_settings" });
        let asked = claude_answer(&mut talk.process, "settings", ask);
        if let Ok(Ok(mut answer)) = timeout(CHOICE_LIMIT, asked).await {
            let applied = answer["response"]["applied"].take();
            if let Some(id) = text(&applied["model"]) {
                let known = ModelInfo::find(&found.models, &id).map(|model| model.id.clone());
                found.default_model = Some(known.unwrap_or(id));
            }
            // Versions that do not have it do not speak of it.
            if let Some(available) = applied["ultracodeAvailable"].as_bool() {
                let is_own = applied["ultracodeRequested"] == true;
                let looking = offer_ultracode(&mut talk.process, &mut found.models, available);
                // Unanswered in time: none has it.
                if let Ok(true) = timeout(CHOICE_LIMIT, looking).await {
                    for model in found.models.iter_mut().filter(|model| reaches_xhigh(model)) {
                        model.options.push(ultracode(is_own));
                    }
                }
            }
        }
    }
    talk.process.kill();
}

/// Ultracode runs at this level: the models that have it are those that reach it.
fn reaches_xhigh(model: &ModelInfo) -> bool {
    model.efforts.iter().any(|effort| effort.id == "xhigh")
}

/// Whether Claude Code lets it be used here: an administrator or the settings can turn it off.
/// It only tells for the model it is set to, so one that has it is chosen when that one does
/// not. Changing model can take it seconds, hence no more than once.
async fn offer_ultracode(process: &mut Process, models: &mut [ModelInfo], available: bool) -> bool {
    if available {
        return true;
    }
    let Some(model) = models.iter().find(|model| reaches_xhigh(model)) else {
        return false;
    };
    let set = json!({ "subtype": "set_model", "model": model.id });
    if claude_answer(process, "model", set).await.is_err() {
        return false;
    }
    let ask = json!({ "subtype": "get_settings" });
    let answer = claude_answer(process, "model-settings", ask).await;
    answer.is_ok_and(|answer| answer["response"]["applied"]["ultracodeAvailable"] == true)
}

pub(crate) fn claude_commands(list: &Value) -> Vec<SlashCommand> {
    let commands = list.as_array().into_iter().flatten();
    commands
        .filter_map(|command| {
            let name = command["name"].as_str()?;
            // Names starting like this are internal.
            (!name.starts_with("__")).then(|| SlashCommand {
                name: name.trim_start_matches('/').to_owned(),
                description: text(&command["description"]).unwrap_or_default(),
                argument_hint: text(&command["argumentHint"]).unwrap_or_default(),
            })
        })
        .collect()
}

/// Codex: `initialize`, then who is signed in, then the models.
async fn codex(launch: &Launch, folder: &Path, found: &mut Probe) {
    let Some(mut talk) = Talk::start(launch, &["app-server"], folder, false, found) else {
        return;
    };
    let hello = json!({
        "clientInfo": { "name": "rustycrew", "title": "RustyCrew", "version": env!("CARGO_PKG_VERSION") },
        "capabilities": { "experimentalApi": true },
    });
    match talk.call("initialize", hello).await {
        Ok(reply) => found.version = codex_version(&reply["userAgent"]),
        Err(failed) => {
            found.status = failed.status("Codex");
            return;
        }
    }
    talk.peer.notify("initialized", Value::Null);
    match talk.call("account/read", json!({})).await {
        Ok(account) if account["account"].is_null() && account["requiresOpenaiAuth"] == true => {
            found.status = AgentStatus::SignedOut {
                hint: "Codex is not signed in. Run `codex login` in a terminal on the machine that runs RustyCrew, then try again.".to_owned(),
            };
            return;
        }
        Err(Failed::Ended(message)) => {
            found.status = AgentStatus::Error { message };
            return;
        }
        // Not being able to ask is not being signed out.
        Ok(_) | Err(Failed::Refused(_)) => {}
    }
    if let Err(failed) = codex_models(&mut talk, found).await {
        found.status = failed.status("Codex");
        return;
    }
    found.status = AgentStatus::Ready;
    found.commands = crate::codex::commands::list();
    // `isDefault` is what Codex recommends. The user may have named another one.
    let asked = talk.call("config/read", json!({ "includeLayers": false }));
    if let Ok(Ok(answer)) = timeout(CHOICE_LIMIT, asked).await
        && let Some(own) = text(&answer["config"]["model"])
    {
        found.default_model = Some(own);
    }
    talk.process.kill();
}

async fn codex_models(talk: &mut Talk, found: &mut Probe) -> Result<(), Failed> {
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_PAGES {
        let mut params = json!({ "limit": 100, "includeHidden": false });
        if let Some(cursor) = &cursor {
            params["cursor"] = cursor.as_str().into();
        }
        let page = match talk.call("model/list", params).await {
            Ok(page) => page,
            // A list that cannot be read leaves the models to the agent's own default.
            Err(Failed::Refused(_)) => return Ok(()),
            Err(failed) => return Err(failed),
        };
        for model in page["data"].as_array().into_iter().flatten() {
            if let Some(info) = codex_model(model) {
                if model["isDefault"] == true && found.default_model.is_none() {
                    found.default_model = Some(info.id.clone());
                }
                found.models.push(info);
            }
        }
        cursor = text(&page["nextCursor"]);
        if cursor.is_none() {
            break;
        }
    }
    Ok(())
}

pub(crate) fn codex_model(model: &Value) -> Option<ModelInfo> {
    if model["hidden"] == true {
        return None;
    }
    let id = text(&model["model"]).or_else(|| text(&model["id"]))?;
    Some(ModelInfo {
        name: text(&model["displayName"]).unwrap_or_else(|| id.clone()),
        description: text(&model["description"]),
        efforts: efforts::read(
            &model["supportedReasoningEfforts"],
            &model["defaultReasoningEffort"],
        ),
        options: service_tiers(model).into_iter().collect(),
        // Codex names the one to use instead.
        legacy: text(&model["upgrade"]).is_some(),
        ..ModelInfo::new(id)
    })
}

/// The speeds a model runs at, for a price. Older versions only name them.
fn service_tiers(model: &Value) -> Option<ModelOption> {
    let list = |key: &str| model[key].as_array().filter(|list| !list.is_empty());
    let mut choices = vec![EffortInfo {
        label: "Standard".to_owned(),
        ..EffortInfo::new(STANDARD_TIER)
    }];
    for tier in list("serviceTiers").or_else(|| list("additionalSpeedTiers"))? {
        let Some(id) = text(&tier["id"]).or_else(|| text(tier)) else {
            continue;
        };
        let known = EffortInfo::new(id);
        choices.push(EffortInfo {
            label: text(&tier["name"]).unwrap_or_else(|| known.label.clone()),
            description: text(&tier["description"]),
            ..known
        });
    }
    let own = text(&model["defaultServiceTier"]);
    let own = own.filter(|own| choices.iter().any(|tier| tier.id == *own));
    let default = own.unwrap_or_else(|| STANDARD_TIER.to_owned());
    for tier in &mut choices {
        tier.default = tier.id == default;
    }
    Some(ModelOption {
        id: SERVICE_TIER.to_owned(),
        label: "Service Tier".to_owned(),
        description: None,
        choices,
        default,
    })
}

/// Why Codex gave no answer about its account.
#[derive(Debug)]
pub struct AccountError {
    pub message: String,
    /// The request reached Codex, so it may have acted on it.
    pub sent: bool,
}

/// Asks the app server of Codex one thing about the account, in a process of its own. The
/// caller sets the time limit: dropping the future stops the process.
pub async fn codex_account(
    launch: &Launch,
    method: &str,
    params: Value,
) -> Result<Value, AccountError> {
    let unsent = |message: String| AccountError {
        message,
        sent: false,
    };
    let folder = tempfile::tempdir().map_err(|error| unsent(error.to_string()))?;
    let mut found = Probe::new(AgentStatus::Checking);
    let Some(mut talk) = Talk::start(launch, &["app-server"], folder.path(), false, &mut found)
    else {
        return Err(unsent("Codex could not be started.".into()));
    };
    let hello = json!({
        "clientInfo": { "name": "rustycrew", "title": "RustyCrew", "version": env!("CARGO_PKG_VERSION") },
        "capabilities": { "experimentalApi": true },
    });
    if talk.call("initialize", hello).await.is_err() {
        return Err(unsent("Codex refused the connection.".into()));
    }
    talk.peer.notify("initialized", Value::Null);
    let answer = talk.call(method, params).await;
    talk.process.kill();
    answer.map_err(|failed| match failed {
        // Also for an error of its own: its request may have gone through first.
        Failed::Refused(error) => AccountError {
            message: format!("Codex refused: {}", error.message),
            sent: true,
        },
        Failed::Ended(message) => AccountError {
            message,
            sent: true,
        },
    })
}

/// `codex_cli_rs/0.46.0 (Linux 6.1; x86_64) terminal` is the version after the slash.
fn codex_version(user_agent: &Value) -> Option<String> {
    let agent = user_agent.as_str()?.split_whitespace().next()?;
    let (_, version) = agent.rsplit_once('/')?;
    Some(version.to_owned()).filter(|version| !version.is_empty())
}

pub(crate) fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_commands_lose_the_internal_ones_and_the_slash() {
        let list = json!([
            { "name": "__internal" },
            { "name": "/review", "description": "Review", "argumentHint": "<pr>" },
            { "name": "compact" },
            { "description": "no name" },
        ]);
        let commands = claude_commands(&list);
        assert_eq!(commands.len(), 2);
        assert_eq!(commands[0].name, "review");
        assert_eq!(commands[0].argument_hint, "<pr>");
        assert_eq!(commands[1].description, "");
    }

    #[test]
    fn codex_versions_come_from_the_user_agent() {
        for (agent, expected) in [
            (
                json!("codex_cli_rs/0.46.0 (Linux 6.1; x86_64) xterm"),
                Some("0.46.0"),
            ),
            (json!("fake/0.0.0"), Some("0.0.0")),
            (json!("no-version"), None),
            (json!("trailing/"), None),
            (json!(""), None),
            (json!(7), None),
        ] {
            assert_eq!(codex_version(&agent).as_deref(), expected, "{agent}");
        }
    }

    #[test]
    fn codex_models_are_ordered_weakest_first_and_hidden_ones_skipped() {
        let model = json!({
            "model": "m", "displayName": "M",
            "supportedReasoningEfforts": [
                { "reasoningEffort": "xhigh" }, { "reasoningEffort": "low" }, "medium",
                { "reasoningEffort": "weird" }, { "reasoningEffort": "low" },
            ],
        });
        let info = codex_model(&model).unwrap();
        assert_eq!(
            efforts::ids(&info.efforts),
            ["low", "medium", "xhigh", "weird"]
        );
        assert!(!info.legacy);
        let old = |upgrade: Value| {
            let model = json!({ "model": "m", "upgrade": upgrade });
            codex_model(&model).unwrap().legacy
        };
        assert!(old(json!("n")) && !old(Value::Null) && !old(json!("")));
        assert!(codex_model(&json!({ "model": "m", "hidden": true })).is_none());
        assert!(codex_model(&json!({ "displayName": "no id" })).is_none());
        assert_eq!(
            codex_model(&json!({ "id": "only-id" })).unwrap().name,
            "only-id"
        );
    }

    #[test]
    fn codex_speeds_are_an_option_with_the_ordinary_one_first() {
        let option = |model: Value| codex_model(&model).unwrap().options.pop();
        assert_eq!(option(json!({ "id": "m", "serviceTiers": [] })), None);
        let named = option(json!({
            "id": "m", "defaultServiceTier": "fast",
            "serviceTiers": [{ "id": "fast", "name": "Fast", "description": "Costs more" }, { "name": "no id" }],
        }))
        .unwrap();
        assert_eq!(efforts::ids(&named.choices), ["default", "fast"]);
        assert_eq!(named.default, "fast");
        assert!(named.choices[1].default && !named.choices[0].default);
        let old =
            json!({ "id": "m", "additionalSpeedTiers": ["fast"], "defaultServiceTier": "gone" });
        let old = option(old).unwrap();
        assert_eq!(
            (old.default.as_str(), old.choices[1].label.as_str()),
            ("default", "Fast")
        );
    }

    #[test]
    fn a_missing_command_says_how_to_fix_it() {
        let status = unavailable(&AgentError::NotFound("opencode".into()));
        let AgentStatus::Missing { hint } = status else {
            panic!("{status:?}");
        };
        assert!(hint.starts_with("opencode is not installed"), "{hint}");
    }
}
