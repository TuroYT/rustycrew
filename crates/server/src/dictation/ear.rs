//! Cuts what is said at its pauses.
//!
//! A piece ends in a silence, so that no word is cut in two, and each piece is written on its
//! own. Silence alone is never a piece: models invent words for it, and it costs money.

use rustycrew_proto::DICTATION_RATE;

const RATE: usize = DICTATION_RATE as usize;
/// 20 ms, what one loudness is measured over.
const FRAME: usize = RATE / 50;
/// Speech has at least this much sound above the noise.
const LEAST_VOICE: usize = 5 * FRAME;
/// Shorter pieces are written badly, so a pause does not end them.
const LEAST_PIECE: usize = 2 * RATE;
const PAUSE: usize = RATE * 7 / 10;
/// From here on a shorter pause is enough.
const LONG_PIECE: usize = 18 * RATE;
const SHORT_PAUSE: usize = RATE / 5;
/// Models write what they were given after about 30 seconds even in the middle of a word.
const MOST_PIECE: usize = 28 * RATE;
/// Kept before the first word, whose start can be quieter than the noise.
const LEAD: usize = RATE / 2;

/// The loudness of a quiet room, and the loudest noise that is still taken for one.
const FLOOR: (f32, f32) = (40.0, 1_200.0);
/// How much louder than the noise a voice is.
const ABOVE: f32 = 3.0;
/// Per frame, so that a noise that begins is known after some seconds.
const RISE: f32 = 1.004;

pub(super) struct Ear {
    piece: Vec<i16>,
    /// How much of `piece` was measured.
    measured: usize,
    /// Samples of this piece above the noise.
    voice: usize,
    /// Samples since the last sound above the noise, over the pieces.
    quiet: usize,
    floor: f32,
}

impl Default for Ear {
    fn default() -> Self {
        Self {
            piece: Vec::new(),
            measured: 0,
            voice: 0,
            quiet: 0,
            floor: 100.0,
        }
    }
}

impl Ear {
    /// Takes sound and gives the piece that it ends. Call it with short parts: one call ends
    /// one piece at most.
    pub fn hear(&mut self, sound: &[i16]) -> Option<Vec<i16>> {
        self.piece.extend_from_slice(sound);
        while self.piece.len() - self.measured >= FRAME {
            let frame = &self.piece[self.measured..self.measured + FRAME];
            let level = loudness(frame);
            self.measured += FRAME;
            if level > self.floor * ABOVE {
                self.voice += FRAME;
                self.quiet = 0;
            } else {
                self.quiet += FRAME;
            }
            self.floor = (self.floor * RISE).min(level.max(FLOOR.0)).min(FLOOR.1);
        }
        if !self.is_speech() {
            self.forget_silence();
            return None;
        }
        let length = self.piece.len();
        let pause = if length >= LONG_PIECE {
            SHORT_PAUSE
        } else {
            PAUSE
        };
        let ends = length >= LEAST_PIECE && self.quiet >= pause;
        (ends || length >= MOST_PIECE).then(|| self.take())
    }

    /// The piece that nothing ended yet, if anybody spoke in it.
    pub fn finish(&mut self) -> Option<Vec<i16>> {
        let speech = self.is_speech();
        let piece = self.take();
        speech.then_some(piece)
    }

    pub fn is_speech(&self) -> bool {
        self.voice >= LEAST_VOICE
    }

    /// Samples since somebody spoke.
    pub fn quiet(&self) -> usize {
        self.quiet
    }

    /// What was heard since the last piece.
    pub fn unfinished(&self) -> &[i16] {
        &self.piece
    }

    fn take(&mut self) -> Vec<i16> {
        self.measured = 0;
        self.voice = 0;
        std::mem::take(&mut self.piece)
    }

    fn forget_silence(&mut self) {
        // A sound just now may be the start of a word.
        let extra = self.piece.len().saturating_sub(LEAD);
        if extra > 0 && self.quiet >= LEAD {
            self.piece.drain(..extra);
            self.measured -= extra.min(self.measured);
            self.voice = 0;
        }
    }
}

/// The root mean square.
fn loudness(frame: &[i16]) -> f32 {
    let sum: f32 = frame.iter().map(|sample| f32::from(*sample).powi(2)).sum();
    (sum / frame.len().max(1) as f32).sqrt()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A tone, or silence for a loudness of 0.
    pub fn sound(millis: usize, loudness: f32) -> Vec<i16> {
        (0..RATE * millis / 1000)
            .map(|at| ((at as f32 * 0.35).sin() * loudness * 1.414) as i16)
            .collect()
    }

    /// Like [`sound`], with the gap that people leave between words every second.
    fn talk(millis: usize) -> Vec<i16> {
        let mut talk = sound(millis, 2000.0);
        for second in talk.chunks_mut(RATE) {
            let from = second.len().min(RATE / 2);
            let to = second.len().min(from + 2 * FRAME);
            second[from..to].fill(0);
        }
        talk
    }

    const NONE: [usize; 0] = [];

    /// The lengths in ms of the pieces, heard 100 ms at a time.
    fn pieces(ear: &mut Ear, parts: &[(usize, f32)]) -> Vec<usize> {
        let all: Vec<i16> = parts
            .iter()
            .flat_map(|(ms, loud)| match *loud {
                2000.0 => talk(*ms),
                loud => sound(*ms, loud),
            })
            .collect();
        all.chunks(RATE / 10)
            .filter_map(|part| ear.hear(part))
            .map(|piece| piece.len() * 1000 / RATE)
            .collect()
    }

    #[test]
    fn a_pause_ends_a_piece() {
        let mut ear = Ear::default();
        assert_eq!(pieces(&mut ear, &[(3000, 2000.0), (600, 0.0)]), NONE);
        assert_eq!(pieces(&mut ear, &[(100, 0.0)]), [3700]);
        assert!(ear.finish().is_none());
    }

    #[test]
    fn a_short_word_waits_for_more() {
        let mut ear = Ear::default();
        assert_eq!(pieces(&mut ear, &[(500, 2000.0), (1400, 0.0)]), NONE);
        assert_eq!(pieces(&mut ear, &[(100, 0.0)]), [2000]);
        let mut ear = Ear::default();
        assert_eq!(pieces(&mut ear, &[(500, 2000.0)]), NONE);
        assert_eq!(ear.finish().unwrap().len(), RATE / 2);
    }

    #[test]
    fn silence_is_never_a_piece_and_takes_no_memory() {
        let mut ear = Ear::default();
        assert_eq!(pieces(&mut ear, &[(60_000, 0.0)]), NONE);
        assert!(ear.unfinished().len() <= LEAD + RATE / 10);
        assert_eq!(ear.quiet(), 60 * RATE);
        assert!(ear.finish().is_none());
        assert!(Ear::default().finish().is_none());
        // A click is not speech either.
        let mut ear = Ear::default();
        assert_eq!(pieces(&mut ear, &[(40, 9000.0), (3000, 0.0)]), NONE);
        assert!(ear.finish().is_none());
    }

    #[test]
    fn the_start_of_the_first_word_is_kept() {
        let mut ear = Ear::default();
        pieces(&mut ear, &[(5000, 0.0), (1000, 2000.0)]);
        let piece = ear.finish().unwrap();
        assert!((1400..=1600).contains(&(piece.len() * 1000 / RATE)));
    }

    #[test]
    fn somebody_who_never_stops_is_cut_before_the_model_does_it() {
        let mut ear = Ear::default();
        let breath = [(17_900, 2000.0), (200, 0.0), (28_000, 2000.0)];
        assert_eq!(pieces(&mut ear, &breath), [18_100, 28_000]);
    }

    #[test]
    fn a_noisy_room_is_learnt() {
        let mut ear = Ear::default();
        pieces(&mut ear, &[(12_000, 300.0)]);
        ear.finish();
        let heard = pieces(
            &mut ear,
            &[(3000, 3000.0), (800, 300.0), (3000, 3000.0), (800, 300.0)],
        );
        assert_eq!(heard.len(), 2, "{heard:?}");
    }

    #[test]
    fn parts_of_any_size_give_the_same_quiet() {
        for size in [1, 7, FRAME - 1, FRAME, FRAME + 1] {
            let mut ear = Ear::default();
            for part in sound(400, 0.0).chunks(size) {
                assert!(ear.hear(part).is_none());
            }
            assert_eq!(ear.quiet(), RATE * 4 / 10, "{size}");
        }
        assert!(Ear::default().hear(&[]).is_none());
    }
}
