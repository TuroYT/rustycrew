//! What is said to a live model of ElevenLabs, and what it answers.
//!
//! OpenRouter passes these messages on unchanged. They are described at
//! <https://elevenlabs.io/docs/api-reference/speech-to-text/v-1-speech-to-text-realtime>.

use base64::{Engine, engine::general_purpose::STANDARD};
use rustycrew_proto::DICTATION_RATE;
use serde::Deserialize;
use serde_json::json;
use url::form_urlencoded::Serializer;

/// The models that speak this protocol. Their names are all that tells them apart from the
/// other live ones: OpenRouter names the protocols of the others, and does not document this name.
pub(super) fn speaks(model: &str) -> bool {
    model.starts_with("elevenlabs/scribe-")
}

pub(super) fn path(model: &str, language: &str) -> String {
    let mut query = Serializer::new(String::new());
    query.append_pair("model", model);
    query.append_pair("audio_format", &format!("pcm_{DICTATION_RATE}"));
    query.append_pair("commit_strategy", "manual");
    if !language.is_empty() {
        query.append_pair("language_code", language);
    }
    format!("/api/alpha/realtime?{}", query.finish())
}

/// `commit` asks for the final words of all sound since the last one.
pub(super) fn sound(sound: &[i16], commit: bool) -> String {
    let bytes: Vec<u8> = sound
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    json!({
        "message_type": "input_audio_chunk",
        "audio_base_64": STANDARD.encode(bytes),
        "commit": commit,
        "sample_rate": DICTATION_RATE,
    })
    .to_string()
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Said {
    Started,
    Heard(String),
    Written(String),
    /// The session is of no use any more.
    Failed(String),
    /// Something that changes nothing here.
    Other,
}

pub(super) fn read(message: &str) -> Said {
    #[derive(Deserialize)]
    struct Message {
        message_type: String,
        #[serde(default)]
        text: String,
        error: Option<serde_json::Value>,
    }
    let Ok(message) = serde_json::from_str::<Message>(message) else {
        return Said::Other;
    };
    match message.message_type.as_str() {
        "session_started" => Said::Started,
        "partial_transcript" => Said::Heard(message.text),
        "committed_transcript" => Said::Written(message.text),
        // Every error of the protocol has its own type and this field.
        kind => match message.error {
            None => Said::Other,
            Some(error) => {
                let words = error
                    .as_str()
                    .map_or_else(|| error.to_string(), str::to_owned);
                Said::Failed(format!("{kind}: {words}"))
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_names_the_sound() {
        assert_eq!(
            path("elevenlabs/scribe-v3-live", ""),
            "/api/alpha/realtime?model=elevenlabs%2Fscribe-v3-live&audio_format=pcm_16000&commit_strategy=manual"
        );
        assert!(path("elevenlabs/scribe-v3-live", "fr").ends_with("&language_code=fr"));
        assert!(!path("a&token=1", "").contains("&token"));
    }

    #[test]
    fn sound_is_little_endian() {
        let message: serde_json::Value = serde_json::from_str(&sound(&[1, -2], true)).unwrap();
        assert_eq!(
            message["audio_base_64"],
            STANDARD.encode([1, 0, 0xfe, 0xff])
        );
        assert_eq!(message["commit"], true);
        assert_eq!(message["sample_rate"], 16_000);
    }

    /// Messages as the reference of ElevenLabs shows them.
    #[test]
    fn answers_are_read_and_unknown_ones_are_skipped() {
        let started =
            r#"{"message_type":"session_started","session_id":"s","config":{"sample_rate":16000}}"#;
        assert_eq!(read(started), Said::Started);
        let heard = r#"{"message_type":"partial_transcript","text":"Où est"}"#;
        assert_eq!(read(heard), Said::Heard("Où est".into()));
        let written = r#"{"message_type":"committed_transcript","text":"Où est-il ?"}"#;
        assert_eq!(read(written), Said::Written("Où est-il ?".into()));
        for kind in ["quota_exceeded", "commit_throttled", "later_error"] {
            let error = format!(r#"{{"message_type":"{kind}","error":"No."}}"#);
            assert_eq!(read(&error), Said::Failed(format!("{kind}: No.")));
        }
        for other in [
            "",
            "[]",
            "{}",
            r#"{"message_type":"later"}"#,
            r#"{"message_type":"committed_transcript_with_timestamps","text":"twice"}"#,
        ] {
            assert_eq!(read(other), Said::Other, "{other}");
        }
    }
}
