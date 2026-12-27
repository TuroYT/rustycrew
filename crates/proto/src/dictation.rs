//! Speaking a message instead of typing it.
//!
//! A client records, and sends the sound through [`DictationAudio`](crate::rpc::DictationAudio)
//! as signed 16-bit little-endian samples at [`DICTATION_RATE`], one channel. The server has it
//! written by a model of OpenRouter and answers with [`DictationEvent`]s, to that client only.

use serde::{Deserialize, Serialize};

/// Samples per second.
pub const DICTATION_RATE: u32 = 16_000;
/// Longest dictation. The words said until then are kept.
pub const MAX_DICTATION_SECONDS: u32 = 15 * 60;
/// Most sound in one call.
pub const MAX_DICTATION_CHUNK_BYTES: usize = 64 * 1024;
/// Where OpenRouter makes keys.
pub const OPENROUTER_KEYS_PAGE: &str = "https://openrouter.ai/settings/keys";

/// The models that write what is said. The key of OpenRouter is not here: clients only learn
/// whether there is one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DictationSettings {
    /// Writes while the person speaks. Empty never uses one.
    pub live: String,
    /// Writes each piece after a pause, when there is no live model or it does not answer.
    pub pieces: String,
    /// Two or three letters such as `fr`. Empty lets the model find out.
    pub language: String,
}

impl Default for DictationSettings {
    fn default() -> Self {
        Self {
            live: "elevenlabs/scribe-v3-live".into(),
            pieces: "elevenlabs/scribe-v3".into(),
            language: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DictationEvent {
    /// How the words will come from now on. `reason` says why a live model is not used although
    /// the settings name one.
    Listening { live: bool, reason: Option<String> },
    /// What the model understands of the end so far. Replaces the last one.
    Heard { text: String },
    /// The final words of what was [`Self::Heard`], which they replace. More follow them.
    Written { text: String },
    /// Nothing comes after it. `problem` is for the person, when it did not end as they asked.
    Ended { problem: Option<String> },
    /// From a newer peer. Cannot be sent.
    #[serde(other, skip_serializing)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictationModel {
    pub id: String,
    pub name: String,
}

/// What OpenRouter offers now.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DictationModels {
    /// Those whose protocol this server speaks.
    pub live: Vec<DictationModel>,
    pub pieces: Vec<DictationModel>,
}
