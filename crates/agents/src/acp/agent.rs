//! What an agent says about itself when the connection opens.

use crate::text::{cut, plain};
use serde_json::Value;

/// The only version of the protocol RustyCrew speaks.
pub(super) const PROTOCOL_VERSION: u64 = 1;
/// Error code of "sign in first".
pub(super) const AUTH_REQUIRED: i64 = -32000;
pub(super) const RESOURCE_NOT_FOUND: i64 = -32002;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Agent {
    pub name: String,
    pub version: Option<String>,
    /// Can reopen a session and replay its history first.
    pub load: bool,
    /// Can reopen a session silently.
    pub resume: bool,
    pub close: bool,
    pub image: bool,
    pub http: bool,
    pub sign_in: Vec<SignIn>,
}

/// One way to sign in, as the agent describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SignIn {
    pub name: String,
    pub description: String,
}

impl Agent {
    /// Reads the answer to `initialize`. `fallback` names the agent when it does not.
    pub fn parse(result: &Value, fallback: &str) -> Result<Self, String> {
        let version = result["protocolVersion"].as_u64();
        if version != Some(PROTOCOL_VERSION) {
            let said = version.map_or("no version".to_owned(), |version| {
                format!("version {version}")
            });
            return Err(format!(
                "{fallback} answered with {said} of the Agent Client Protocol, and RustyCrew speaks version {PROTOCOL_VERSION}"
            ));
        }
        let info = &result["agentInfo"];
        let text = |value: &Value| {
            value
                .as_str()
                .map(|text| cut(&plain(text), 80).trim().to_owned())
                .filter(|text| !text.is_empty())
        };
        let capabilities = &result["agentCapabilities"];
        let sessions = &capabilities["sessionCapabilities"];
        Ok(Self {
            name: text(&info["title"])
                .or_else(|| text(&info["name"]))
                .unwrap_or_else(|| fallback.to_owned()),
            version: text(&info["version"]),
            load: capabilities["loadSession"].as_bool().unwrap_or(false),
            resume: !sessions["resume"].is_null(),
            close: !sessions["close"].is_null(),
            image: capabilities["promptCapabilities"]["image"]
                .as_bool()
                .unwrap_or(false),
            http: capabilities["mcpCapabilities"]["http"]
                .as_bool()
                .unwrap_or(false),
            sign_in: result["authMethods"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|method| {
                    Some(SignIn {
                        name: text(&method["name"]).or_else(|| text(&method["id"]))?,
                        description: text(&method["description"]).unwrap_or_default(),
                    })
                })
                .collect(),
        })
    }

    /// What to tell a user who is told to sign in: the agent's own words, then how.
    pub fn sign_in_hint(&self, message: &str) -> String {
        let message = cut(&plain(message), 300)
            .trim()
            .trim_end_matches('.')
            .to_owned();
        let reason = if message.is_empty() {
            format!("{} needs you to sign in", self.name)
        } else {
            message
        };
        let ways: Vec<String> = self
            .sign_in
            .iter()
            .map(|way| match way.description.as_str() {
                "" => way.name.clone(),
                description => format!("{} ({description})", way.name),
            })
            .collect();
        if ways.is_empty() {
            return format!(
                "{reason}. Sign in to {} in a terminal on the machine that runs RustyCrew, then try again.",
                self.name
            );
        }
        format!(
            "{reason}. To sign in, open a terminal on the machine that runs RustyCrew and use one of: {}. Then try again.",
            ways.join("; ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn opencode() -> Value {
        json!({
            "protocolVersion": 1,
            "agentCapabilities": {
                "loadSession": true,
                "mcpCapabilities": { "http": true, "sse": false },
                "promptCapabilities": { "embeddedContext": true, "image": true },
                "sessionCapabilities": { "close": {}, "fork": {}, "resume": {} },
            },
            "authMethods": [{ "description": "Run `opencode auth login` in the terminal", "name": "Login with opencode", "id": "opencode-login" }],
            "agentInfo": { "name": "OpenCode", "version": "2.6.7" },
        })
    }

    #[test]
    fn reads_what_opencode_says() {
        let agent = Agent::parse(&opencode(), "opencode").unwrap();
        assert_eq!(agent.name, "OpenCode");
        assert_eq!(agent.version.as_deref(), Some("2.6.7"));
        assert!(agent.load && agent.resume && agent.close && agent.image && agent.http);
        assert_eq!(agent.sign_in.len(), 1);
    }

    #[test]
    fn a_bare_answer_means_no_capabilities() {
        let agent = Agent::parse(&json!({ "protocolVersion": 1 }), "tool").unwrap();
        assert_eq!(agent.name, "tool");
        assert_eq!(
            agent,
            Agent {
                name: "tool".to_owned(),
                ..Agent::default()
            }
        );
    }

    #[test]
    fn other_versions_are_refused_with_both_numbers() {
        for answer in [
            json!({}),
            json!({ "protocolVersion": 2 }),
            json!({ "protocolVersion": "1" }),
        ] {
            let error = Agent::parse(&answer, "tool").unwrap_err();
            assert!(
                error.contains("tool") && error.contains("version 1"),
                "{error}"
            );
        }
    }

    #[test]
    fn titles_win_and_odd_text_is_cleaned() {
        let answer = json!({
            "protocolVersion": 1,
            "agentInfo": { "name": "gemini-cli", "title": "Gemini \u{1b}[1mCLI\u{1b}[0m", "version": "" },
            "authMethods": [{ "id": "only-id" }, { "name": "" }, 3],
        });
        let agent = Agent::parse(&answer, "gemini").unwrap();
        assert_eq!(agent.name, "Gemini CLI");
        assert_eq!(agent.version, None);
        assert_eq!(agent.sign_in.len(), 1);
        assert_eq!(agent.sign_in[0].name, "only-id");
    }

    #[test]
    fn the_hint_names_the_ways_to_sign_in() {
        let agent = Agent::parse(&opencode(), "opencode").unwrap();
        let hint = agent.sign_in_hint("No credentials found.");
        assert_eq!(
            hint,
            "No credentials found. To sign in, open a terminal on the machine that runs RustyCrew and use one of: Login with opencode (Run `opencode auth login` in the terminal). Then try again."
        );
        let bare = Agent {
            name: "Tool".to_owned(),
            ..Agent::default()
        };
        assert_eq!(
            bare.sign_in_hint(""),
            "Tool needs you to sign in. Sign in to Tool in a terminal on the machine that runs RustyCrew, then try again."
        );
    }

    #[test]
    fn long_messages_are_cut_between_characters() {
        let hint = Agent::default().sign_in_hint(&"é".repeat(400));
        assert!(hint.starts_with(&"é".repeat(300)));
        assert!(!hint.starts_with(&"é".repeat(301)));
    }
}
