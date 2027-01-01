use serde::{Deserialize, Serialize};
use std::fmt;

/// Longest secret a user can hand over, in bytes. A private key or a service account file fits.
pub const MAX_SECRET_BYTES: usize = 64 * 1024;

/// A password or a key on its way from the user to a private file of the server. `Debug` never
/// shows it, so that a call that is logged does not give it away.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SecretText(String);

impl SecretText {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The secret itself. Never for a log, a row or an error.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretText(hidden)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rpc::{Rpc, SecretKeep};
    use crate::{RequestAnswer, RequestBody};

    #[test]
    fn a_secret_travels_but_is_never_printed() {
        let value = SecretText::new("hunter2");
        let answer = RequestAnswer::Secret { value };
        let text = serde_json::to_string(&answer).unwrap();
        assert_eq!(text, r#"{"type":"secret","value":"hunter2"}"#);
        assert_eq!(
            serde_json::from_str::<RequestAnswer>(&text).unwrap(),
            answer
        );
        assert!(!format!("{answer:?}").contains("hunter2"));
        let call = SecretKeep {
            thread_id: None,
            value: SecretText::new("hunter2"),
        };
        let call = call.into_call();
        assert!(call.needs_full_access() && call.check().is_ok());
        assert!(!format!("{call:?}").contains("hunter2"));
    }

    #[test]
    fn what_is_asked_says_nothing_of_the_answer() {
        let body = RequestBody::Secret {
            name: "STRIPE_KEY".into(),
            reason: "To list the plans".into(),
        };
        let text = serde_json::to_string(&body).unwrap();
        assert_eq!(
            text,
            r#"{"type":"secret","name":"STRIPE_KEY","reason":"To list the plans"}"#
        );
    }
}
