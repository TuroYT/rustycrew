//! Reading the arguments of a tool call.
//!
//! Agents are not always exact. Some send the whole `arguments` as a JSON string, some
//! send a number, a flag or a nested object as a string, and some fill an optional
//! field with an empty string. All of that is accepted. A value that cannot mean what the
//! field asks for is refused with a message that names the field.

use super::ToolError;
use serde_json::{Map, Value};

pub struct Args(Map<String, Value>);

impl Args {
    /// `arguments` of a call: an object, a string holding one, or nothing.
    pub fn parse(value: Option<&Value>) -> Result<Self, ToolError> {
        match value {
            None | Some(Value::Null) => Ok(Self(Map::new())),
            Some(Value::Object(map)) => Ok(Self(map.clone())),
            Some(Value::String(text)) if text.trim().is_empty() => Ok(Self(Map::new())),
            Some(Value::String(text)) => match serde_json::from_str::<Value>(text) {
                Ok(Value::Object(map)) => Ok(Self(map)),
                _ => Err(ToolError::new(
                    "The arguments are not valid. Send them as a JSON object.",
                )),
            },
            Some(_) => Err(ToolError::new(
                "The arguments are not valid. Send them as a JSON object.",
            )),
        }
    }

    pub fn from_map(map: Map<String, Value>) -> Self {
        Self(map)
    }

    fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name).filter(|value| !value.is_null())
    }

    /// Text, trimmed. An empty string counts as absent.
    pub fn text(&self, name: &str) -> Result<Option<String>, ToolError> {
        match self.get(name) {
            None => Ok(None),
            Some(Value::String(text)) => {
                let text = text.trim();
                Ok((!text.is_empty()).then(|| text.to_owned()))
            }
            Some(_) => Err(wrong(name, "text")),
        }
    }

    /// Text as it was written, with its spaces, also when it is empty.
    pub fn exact_text(&self, name: &str) -> Result<Option<String>, ToolError> {
        match self.get(name) {
            None => Ok(None),
            Some(Value::String(text)) => Ok(Some(text.clone())),
            Some(Value::Number(number)) => Ok(Some(number.to_string())),
            Some(_) => Err(wrong(name, "text")),
        }
    }

    pub fn number(&self, name: &str) -> Result<Option<f64>, ToolError> {
        let number = match self.get(name) {
            None => return Ok(None),
            Some(Value::String(text)) if text.trim().is_empty() => return Ok(None),
            Some(Value::Number(number)) => number.as_f64(),
            Some(Value::String(text)) => text.trim().parse().ok(),
            Some(_) => None,
        };
        let number = number.filter(|number: &f64| number.is_finite());
        number.map(Some).ok_or_else(|| wrong(name, "number"))
    }

    pub fn required_text(&self, name: &str) -> Result<String, ToolError> {
        self.text(name)?
            .ok_or_else(|| ToolError::new(format!("“{name}” is required.")))
    }

    /// The first of these names that is set: `task` and `prompt` mean the same.
    pub fn required_text_of(&self, names: &[&str]) -> Result<String, ToolError> {
        for name in names {
            if let Some(text) = self.text(name)? {
                return Ok(text);
            }
        }
        Err(ToolError::new(format!("“{}” is required.", names[0])))
    }

    pub fn uint(&self, name: &str) -> Result<Option<u64>, ToolError> {
        match self.get(name) {
            None => Ok(None),
            Some(Value::Number(number)) => number
                .as_u64()
                .or_else(|| {
                    // `30.0` is a whole number to a person.
                    number
                        .as_f64()
                        .filter(|float| float.fract() == 0.0 && *float >= 0.0)
                        .map(|float| float as u64)
                })
                .map(Some)
                .ok_or_else(|| wrong(name, "whole number of zero or more")),
            Some(Value::String(text)) if text.trim().is_empty() => Ok(None),
            Some(Value::String(text)) => text
                .trim()
                .parse()
                .map(Some)
                .map_err(|_| wrong(name, "whole number of zero or more")),
            Some(_) => Err(wrong(name, "whole number of zero or more")),
        }
    }

    pub fn int(&self, name: &str) -> Result<Option<i64>, ToolError> {
        match self.get(name) {
            None => Ok(None),
            Some(Value::Number(number)) => number
                .as_i64()
                .map(Some)
                .ok_or_else(|| wrong(name, "whole number")),
            Some(Value::String(text)) if text.trim().is_empty() => Ok(None),
            Some(Value::String(text)) => text
                .trim()
                .parse()
                .map(Some)
                .map_err(|_| wrong(name, "whole number")),
            Some(_) => Err(wrong(name, "whole number")),
        }
    }

    pub fn flag(&self, name: &str) -> Result<Option<bool>, ToolError> {
        match self.get(name) {
            None => Ok(None),
            Some(Value::Bool(flag)) => Ok(Some(*flag)),
            Some(Value::String(text)) => match text.trim().to_lowercase().as_str() {
                "" => Ok(None),
                "true" | "yes" | "1" => Ok(Some(true)),
                "false" | "no" | "0" => Ok(Some(false)),
                _ => Err(wrong(name, "true or false")),
            },
            Some(Value::Number(number)) => match number.as_u64() {
                Some(0) => Ok(Some(false)),
                Some(1) => Ok(Some(true)),
                _ => Err(wrong(name, "true or false")),
            },
            Some(_) => Err(wrong(name, "true or false")),
        }
    }

    /// An object, or a string holding one.
    pub fn object(&self, name: &str) -> Result<Option<Map<String, Value>>, ToolError> {
        match self.get(name) {
            None => Ok(None),
            Some(Value::Object(map)) => Ok(Some(map.clone())),
            Some(Value::String(text)) if text.trim().is_empty() => Ok(None),
            Some(Value::String(text)) => match serde_json::from_str(text) {
                Ok(Value::Object(map)) => Ok(Some(map)),
                _ => Err(wrong(name, "JSON object")),
            },
            Some(_) => Err(wrong(name, "JSON object")),
        }
    }

    /// A list of whole numbers, as an array, a string holding one, or `1,2,3`.
    pub fn numbers(&self, name: &str) -> Result<Option<Vec<i64>>, ToolError> {
        let list = match self.get(name) {
            None => return Ok(None),
            Some(Value::Array(list)) => list.clone(),
            Some(Value::String(text)) if text.trim().is_empty() => return Ok(None),
            Some(Value::String(text)) => match serde_json::from_str::<Value>(text) {
                Ok(Value::Array(list)) => list,
                _ => text
                    .split(',')
                    .map(|part| Value::String(part.trim().to_owned()))
                    .collect(),
            },
            Some(_) => return Err(wrong(name, "list of whole numbers")),
        };
        list.iter()
            .map(|item| match item {
                Value::Number(number) => number.as_i64(),
                Value::String(text) => text.trim().parse().ok(),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
            .map(Some)
            .ok_or_else(|| wrong(name, "list of whole numbers"))
    }
}

fn wrong(name: &str, expected: &str) -> ToolError {
    ToolError::new(format!("“{name}” must be a {expected}."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn args(value: Value) -> Args {
        Args::parse(Some(&value)).unwrap()
    }

    #[test]
    fn the_whole_argument_object_may_be_a_string() {
        let sent = json!(r#"{"task":"do it","wait":"true"}"#);
        let parsed = Args::parse(Some(&sent)).unwrap();
        assert_eq!(parsed.text("task").unwrap().as_deref(), Some("do it"));
        assert_eq!(parsed.flag("wait").unwrap(), Some(true));
        assert!(Args::parse(None).unwrap().text("x").unwrap().is_none());
        assert!(
            Args::parse(Some(&json!(null)))
                .unwrap()
                .text("x")
                .unwrap()
                .is_none()
        );
        assert!(
            Args::parse(Some(&json!("")))
                .unwrap()
                .text("x")
                .unwrap()
                .is_none()
        );
        for bad in [json!("[1]"), json!("not json"), json!(3), json!([1])] {
            assert!(Args::parse(Some(&bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn numbers_and_flags_may_come_as_text() {
        let a = args(
            json!({"n": "30", "m": 30.0, "k": " 7 ", "f": "False", "g": 1, "neg": -1, "x": "abc"}),
        );
        assert_eq!(a.uint("n").unwrap(), Some(30));
        assert_eq!(a.uint("m").unwrap(), Some(30));
        assert_eq!(a.uint("k").unwrap(), Some(7));
        assert_eq!(a.uint("absent").unwrap(), None);
        assert_eq!(a.flag("f").unwrap(), Some(false));
        assert_eq!(a.flag("g").unwrap(), Some(true));
        assert!(a.uint("neg").is_err());
        assert!(a.uint("x").is_err());
        assert!(a.flag("x").is_err());
        assert_eq!(a.int("neg").unwrap(), Some(-1));
        let message = a.uint("x").unwrap_err().0;
        assert!(message.contains("“x”"), "{message}");
    }

    #[test]
    fn text_to_type_keeps_its_spaces_and_places_may_have_fractions() {
        let a = args(json!({"t": " a ", "e": "", "n": 42, "x": "1.5", "y": -2, "bad": "NaN"}));
        assert_eq!(a.exact_text("t").unwrap().as_deref(), Some(" a "));
        assert_eq!(a.exact_text("e").unwrap().as_deref(), Some(""));
        assert_eq!(a.exact_text("n").unwrap().as_deref(), Some("42"));
        assert_eq!(a.exact_text("absent").unwrap(), None);
        assert_eq!(a.number("x").unwrap(), Some(1.5));
        assert_eq!(a.number("y").unwrap(), Some(-2.0));
        assert_eq!(a.number("e").unwrap(), None);
        assert!(a.number("bad").is_err());
    }

    #[test]
    fn empty_strings_and_nulls_are_absent() {
        let a = args(json!({"a": "", "b": "   ", "c": null, "d": "x"}));
        for name in ["a", "b", "c", "absent"] {
            assert_eq!(a.text(name).unwrap(), None, "{name}");
            assert_eq!(a.uint(name).unwrap(), None, "{name}");
            assert_eq!(a.flag(name).unwrap(), None, "{name}");
            assert!(a.object(name).unwrap().is_none(), "{name}");
        }
        assert!(a.required_text("a").is_err());
        assert_eq!(a.required_text("d").unwrap(), "x");
        assert!(args(json!({"t": 5})).text("t").is_err());
    }

    #[test]
    fn objects_and_lists_may_be_strings() {
        let a = args(json!({
            "o": r#"{"type":"every","minutes":5}"#,
            "p": {"type":"once"},
            "l": "[0, 4]",
            "m": "1, 2,3",
            "q": [1, "2"],
            "bad": "{",
        }));
        assert_eq!(a.object("o").unwrap().unwrap()["minutes"], 5);
        assert_eq!(a.object("p").unwrap().unwrap()["type"], "once");
        assert_eq!(a.numbers("l").unwrap(), Some(vec![0, 4]));
        assert_eq!(a.numbers("m").unwrap(), Some(vec![1, 2, 3]));
        assert_eq!(a.numbers("q").unwrap(), Some(vec![1, 2]));
        assert!(a.object("bad").is_err());
        assert!(a.numbers("bad").is_err());
        assert!(args(json!({"l": [1, "x"]})).numbers("l").is_err());
    }

    #[test]
    fn the_first_of_several_names_wins() {
        let a = args(json!({"prompt": "p"}));
        assert_eq!(a.required_text_of(&["task", "prompt"]).unwrap(), "p");
        let error = a.required_text_of(&["task", "other"]).unwrap_err();
        assert!(error.0.contains("“task”"));
    }
}
