//! Whole dictations against [`super::fake`].

use super::{ear::tests::sound, fake::FakeOpenRouter, *};
use crate::api::harness::{World, device};
use base64::engine::general_purpose::STANDARD;
use rustycrew_proto::rpc::*;
use std::time::Duration;
use tokio::{sync::mpsc, task::JoinHandle, time::timeout};

const RATE: usize = DICTATION_RATE as usize;
const WAIT: Duration = Duration::from_secs(20);
const LOUD: f32 = 2000.0;

fn patience() -> Patience {
    Patience {
        live: Duration::from_secs(5),
        last_words: Duration::from_secs(5),
        sound: Duration::from_secs(5),
        socket: Duration::from_secs(5),
        again: Duration::from_millis(10),
        silence: 60 * RATE,
        whole: 600 * RATE,
    }
}

/// One dictation that runs on its own, without a server around it.
struct Talk {
    fake: FakeOpenRouter,
    input: mpsc::Sender<Input>,
    events: mpsc::UnboundedReceiver<DictationEvent>,
    run: JoinHandle<Option<String>>,
}

impl Talk {
    async fn new(key: &str) -> Self {
        Self::with(key, DictationSettings::default(), patience()).await
    }

    async fn with(key: &str, models: DictationSettings, patience: Patience) -> Self {
        let fake = FakeOpenRouter::start().await.unwrap();
        let base = format!("http://127.0.0.1:{}", fake.port);
        let openrouter = OpenRouter::new(&base, Key::parse(key).unwrap()).unwrap();
        let (input, sound) = mpsc::channel(WAITING);
        let (say, events) = mpsc::unbounded_channel();
        let say = move |event| {
            let _ = say.send(event);
        };
        let session = Session::new(openrouter, models, patience, say);
        let run = tokio::spawn(session.run(sound));
        Self {
            fake,
            input,
            events,
            run,
        }
    }

    /// Speaks or is silent, 100 ms at a time.
    async fn say(&self, millis: usize, loudness: f32) {
        for part in sound(millis, loudness).chunks(RATE / 10) {
            let _ = self.input.send(Input::Sound(part.to_vec())).await;
        }
    }

    async fn next(&mut self) -> DictationEvent {
        let event = timeout(WAIT, self.events.recv()).await;
        event.expect("an event").expect("it still runs")
    }

    async fn until(&mut self, wanted: impl Fn(&DictationEvent) -> bool) -> DictationEvent {
        loop {
            let event = self.next().await;
            if wanted(&event) {
                return event;
            }
        }
    }

    /// Stops and returns the final words that had not been taken yet, and the problem.
    async fn stop(self) -> (Vec<String>, Option<String>, FakeOpenRouter) {
        let _ = self.input.send(Input::Stop).await;
        self.end().await
    }

    async fn end(mut self) -> (Vec<String>, Option<String>, FakeOpenRouter) {
        let problem = timeout(WAIT, self.run).await.expect("it ends").unwrap();
        let mut written = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            if let DictationEvent::Written { text } = event {
                written.push(text);
            }
        }
        (written, problem, self.fake)
    }
}

fn is_live(event: &DictationEvent) -> bool {
    matches!(event, DictationEvent::Listening { live: true, .. })
}

fn reason_of_pieces(event: DictationEvent) -> String {
    match event {
        DictationEvent::Listening {
            live: false,
            reason: Some(reason),
        } => reason,
        other => panic!("{other:?}"),
    }
}

fn is_without_live(event: &DictationEvent) -> bool {
    matches!(event, DictationEvent::Listening { live: false, .. })
}

async fn until_closed(fake: &FakeOpenRouter) {
    timeout(WAIT, async {
        while fake.seen().open > 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the live session is closed, so that it is not paid for");
}

#[tokio::test]
async fn the_live_model_writes_while_the_person_speaks() {
    let mut talk = Talk::new("good").await;
    talk.say(3000, LOUD).await;
    talk.until(is_live).await;
    talk.until(|event| matches!(event, DictationEvent::Heard { text } if text == "hearing"))
        .await;
    talk.say(1000, 0.0).await;
    let first = talk
        .until(|event| matches!(event, DictationEvent::Written { .. }))
        .await;
    assert_eq!(
        first,
        DictationEvent::Written {
            text: "live 1.".into()
        }
    );
    talk.say(1000, LOUD).await;
    let (written, problem, fake) = talk.stop().await;
    assert_eq!((written, problem), (vec!["live 2.".to_owned()], None));
    until_closed(&fake).await;
    let seen = fake.seen();
    assert!(seen.pieces.is_empty());
    assert!(seen.heard >= 5 * RATE, "{}", seen.heard);
}

#[tokio::test]
async fn nothing_is_called_before_the_first_sound() {
    let talk = Talk::new("good").await;
    let (written, problem, fake) = talk.stop().await;
    assert_eq!((written, problem), (Vec::new(), None));
    assert!(fake.seen().paths.is_empty());
}

#[tokio::test]
async fn silence_costs_no_piece() {
    let talk = Talk::new("no-live").await;
    talk.say(3000, 0.0).await;
    let (written, problem, fake) = talk.stop().await;
    assert_eq!((written, problem), (Vec::new(), None));
    assert!(fake.seen().pieces.is_empty());
}

#[tokio::test]
async fn without_a_live_model_the_pieces_are_written_in_order() {
    let mut talk = Talk::new("no-live").await;
    talk.say(3000, LOUD).await;
    let reason = reason_of_pieces(talk.until(is_without_live).await);
    assert_eq!(reason, "The live model does not answer.");
    talk.say(1000, 0.0).await;
    talk.say(3000, LOUD).await;
    let (written, problem, fake) = talk.stop().await;
    assert_eq!(written, ["piece 1.", "piece 2."]);
    assert_eq!(problem, None);
    let seen = fake.seen();
    assert_eq!(seen.pieces[0]["model"], "elevenlabs/scribe-v3");
    assert_eq!(seen.pieces[0]["input_audio"]["format"], "wav");
    assert!(seen.pieces[0].get("language").is_none());
}

#[tokio::test]
async fn an_empty_live_model_never_opens_one_and_the_language_is_sent() {
    let models = DictationSettings {
        live: String::new(),
        language: "fr".into(),
        ..DictationSettings::default()
    };
    let mut talk = Talk::with("good", models, patience()).await;
    assert_eq!(
        talk.next().await,
        DictationEvent::Listening {
            live: false,
            reason: None
        }
    );
    talk.say(1000, LOUD).await;
    let (written, _, fake) = talk.stop().await;
    assert_eq!(written, ["piece 1."]);
    assert_eq!(fake.seen().pieces[0]["language"], "fr");
    assert!(
        !fake
            .seen()
            .paths
            .iter()
            .any(|path| path.contains("realtime"))
    );
}

#[tokio::test]
async fn a_live_model_of_another_protocol_is_not_tried() {
    let models = DictationSettings {
        live: "other/voice".into(),
        ..DictationSettings::default()
    };
    let mut talk = Talk::with("good", models, patience()).await;
    let reason = reason_of_pieces(talk.until(is_without_live).await);
    assert!(reason.contains("cannot use"), "{reason}");
    talk.say(1000, LOUD).await;
    assert_eq!(talk.stop().await.0, ["piece 1."]);
}

#[tokio::test]
async fn no_word_is_lost_when_the_live_model_goes_away() {
    let mut talk = Talk::new("dies").await;
    talk.say(3000, LOUD).await;
    talk.until(is_live).await;
    talk.say(1000, 0.0).await;
    let reason = reason_of_pieces(talk.until(is_without_live).await);
    assert_eq!(reason, "The live model stopped answering.");
    talk.say(2000, LOUD).await;
    let (written, problem, _) = talk.stop().await;
    assert_eq!(written, ["piece 1.", "piece 2."]);
    assert_eq!(problem, None);
}

#[tokio::test]
async fn a_live_model_that_never_gets_ready_is_given_up() {
    let patience = Patience {
        live: Duration::from_millis(300),
        ..patience()
    };
    let mut talk = Talk::with("mute-live", DictationSettings::default(), patience).await;
    talk.say(1000, LOUD).await;
    reason_of_pieces(talk.until(is_without_live).await);
    let (written, problem, fake) = talk.stop().await;
    assert_eq!((written, problem), (vec!["piece 1.".to_owned()], None));
    until_closed(&fake).await;
}

#[tokio::test]
async fn a_wrong_key_ends_it_with_words_for_the_person() {
    let talk = Talk::new("wrong").await;
    talk.say(1000, LOUD).await;
    let (written, problem, _) = talk.end().await;
    assert!(written.is_empty());
    assert!(problem.unwrap().contains("does not accept the key"));
}

#[tokio::test]
async fn an_account_without_credit_is_told_so() {
    let mut talk = Talk::new("no-credit").await;
    talk.say(1000, LOUD).await;
    let reason = reason_of_pieces(talk.until(is_without_live).await);
    assert!(reason.contains("more credit"), "{reason}");
    let (written, problem, _) = talk.stop().await;
    assert!(written.is_empty());
    assert!(problem.unwrap().contains("no credit left"));
}

#[tokio::test]
async fn one_refusal_as_too_many_is_tried_again() {
    let models = DictationSettings {
        live: String::new(),
        ..DictationSettings::default()
    };
    let talk = Talk::with("busy-once", models, patience()).await;
    talk.say(1000, LOUD).await;
    let (written, problem, fake) = talk.stop().await;
    assert_eq!((written, problem), (vec!["piece 2.".to_owned()], None));
    assert_eq!(fake.seen().pieces.len(), 2);
}

#[tokio::test]
async fn a_very_long_dictation_ends_by_itself_and_keeps_its_words() {
    let patience = Patience {
        whole: 2 * RATE,
        ..patience()
    };
    let talk = Talk::with("good", DictationSettings::default(), patience).await;
    talk.say(2500, LOUD).await;
    let (written, problem, fake) = talk.end().await;
    assert_eq!(written, ["live 1."]);
    assert!(problem.unwrap().contains("minutes"));
    until_closed(&fake).await;
}

#[tokio::test]
async fn a_long_silence_ends_it() {
    let patience = Patience {
        silence: RATE,
        ..patience()
    };
    let talk = Talk::with("good", DictationSettings::default(), patience).await;
    talk.say(1500, 0.0).await;
    let (written, problem, fake) = talk.end().await;
    assert!(written.is_empty());
    assert!(problem.unwrap().contains("Nothing was heard"));
    until_closed(&fake).await;
}

#[tokio::test]
async fn a_client_that_sends_no_more_sound_is_given_up() {
    let patience = Patience {
        sound: Duration::from_millis(500),
        ..patience()
    };
    let talk = Talk::with("good", DictationSettings::default(), patience).await;
    talk.say(1000, LOUD).await;
    let (written, problem, fake) = talk.end().await;
    assert_eq!(written, ["live 1."]);
    assert!(problem.unwrap().contains("No sound arrived"));
    until_closed(&fake).await;
}

#[tokio::test]
async fn cancelling_closes_at_once_and_writes_nothing() {
    let mut talk = Talk::new("good").await;
    talk.say(1000, LOUD).await;
    talk.until(is_live).await;
    drop(std::mem::replace(&mut talk.input, mpsc::channel(1).0));
    let (written, problem, fake) = talk.end().await;
    assert_eq!((written, problem), (Vec::new(), None));
    until_closed(&fake).await;
}

/// A server whose OpenRouter is a fake one.
async fn served() -> (World, FakeOpenRouter) {
    let fake = FakeOpenRouter::start().await.unwrap();
    let base = format!("http://127.0.0.1:{}", fake.port);
    let world = World::configured(Default::default(), |config| config.openrouter = base).await;
    (world, fake)
}

async fn save_key_of(world: &World, key: &str) {
    let key = key.into();
    world.call(DictationKeySave { key }).await.unwrap();
}

/// The events sent to a client until its dictation ends.
async fn ended(frames: &mut mpsc::Receiver<ServerFrame>) -> Option<String> {
    timeout(WAIT, async {
        loop {
            let frame = frames.recv().await.expect("still connected");
            if let ServerFrame::Dictation {
                event: DictationEvent::Ended { problem },
                ..
            } = frame
            {
                return problem;
            }
        }
    })
    .await
    .expect("it ends")
}

fn chunk(samples: &[i16]) -> String {
    let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    STANDARD.encode(bytes)
}

#[tokio::test]
async fn without_a_key_nothing_starts_and_nothing_is_called() {
    let (world, fake) = served().await;
    let (client, _frames) = world.app.hub.connect();
    let device = device(Access::Full);
    let id: DictationId = "d1".into();
    let refused = world
        .call_from(client, &device, DictationStart { id })
        .await;
    assert!(refused.unwrap_err().message.contains("needs a key"));
    let refused = world.call(DictationModelsList {}).await;
    assert!(refused.unwrap_err().message.contains("needs a key"));
    assert!(fake.seen().paths.is_empty());
}

#[tokio::test]
async fn the_key_is_kept_and_never_given_back() {
    let (world, fake) = served().await;
    let (_, mut frames) = world.app.hub.connect();
    let refused = world.call(DictationKeySave { key: "a b".into() }).await;
    assert!(refused.is_err());
    assert!(!world.app.dictation.has_key());
    save_key_of(&world, "  very-secret-word\n").await;
    assert!(world.app.dictation.has_key());
    assert!(Dictation::load(&world.app.config).has_key());
    let settings = world.app.store.settings().await.unwrap();
    assert!(
        !serde_json::to_string(&settings)
            .unwrap()
            .contains("very-secret")
    );
    let frame = timeout(WAIT, frames.recv()).await.unwrap().unwrap();
    let frame = serde_json::to_string(&frame).unwrap();
    assert!(
        frame.contains("dictation_key") && !frame.contains("very-secret"),
        "{frame}"
    );
    // Saving it calls nothing.
    assert!(fake.seen().paths.is_empty());
    let models = world.call(DictationModelsList {}).await.unwrap();
    let ids: Vec<&str> = models.live.iter().map(|model| model.id.as_str()).collect();
    assert_eq!(
        ids,
        ["elevenlabs/scribe-v2-realtime", "elevenlabs/scribe-v3-live"]
    );
    assert_eq!(models.pieces.len(), 2);
    save_key_of(&world, "").await;
    assert!(!world.app.dictation.has_key());
    assert!(!crate::config::openrouter_key(&world.app.config.home).exists());
}

#[tokio::test]
async fn one_dictation_runs_at_a_time() {
    let (world, _fake) = served().await;
    save_key_of(&world, "good").await;
    let (first, mut first_frames) = world.app.hub.connect();
    let (second, mut second_frames) = world.app.hub.connect();
    let device = device(Access::Full);
    let start = |client, id: &str| {
        let id = id.into();
        world.call_from(client, &device, DictationStart { id })
    };
    start(first, "a").await.unwrap();
    let refused = start(second, "a").await.unwrap_err();
    assert!(
        refused.message.contains("is dictating"),
        "{}",
        refused.message
    );
    let refused = start(first, "b").await.unwrap_err();
    assert!(refused.message.contains("still being written"));
    // Another client can neither feed it, stop it nor cancel it.
    let data = chunk(&sound(100, LOUD));
    let audio = |client, id: &str| {
        let (id, data) = (id.into(), data.clone());
        world.call_from(client, &device, DictationAudio { id, data })
    };
    assert!(audio(second, "a").await.is_err());
    let id: DictationId = "a".into();
    let stop = DictationStop { id: id.clone() };
    assert!(
        world
            .call_from(second, &device, stop.clone())
            .await
            .is_err()
    );
    let cancel = DictationCancel { id };
    world.call_from(second, &device, cancel).await.unwrap();
    audio(first, "a").await.unwrap();
    world.call_from(first, &device, stop).await.unwrap();
    assert_eq!(ended(&mut first_frames).await, None);
    assert!(audio(first, "a").await.is_err());
    // There is room again, and the client that left takes it with it.
    start(second, "c").await.unwrap();
    world.app.dictation.detach_all(second);
    assert_eq!(ended(&mut second_frames).await, None);
    start(first, "d").await.unwrap();
}

#[tokio::test]
async fn what_is_not_sound_is_refused() {
    let (world, _fake) = served().await;
    save_key_of(&world, "good").await;
    let (client, _frames) = world.app.hub.connect();
    let device = device(Access::Full);
    for id in ["", &"x".repeat(65)] {
        let id = id.into();
        let refused = world
            .call_from(client, &device, DictationStart { id })
            .await;
        assert!(refused.is_err());
    }
    let id: DictationId = "a".into();
    let start = DictationStart { id: id.clone() };
    world.call_from(client, &device, start).await.unwrap();
    let dictation = &world.app.dictation;
    let most = vec![0; MAX_DICTATION_CHUNK_BYTES];
    dictation
        .audio(client, &id, &STANDARD.encode(&most))
        .unwrap();
    dictation.audio(client, &id, "").unwrap();
    let too_much = STANDARD.encode(vec![0; MAX_DICTATION_CHUNK_BYTES + 3]);
    for bad in [too_much.as_str(), "%%%", &STANDARD.encode([1, 2, 3])] {
        assert!(dictation.audio(client, &id, bad).is_err());
    }
}

#[tokio::test]
async fn a_client_that_is_gone_starts_nothing_and_only_full_access_dictates() {
    let (world, fake) = served().await;
    save_key_of(&world, "good").await;
    let (client, _) = world.app.hub.connect();
    world.app.hub.disconnect(client);
    let id: DictationId = "a".into();
    let device = device(Access::Full);
    let start = DictationStart { id: id.clone() };
    assert!(
        world
            .call_from(client, &device, start.clone())
            .await
            .is_err()
    );
    // What refuses read-only devices, before the call reaches any of this.
    let data = String::new();
    for call in [
        DictationKeySave { key: data.clone() }.into_call(),
        DictationModelsList {}.into_call(),
        start.into_call(),
        DictationAudio {
            id: id.clone(),
            data,
        }
        .into_call(),
        DictationStop { id: id.clone() }.into_call(),
        DictationCancel { id }.into_call(),
    ] {
        assert!(call.needs_full_access(), "{}", call.name());
    }
    assert!(fake.seen().paths.is_empty());
}
