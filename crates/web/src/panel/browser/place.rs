//! Where things are: the picture in the panel, and the pointer in the page.

use rustycrew_proto::{HeldKeys, PageArea, PageInput};

/// Width and height.
pub type Extent = (f64, f64);

/// The size of the picture of a page in the room there is. One that fills the panel may also
/// grow, while the page takes its new size; a phone or a tablet stays as large as it is.
pub fn fit(room: Extent, page: Extent, fills: bool) -> Extent {
    if page.0 <= 0.0 || page.1 <= 0.0 {
        return (0.0, 0.0);
    }
    let ratio = (room.0 / page.0).min(room.1 / page.1);
    let ratio = if fills { ratio } else { ratio.min(1.0) };
    ((page.0 * ratio).round(), (page.1 * ratio).round())
}

/// A place of the picture as one of the page. Beyond the edges it stays at the edge.
pub fn in_page(at: (f64, f64), picture: Extent, page: Extent) -> (f64, f64) {
    let along = |at: f64, picture: f64, page: f64| {
        if picture <= 0.0 {
            return 0.0;
        }
        (at / picture * page).clamp(0.0, (page - 1.0).max(0.0))
    };
    (
        along(at.0, picture.0, page.0),
        along(at.1, picture.1, page.1),
    )
}

/// A part of the page as CSS over its picture, which works at any size: left, top, width and
/// height in percent.
pub fn over(area: &PageArea, page: Extent) -> [f64; 4] {
    let share = |part: f64, all: f64| if all > 0.0 { part / all * 100.0 } else { 0.0 };
    [
        share(area.x, page.0),
        share(area.y, page.1),
        share(area.width, page.0),
        share(area.height, page.1),
    ]
}

/// Time in ms and pixels within which presses count as one double or triple press.
const AGAIN: (f64, f64) = (500.0, 5.0);

/// Counts presses that follow each other at one place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Clicks {
    count: u8,
    at: (f64, f64),
    when: f64,
    button: u8,
}

impl Clicks {
    pub fn press(&mut self, at: (f64, f64), when: f64, button: u8) -> u8 {
        let near = (at.0 - self.at.0).abs() <= AGAIN.1 && (at.1 - self.at.1).abs() <= AGAIN.1;
        let follows = self.count > 0 && when - self.when <= AGAIN.0 && button == self.button;
        self.count = if near && follows && self.count < 3 {
            self.count + 1
        } else {
            1
        };
        (self.at, self.when, self.button) = (at, when, button);
        self.count
    }

    /// Of the press that is ending.
    pub fn count(&self) -> u8 {
        self.count.max(1)
    }
}

/// Adds something to do on the page to what was not sent yet. Of moves only the last one
/// matters, and turns of the wheel add up.
pub fn queue(waiting: &mut Vec<PageInput>, input: PageInput) {
    use rustycrew_proto::MouseAction::Move;
    match (waiting.last_mut(), &input) {
        (
            Some(last @ PageInput::Mouse { action: Move, .. }),
            PageInput::Mouse { action: Move, .. },
        ) if buttons(last) == buttons(&input) => *last = input,
        (
            Some(PageInput::Wheel { x, y, dx, dy, held }),
            PageInput::Wheel {
                x: to_x,
                y: to_y,
                dx: more_x,
                dy: more_y,
                held: now,
            },
        ) if held == now => {
            (*x, *y) = (*to_x, *to_y);
            *dx += more_x;
            *dy += more_y;
        }
        _ => waiting.push(input),
    }
}

fn buttons(input: &PageInput) -> Option<(u8, HeldKeys)> {
    match input {
        PageInput::Mouse { buttons, held, .. } => Some((*buttons, *held)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::MouseAction;

    #[test]
    fn a_picture_fits_whole() {
        assert_eq!(fit((500.0, 700.0), (500.0, 700.0), true), (500.0, 700.0));
        // The panel grew and the page has yet to follow.
        assert_eq!(
            fit((1000.0, 1400.0), (500.0, 700.0), true),
            (1000.0, 1400.0)
        );
        assert_eq!(fit((1000.0, 1000.0), (390.0, 844.0), false), (390.0, 844.0));
        assert_eq!(fit((1000.0, 422.0), (390.0, 844.0), false), (195.0, 422.0));
        assert_eq!(fit((0.0, 0.0), (390.0, 844.0), false), (0.0, 0.0));
        assert_eq!(fit((10.0, 10.0), (0.0, 0.0), true), (0.0, 0.0));
    }

    #[test]
    fn the_pointer_finds_its_place_in_the_page() {
        let (picture, page) = ((195.0, 422.0), (390.0, 844.0));
        assert_eq!(in_page((0.0, 0.0), picture, page), (0.0, 0.0));
        assert_eq!(in_page((97.5, 105.5), picture, page), (195.0, 211.0));
        assert_eq!(in_page((195.0, 9999.0), picture, page), (389.0, 843.0));
        assert_eq!(in_page((-3.0, -3.0), picture, page), (0.0, 0.0));
        assert_eq!(in_page((3.0, 3.0), (0.0, 0.0), page), (0.0, 0.0));
    }

    #[test]
    fn a_part_of_the_page_is_laid_over_its_picture() {
        let area = PageArea {
            x: 39.0,
            y: 422.0,
            width: 195.0,
            height: 84.4,
        };
        let [left, top, width, height] = over(&area, (390.0, 844.0));
        assert_eq!((left, top, width), (10.0, 50.0, 50.0));
        assert!((height - 10.0).abs() < 1e-9);
        assert_eq!(over(&area, (0.0, 0.0)), [0.0; 4]);
    }

    #[test]
    fn presses_count_up_to_three_at_one_place() {
        let mut clicks = Clicks::default();
        assert_eq!(clicks.press((10.0, 10.0), 0.0, 0), 1);
        assert_eq!(clicks.press((15.0, 5.0), 500.0, 0), 2);
        assert_eq!(clicks.press((15.0, 5.0), 600.0, 0), 3);
        assert_eq!(clicks.press((15.0, 5.0), 700.0, 0), 1);
        // Too late, too far, another button.
        assert_eq!(clicks.press((15.0, 5.0), 1201.0, 0), 1);
        assert_eq!(clicks.press((21.0, 5.0), 1202.0, 0), 1);
        assert_eq!(clicks.press((21.0, 5.0), 1203.0, 2), 1);
        assert_eq!(clicks.count(), 1);
        assert_eq!(Clicks::default().count(), 1);
    }

    fn mouse(action: MouseAction, x: f64, buttons: u8) -> PageInput {
        PageInput::Mouse {
            action,
            x,
            y: 0.0,
            button: 0,
            buttons,
            clicks: 1,
            held: HeldKeys::default(),
        }
    }

    fn wheel(dy: f64, ctrl: bool) -> PageInput {
        PageInput::Wheel {
            x: 1.0,
            y: 1.0,
            dx: 0.0,
            dy,
            held: HeldKeys {
                ctrl,
                ..HeldKeys::default()
            },
        }
    }

    #[test]
    fn only_moves_that_nothing_hangs_on_are_left_out() {
        use MouseAction::{Down, Move, Up};
        let mut waiting = Vec::new();
        for input in [
            mouse(Move, 1.0, 0),
            mouse(Move, 2.0, 0),
            mouse(Down, 2.0, 1),
            mouse(Move, 3.0, 1),
            mouse(Move, 4.0, 1),
            mouse(Move, 5.0, 0),
            mouse(Up, 5.0, 0),
        ] {
            queue(&mut waiting, input);
        }
        assert_eq!(
            waiting,
            [
                mouse(Move, 2.0, 0),
                mouse(Down, 2.0, 1),
                mouse(Move, 4.0, 1),
                mouse(Move, 5.0, 0),
                mouse(Up, 5.0, 0),
            ]
        );
    }

    #[test]
    fn turns_of_the_wheel_add_up_while_the_keys_stay() {
        let mut waiting = Vec::new();
        for input in [wheel(100.0, false), wheel(-30.0, false), wheel(5.0, true)] {
            queue(&mut waiting, input);
        }
        assert_eq!(waiting, [wheel(70.0, false), wheel(5.0, true)]);
    }
}
