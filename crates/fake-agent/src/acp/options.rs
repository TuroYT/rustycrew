//! What the fake agent lets the client choose: a model, a reasoning effort and a mode.
//!
//! Modern clients read them as config options, older ones as `models` and `modes`.

use serde_json::{Value, json};

pub const MODELS: [(&str, &str); 2] = [("large", "Fake Large"), ("small", "Fake Small")];
pub const EFFORTS: [&str; 4] = ["low", "medium", "high", "default"];
pub const MODES: [(&str, &str); 2] = [("build", "Build"), ("plan", "Plan")];

const MODE_URL: &str = "https://agentclientprotocol.com/protocol/session-modes#";

/// The values in force.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choices {
    pub model: String,
    pub effort: String,
    pub mode: String,
    /// Modes are named by URL on the wire, as GitHub Copilot does.
    pub url_modes: bool,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            model: "large".to_owned(),
            effort: "default".to_owned(),
            mode: "build".to_owned(),
            url_modes: false,
        }
    }
}

impl Choices {
    /// Only the large model reasons: changing the model changes the options.
    pub fn has_effort(&self) -> bool {
        self.model == "large"
    }

    /// Everything a config-option client sees, in the shape of the specification.
    pub fn config_options(&self) -> Value {
        let model = |(id, name): (&str, &str)| json!({ "value": id, "name": name, "description": format!("The {id} model") });
        let efforts: Vec<Value> = EFFORTS
            .iter()
            .map(|effort| json!({ "value": effort, "name": capitalized(effort) }))
            .collect();
        let modes: Vec<Value> = MODES
            .iter()
            .map(|(id, name)| json!({ "value": self.mode_id(id), "name": name }))
            .collect();
        let mut options = vec![json!({
            "id": "model", "name": "Model", "category": "model", "type": "select",
            "currentValue": self.model,
            // One flat entry and one group: both shapes are allowed.
            "options": [model(MODELS[0]), { "group": "cheap", "name": "Cheap", "options": [model(MODELS[1])] }],
        })];
        if self.has_effort() {
            options.push(json!({
                "id": "effort", "name": "Effort", "category": "thought_level", "type": "select",
                "currentValue": self.effort, "options": efforts,
            }));
        }
        options.push(json!({
            "id": "mode", "name": "Session Mode", "category": "mode", "type": "select",
            "currentValue": self.mode_id(&self.mode), "options": modes,
        }));
        // Options of other types are not for the client to understand.
        options.push(json!({
            "id": "verbose", "name": "Verbose", "type": "boolean", "currentValue": false,
        }));
        options.into()
    }

    pub fn legacy_models(&self) -> Value {
        let available: Vec<Value> = MODELS
            .iter()
            .map(|(id, name)| json!({ "modelId": id, "name": name }))
            .collect();
        json!({ "currentModelId": self.model, "availableModels": available })
    }

    pub fn legacy_modes(&self) -> Value {
        let available: Vec<Value> = MODES
            .iter()
            .map(|(id, name)| json!({ "id": id, "name": name }))
            .collect();
        json!({ "currentModeId": self.mode, "availableModes": available })
    }

    fn mode_id(&self, mode: &str) -> String {
        if !self.url_modes {
            return mode.to_owned();
        }
        let name = if mode == "build" { "agent" } else { mode };
        format!("{MODE_URL}{name}")
    }

    /// Sets one option by its id. Errors are what an agent would say.
    pub fn set(&mut self, id: &str, value: &Value) -> Result<(), String> {
        let text = value.as_str().unwrap_or_default();
        match id {
            "model" if MODELS.iter().any(|(model, _)| *model == text) => {
                self.model = text.to_owned();
                Ok(())
            }
            "effort" if self.has_effort() && EFFORTS.contains(&text) => {
                self.effort = text.to_owned();
                Ok(())
            }
            "mode" => match MODES.iter().find(|(mode, _)| self.mode_id(mode) == text) {
                Some((mode, _)) => {
                    self.mode = (*mode).to_owned();
                    Ok(())
                }
                None => Err(format!("{text:?} is not a value of {id}")),
            },
            "model" | "effort" => Err(format!("{text:?} is not a value of {id}")),
            _ => Err(format!("there is no option {id}")),
        }
    }
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_model_has_no_effort() {
        let mut choices = Choices::default();
        assert_eq!(choices.config_options().as_array().unwrap().len(), 4);
        choices.set("effort", &json!("high")).unwrap();
        choices.set("model", &json!("small")).unwrap();
        assert_eq!(choices.config_options().as_array().unwrap().len(), 3);
        assert!(choices.set("effort", &json!("low")).is_err());
    }

    #[test]
    fn unknown_values_are_refused() {
        let mut choices = Choices::default();
        assert!(choices.set("model", &json!("huge")).is_err());
        assert!(choices.set("model", &json!(3)).is_err());
        assert!(choices.set("nothing", &json!("x")).is_err());
        assert_eq!(choices, Choices::default());
    }
}
