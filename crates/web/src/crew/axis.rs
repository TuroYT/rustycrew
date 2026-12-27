//! The hours along the time view. Pure.
//!
//! It ends at now. A stretch where nobody worked is drawn short whatever it lasted, so that a
//! night between two runs does not squash both.

use rustycrew_proto::Millis;

const MINUTE: Millis = 60_000;
const HOUR: Millis = 60 * MINUTE;
/// Between two marks.
const STEPS: [Millis; 12] = [
    MINUTE,
    2 * MINUTE,
    5 * MINUTE,
    10 * MINUTE,
    15 * MINUTE,
    30 * MINUTE,
    HOUR,
    2 * HOUR,
    3 * HOUR,
    6 * HOUR,
    12 * HOUR,
    24 * HOUR,
];
/// The share of the width kept after now for those that wait, in percent.
const LATER: f64 = 22.0;
/// A gap is shortened when it lasts longer than this share of the work.
const LONG: f64 = 0.15;
/// What it is then drawn as, and at most for all gaps together.
const SHORT: f64 = 0.06;
const ALL_SHORT: f64 = 0.3;
/// Least distance between the marks of two phases, in percent.
const APART: f64 = 9.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Piece {
    from: Millis,
    to: Millis,
    /// Percent of the whole width.
    left: f64,
    right: f64,
    /// Nobody worked, and it is drawn shorter than it was.
    is_gap: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Axis {
    pieces: Vec<Piece>,
    /// Where now is.
    pub end: f64,
}

/// A gap: where it starts and ends, in percent, and how long it was.
pub type Gap = (f64, f64, Millis);

/// The time to draw: it moves on by steps too small to see, and not each second for hours of
/// work.
pub fn steady(start: Millis, now: Millis) -> Millis {
    let small = now.saturating_sub(start) / 600;
    let steps = [MINUTE, 15_000, 5_000, 1_000];
    let step = steps
        .into_iter()
        .find(|step| *step <= small)
        .unwrap_or(1_000);
    now.div_euclid(step) * step
}

/// The stretches in which somebody worked, in order and apart from each other.
fn busy(spans: &[(Millis, Option<Millis>)], now: Millis) -> Vec<(Millis, Millis)> {
    let mut spans: Vec<(Millis, Millis)> = spans
        .iter()
        .map(|(from, to)| (*from, to.unwrap_or(now).max(*from)))
        .collect();
    spans.sort_unstable();
    let mut busy: Vec<(Millis, Millis)> = Vec::new();
    for (from, to) in spans {
        match busy.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => busy.push((from, to)),
        }
    }
    busy
}

impl Axis {
    /// `later` keeps room after now for those that did not begin.
    pub fn new(spans: &[(Millis, Option<Millis>)], now: Millis, later: bool) -> Self {
        // The clocks of the two machines may differ.
        let known = spans.iter().map(|(from, to)| to.unwrap_or(*from));
        let now = known.fold(now, Millis::max);
        let mut busy = busy(spans, now);
        let first = busy.first().map_or(now, |first| first.0);
        // At least a minute, or seconds would look like hours.
        if now - first < MINUTE {
            busy = vec![(now - MINUTE, now)];
        }
        let worked: Millis = busy.iter().map(|(from, to)| to - from).sum();
        let worked = worked.max(MINUTE) as f64;

        let ends = busy.iter().skip(1).map(|(from, _)| *from).chain([now]);
        let gaps: Vec<(Millis, Millis)> = busy.iter().map(|(_, to)| *to).zip(ends).collect();
        let is_long = |gap: &(Millis, Millis)| (gap.1 - gap.0) as f64 > worked * LONG;
        let long = gaps.iter().filter(|gap| is_long(gap)).count().max(1);
        let short = worked * SHORT.min(ALL_SHORT / long as f64);

        let mut weighed: Vec<(Millis, Millis, f64, bool)> = Vec::new();
        for ((from, to), gap) in busy.iter().zip(&gaps) {
            weighed.push((*from, *to, (to - from) as f64, false));
            let is_gap = is_long(gap);
            let weight = if is_gap {
                short
            } else {
                (gap.1 - gap.0) as f64
            };
            weighed.push((gap.0, gap.1, weight, is_gap));
        }
        let end = if later { 100.0 - LATER } else { 100.0 };
        let total: f64 = weighed.iter().map(|piece| piece.2).sum();
        let mut left = 0.0;
        let pieces = weighed
            .into_iter()
            .filter(|(from, to, ..)| to > from)
            .map(|(from, to, weight, is_gap)| {
                let right = left + weight / total * end;
                let piece = Piece {
                    from,
                    to,
                    left,
                    right,
                    is_gap,
                };
                left = right;
                piece
            })
            .collect();
        Self { pieces, end }
    }

    /// Where a moment is, in percent.
    pub fn at(&self, moment: Millis) -> f64 {
        let Some(piece) = self.pieces.iter().find(|piece| moment <= piece.to) else {
            return self.end;
        };
        let share = (moment - piece.from) as f64 / (piece.to - piece.from) as f64;
        piece.left + share.max(0.0) * (piece.right - piece.left)
    }

    pub fn gaps(&self) -> Vec<Gap> {
        let gaps = self.pieces.iter().filter(|piece| piece.is_gap);
        gaps.map(|gap| (gap.left, gap.right, gap.to - gap.from))
            .collect()
    }

    /// Room after now for the `at`th of `count` groups that wait. It tells an order, and no hour.
    pub fn later(&self, at: usize, count: usize) -> (f64, f64) {
        let share = (100.0 - self.end) / count.max(1) as f64;
        let left = self.end + share * at as f64;
        (left + share * 0.12, left + share * 0.94)
    }

    /// Round hours and where they are, at most `most` and `apart` percent from each other.
    /// `offset` is what the local time is ahead of UTC.
    pub fn marks(&self, offset: Millis, most: usize, apart: f64) -> Vec<(Millis, f64)> {
        let most = most.min((self.end / apart) as usize);
        STEPS
            .into_iter()
            .map(|step| self.every(step, offset, apart))
            .find(|marks| marks.len() <= most)
            .unwrap_or_default()
    }

    fn every(&self, step: Millis, offset: Millis, apart: f64) -> Vec<(Millis, f64)> {
        let mut marks: Vec<(Millis, f64)> = Vec::new();
        for piece in self.pieces.iter().filter(|piece| !piece.is_gap) {
            let first = (piece.from + offset + step - 1).div_euclid(step) * step - offset;
            let mut moment = first;
            while moment <= piece.to {
                let at = self.at(moment);
                let is_free = marks.last().is_none_or(|(_, last)| at - last >= apart);
                if is_free && self.end - at >= apart {
                    marks.push((moment, at));
                }
                moment += step;
            }
        }
        marks
    }
}

/// Names closer than [`APART`] are written as one: `Make, Review`.
pub fn joined(marks: Vec<(String, f64)>) -> Vec<(String, f64)> {
    let mut joined: Vec<(String, f64)> = Vec::new();
    for (name, at) in marks {
        match joined
            .last_mut()
            .filter(|(_, last)| (at - *last).abs() < APART)
        {
            Some((names, _)) => {
                names.push_str(", ");
                names.push_str(&name);
            }
            None => joined.push((name, at)),
        }
    }
    joined
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: Millis = 1_700_000_000_000 / HOUR * HOUR;

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn the_axis_goes_from_the_first_start_to_now() {
        let axis = Axis::new(&[(NOW - 40 * MINUTE, None)], NOW, false);
        assert!(near(axis.at(NOW - 40 * MINUTE), 0.0) && near(axis.at(NOW), 100.0));
        assert!(near(axis.at(NOW - 10 * MINUTE), 75.0));
        // Before the start, and after now.
        assert!(near(axis.at(0), 0.0) && near(axis.at(NOW + HOUR), 100.0));
        let axis = Axis::new(&[(NOW - 40 * MINUTE, None)], NOW, true);
        assert!(near(axis.at(NOW), 100.0 - LATER) && near(axis.end, 100.0 - LATER));
    }

    #[test]
    fn a_night_does_not_squash_the_work() {
        let spans = [
            (NOW - 10 * HOUR, Some(NOW - 10 * HOUR + 10 * MINUTE)),
            (NOW - 10 * MINUTE, None),
        ];
        let axis = Axis::new(&spans, NOW, false);
        let first = axis.at(NOW - 10 * HOUR + 10 * MINUTE);
        let second = 100.0 - axis.at(NOW - 10 * MINUTE);
        assert!(near(first, second) && first > 45.0, "{first} {second}");
        assert_eq!(axis.gaps().len(), 1);
        assert_eq!(axis.gaps()[0].2, 10 * HOUR - 20 * MINUTE);
        // A short rest stays what it was.
        let spans = [
            (NOW - 40 * MINUTE, Some(NOW - 21 * MINUTE)),
            (NOW - 20 * MINUTE, None),
        ];
        assert_eq!(Axis::new(&spans, NOW, false).gaps(), []);
    }

    #[test]
    fn many_gaps_leave_room_for_the_work() {
        let day = 24 * HOUR;
        let spans: Vec<_> = (0..30)
            .map(|n| (NOW - (n + 1) * day, Some(NOW - (n + 1) * day + HOUR)))
            .collect();
        let axis = Axis::new(&spans, NOW, false);
        let gaps: f64 = axis.gaps().iter().map(|(from, to, _)| to - from).sum();
        assert_eq!(axis.gaps().len(), 30);
        assert!(gaps < 25.0, "{gaps}");
        assert!(axis.marks(0, 5, APART).len() <= 5);
    }

    #[test]
    fn marks_are_round_local_hours_and_few() {
        for (minutes, most) in [(1, 5), (7, 5), (46, 5), (600, 5), (600, 3), (6000, 5)] {
            let axis = Axis::new(&[(NOW - minutes * MINUTE, None)], NOW, false);
            // Half an hour ahead, as in India.
            let marks = axis.marks(30 * MINUTE, most, APART);
            assert!(marks.len() <= most, "{minutes}");
            assert!(minutes < 5 || !marks.is_empty(), "{minutes}");
            for pair in marks.windows(2) {
                assert!(pair[1].1 - pair[0].1 >= APART);
            }
            if minutes == 600 {
                let is_round = |at: &(Millis, f64)| (at.0 + 30 * MINUTE) % HOUR == 0;
                assert!(marks.iter().all(is_round));
            }
        }
    }

    #[test]
    fn hours_do_not_run_into_each_other() {
        let axis = Axis::new(&[(NOW - 28 * MINUTE, None)], NOW, true);
        for apart in [5.0, 20.0, 38.0, 50.0, 100.0] {
            let marks = axis.marks(0, 5, apart);
            assert!(marks.windows(2).all(|pair| pair[1].1 - pair[0].1 >= apart));
            assert!(marks.iter().all(|(_, at)| axis.end - at >= apart));
        }
    }

    #[test]
    fn those_that_wait_have_their_turn_after_now() {
        let axis = Axis::new(&[(NOW - HOUR, None)], NOW, true);
        let (first, second) = (axis.later(0, 2), axis.later(1, 2));
        assert!(first.0 > axis.end && first.1 < second.0 && second.1 < 100.0);
        assert!(axis.later(0, 0).1 < 100.0);
    }

    #[test]
    fn phases_that_began_together_share_a_mark() {
        let marks = [("a", 0.0), ("b", 3.0), ("c", 40.0)];
        let marks = marks.map(|(name, at)| (name.to_owned(), at)).to_vec();
        let expected = [("a, b".to_owned(), 0.0), ("c".to_owned(), 40.0)];
        assert_eq!(joined(marks), expected);
        assert_eq!(joined(Vec::new()), []);
    }

    #[test]
    fn nothing_and_seconds_have_an_axis_too() {
        for spans in [&[][..], &[(NOW, None)], &[(NOW - 5_000, None)]] {
            let axis = Axis::new(spans, NOW, false);
            assert!(near(axis.at(NOW), 100.0) && near(axis.at(NOW - MINUTE), 0.0));
        }
        // The other machine is ahead.
        let axis = Axis::new(&[(NOW, Some(NOW + 2 * MINUTE))], NOW, false);
        assert!(near(axis.at(NOW + 2 * MINUTE), 100.0));
    }

    #[test]
    fn the_time_drawn_moves_less_often_for_long_work() {
        assert_eq!(steady(NOW, NOW + 1_999), NOW + 1_000);
        let long = steady(NOW - 10 * HOUR, NOW + 59_000);
        assert_eq!(long, steady(NOW - 10 * HOUR, NOW + 30_000));
    }
}
