//! Where tabs go while some of them are dragged along the strip.

/// A tab before the drag: its left edge and its width, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub left: f64,
    pub width: f64,
}

impl Slot {
    fn middle(self) -> f64 {
        self.left + self.width / 2.0
    }
}

/// Neighbours dragged together over the slots of the strip.
#[derive(Clone, Debug, PartialEq)]
pub struct Move {
    pub slots: Vec<Slot>,
    /// The first and the last one dragged.
    pub moved: (usize, usize),
    /// The one under the pointer.
    pub held: usize,
    /// How far the pointer went.
    pub distance: f64,
}

impl Move {
    /// Follows the pointer, without leaving the strip.
    pub fn go(&mut self, distance: f64) {
        let edge = |at: usize| self.slots.get(at);
        let (first, last) = self.moved;
        let ends = (edge(0), edge(first), edge(last), self.slots.last());
        if let (Some(start), Some(first), Some(last), Some(end)) = ends {
            let least = start.left - first.left;
            let most = end.left + end.width - last.left - last.width;
            self.distance = distance.clamp(least, most.max(least));
        }
    }

    /// The slot under the middle of the tab held.
    fn over(&self) -> usize {
        let at = self.slots.get(self.held).map_or(0.0, |slot| slot.middle()) + self.distance;
        let gap = |slot: &Slot| (slot.middle() - at).abs();
        let slots = self.slots.iter().enumerate();
        let nearest = slots.min_by(|(_, a), (_, b)| gap(a).total_cmp(&gap(b)));
        nearest.map_or(self.held, |(index, _)| index)
    }

    /// Space between two tabs.
    fn gap(&self) -> f64 {
        match self.slots.as_slice() {
            [first, second, ..] => second.left - first.left - first.width,
            _ => 0.0,
        }
    }

    /// How far a tab is from its place now.
    pub fn offset(&self, index: usize) -> f64 {
        let (first, last) = self.moved;
        if (first..=last).contains(&index) {
            return self.distance;
        }
        let width = match (self.slots.get(first), self.slots.get(last)) {
            (Some(first), Some(last)) => last.left + last.width - first.left + self.gap(),
            _ => return 0.0,
        };
        let over = self.over();
        if index > last && index <= over {
            -width
        } else if index < first && index >= over {
            width
        } else {
            0.0
        }
    }

    /// Before which tab they land: `Some(None)` is the end, `None` is where they were.
    pub fn target(&self) -> Option<Option<usize>> {
        let over = self.over();
        let (first, last) = self.moved;
        if over > last {
            Some(Some(over + 1).filter(|&next| next < self.slots.len()))
        } else if over < first {
            Some(Some(over))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tabs of 100 pixels with 4 between them.
    fn moved(count: usize, moved: (usize, usize), held: usize, distance: f64) -> Move {
        let slot = |at: usize| Slot {
            left: at as f64 * 104.0,
            width: 100.0,
        };
        Move {
            slots: (0..count).map(slot).collect(),
            moved,
            held,
            distance,
        }
    }

    #[test]
    fn a_tab_lands_where_its_middle_is() {
        let target = |distance| moved(4, (1, 1), 1, distance).target();
        assert_eq!(target(0.0), None);
        assert_eq!(target(51.0), None);
        assert_eq!(target(53.0), Some(Some(3)));
        assert_eq!(target(900.0), Some(None));
        assert_eq!(target(-53.0), Some(Some(0)));
        assert_eq!(target(-900.0), Some(Some(0)));
        assert_eq!(moved(1, (0, 0), 0, 500.0).target(), None);
    }

    #[test]
    fn tabs_stay_in_the_strip() {
        let mut one = moved(3, (1, 1), 1, 0.0);
        one.go(500.0);
        assert_eq!(one.distance, 104.0);
        one.go(-500.0);
        assert_eq!(one.distance, -104.0);
        let mut all = moved(2, (0, 1), 0, 0.0);
        all.go(50.0);
        assert_eq!(all.distance, 0.0);
    }

    #[test]
    fn several_tabs_move_as_one() {
        let several = moved(5, (1, 2), 1, 210.0);
        // The middle of the held one is over the fourth.
        assert_eq!(several.target(), Some(Some(4)));
        assert_eq!(several.offset(1), 210.0);
        assert_eq!(several.offset(2), 210.0);
        assert_eq!(several.offset(3), -208.0);
        assert_eq!(several.offset(4), 0.0);
        assert_eq!(several.offset(0), 0.0);
        let back = moved(5, (1, 2), 2, -200.0);
        assert_eq!(back.target(), Some(Some(0)));
        assert_eq!(back.offset(0), 208.0);
        assert_eq!(back.offset(3), 0.0);
    }
}
