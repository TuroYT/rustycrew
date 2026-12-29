//! The microphone of the browser, as parts of sound. Nothing of it exists while nobody
//! dictates.

use js_sys::{ArrayBuffer, Object, Reflect, Uint8Array};
use rustycrew_i18n::t;
use wasm_bindgen::{JsCast, JsValue, closure::Closure};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    AudioContext, AudioWorkletNode, MediaStream, MediaStreamAudioSourceNode,
    MediaStreamConstraints, MediaStreamTrack, MessageEvent,
};

const WORKLET: &str = "/dictation-worklet.js";

/// Why there is no sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The page may not ask: browsers only give the microphone over HTTPS or on this machine.
    Insecure,
    /// The person, the browser or the system said no.
    Refused,
    Missing,
    /// Another program holds it.
    Busy,
    Other(String),
}

impl Failure {
    pub fn words(&self) -> String {
        match self {
            Self::Insecure => t!(
                "Browsers only give the microphone to a page on HTTPS or on this \
                computer. Open RustyCrew through https or localhost to dictate.",
                "Les navigateurs ne donnent le micro qu’à une page en HTTPS ou sur cet \
                ordinateur. Ouvrez RustyCrew en https ou via localhost pour dicter."
            )
            .into(),
            Self::Refused => t!(
                "The microphone was refused. Allow it for this page in the settings \
                of the browser or of the system, then try again.",
                "Le micro a été refusé. Autorisez-le pour cette page dans les réglages \
                du navigateur ou du système, puis réessayez."
            )
            .into(),
            Self::Missing => t!("No microphone was found.", "Aucun micro trouvé.").into(),
            Self::Busy => t!(
                "The microphone cannot be used. Another program may hold it.",
                "Le micro est inutilisable. Un autre programme l’occupe peut-être."
            )
            .into(),
            Self::Other(why) => t!(
                format!("The microphone cannot be used: {why}"),
                format!("Le micro est inutilisable : {why}")
            ),
        }
    }

    /// From the name of a `DOMException`.
    fn named(name: &str, message: String) -> Self {
        match name {
            "NotAllowedError" | "SecurityError" => Self::Refused,
            "NotFoundError" | "OverconstrainedError" => Self::Missing,
            "NotReadableError" | "AbortError" => Self::Busy,
            _ => Self::Other(message),
        }
    }

    fn of(error: &JsValue) -> Self {
        let read = |key: &str| {
            Reflect::get(error, &key.into())
                .ok()
                .and_then(|value| value.as_string())
                .unwrap_or_default()
        };
        Self::named(&read("name"), read("message"))
    }
}

/// What the microphone says.
pub enum Part {
    /// 16 bit samples at the rate of dictation, and how loud they are from 0 to 1.
    Sound(Vec<u8>, f32),
    /// Everything was given, as [`Capture::finish`] asked.
    Done,
    /// The microphone went away.
    Lost,
}

type OnMessage = Closure<dyn FnMut(MessageEvent)>;

/// A microphone that is on. Dropping it turns it off.
pub struct Capture {
    context: AudioContext,
    stream: Option<MediaStream>,
    source: Option<MediaStreamAudioSourceNode>,
    node: Option<AudioWorkletNode>,
    listeners: Option<(OnMessage, Closure<dyn FnMut()>)>,
}

impl Capture {
    /// Call it while the click is handled: a browser may keep a later context silent.
    pub fn new() -> Result<Self, Failure> {
        let window = web_sys::window().ok_or(Failure::Missing)?;
        let secure = Reflect::get(&window, &"isSecureContext".into())
            .ok()
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
        if !secure {
            return Err(Failure::Insecure);
        }
        let context = AudioContext::new().map_err(|error| Failure::of(&error))?;
        let _ = context.resume();
        Ok(Self {
            context,
            stream: None,
            source: None,
            node: None,
            listeners: None,
        })
    }

    /// Asks for the microphone. The person may take any time to answer.
    pub async fn open(&mut self) -> Result<(), Failure> {
        let window = web_sys::window().ok_or(Failure::Missing)?;
        let devices = window.navigator().media_devices();
        let devices = devices.map_err(|error| Failure::of(&error))?;
        let constraints = MediaStreamConstraints::new();
        let audio = Object::new();
        for name in ["echoCancellation", "noiseSuppression", "autoGainControl"] {
            let _ = Reflect::set(&audio, &name.into(), &JsValue::TRUE);
        }
        constraints.set_audio(&audio);
        let asked = devices.get_user_media_with_constraints(&constraints);
        let asked = asked.map_err(|error| Failure::of(&error))?;
        let stream = JsFuture::from(asked)
            .await
            .map_err(|error| Failure::of(&error))?;
        self.stream = Some(stream.unchecked_into());
        let worklet = self.context.audio_worklet();
        let adding = worklet.and_then(|worklet| worklet.add_module(WORKLET));
        JsFuture::from(adding.map_err(|error| Failure::of(&error))?)
            .await
            .map_err(|error| Failure::of(&error))?;
        Ok(())
    }

    /// Starts to hand over the sound. After [`Capture::open`].
    pub fn start(&mut self, on_part: impl Fn(Part) + Clone + 'static) -> Result<(), Failure> {
        let failed = |error: JsValue| Failure::of(&error);
        let stream = self.stream.as_ref().ok_or(Failure::Missing)?;
        let source = self.context.create_media_stream_source(stream);
        let source = source.map_err(failed)?;
        let node = AudioWorkletNode::new(&self.context, "dictation").map_err(failed)?;
        let heard = on_part.clone();
        let message = OnMessage::new(move |event: MessageEvent| heard(part(&event.data())));
        let port = node.port().map_err(failed)?;
        port.set_onmessage(Some(message.as_ref().unchecked_ref()));
        let lost = Closure::<dyn FnMut()>::new(move || on_part(Part::Lost));
        for track in stream.get_audio_tracks().iter() {
            let track: MediaStreamTrack = track.unchecked_into();
            track.set_onended(Some(lost.as_ref().unchecked_ref()));
        }
        source.connect_with_audio_node(&node).map_err(failed)?;
        // It gives no sound out, and only runs while something is behind it.
        let speakers = self.context.destination();
        node.connect_with_audio_node(&speakers).map_err(failed)?;
        let _ = self.context.resume();
        self.source = Some(source);
        self.node = Some(node);
        self.listeners = Some((message, lost));
        Ok(())
    }

    /// Turns the microphone off and asks for the sound that is not handed over yet. False when
    /// there is none to wait for.
    pub fn finish(&self) -> bool {
        self.turn_off();
        let port = self.node.as_ref().and_then(|node| node.port().ok());
        port.is_some_and(|port| port.post_message(&JsValue::TRUE).is_ok())
    }

    /// Lets go of the microphone itself, so that the browser stops saying that it listens.
    fn turn_off(&self) {
        let Some(stream) = &self.stream else {
            return;
        };
        for track in stream.get_tracks().iter() {
            let track: MediaStreamTrack = track.unchecked_into();
            track.set_onended(None);
            track.stop();
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.turn_off();
        if let Some(port) = self.node.as_ref().and_then(|node| node.port().ok()) {
            port.set_onmessage(None);
        }
        if let Some(source) = &self.source {
            let _ = source.disconnect();
        }
        if let Some(node) = &self.node {
            let _ = node.disconnect();
        }
        let _ = self.context.close();
        // A closure must not be freed while it runs, and this may be what one of them asked.
        if let Some(listeners) = self.listeners.take() {
            wasm_bindgen_futures::spawn_local(async move { drop(listeners) });
        }
    }
}

fn part(data: &JsValue) -> Part {
    let read = |key: &str| Reflect::get(data, &key.into()).ok();
    let sound = read("sound").and_then(|sound| sound.dyn_into::<ArrayBuffer>().ok());
    match sound {
        Some(sound) => {
            let level = read("level").and_then(|level| level.as_f64());
            let bytes = Uint8Array::new(&sound).to_vec();
            Part::Sound(bytes, level.unwrap_or_default() as f32)
        }
        None => Part::Done,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_browser_says_becomes_words_for_the_person() {
        let of = |name: &str| Failure::named(name, "Why.".into());
        assert_eq!(of("NotAllowedError"), Failure::Refused);
        assert_eq!(of("NotFoundError"), Failure::Missing);
        assert_eq!(of("NotReadableError"), Failure::Busy);
        assert_eq!(of("TypeError"), Failure::Other("Why.".into()));
        assert_eq!(of("").words(), "The microphone cannot be used: Why.");
    }
}
