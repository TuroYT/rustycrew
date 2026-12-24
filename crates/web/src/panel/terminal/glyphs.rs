//! Characters drawn as shapes. Fonts leave gaps between the lines of a box when the
//! rows are taller than the letters.

/// A filled rectangle, in shares of a cell: left, top, width, height.
pub type Part = (f64, f64, f64, f64);

/// Strokes of a box character from its centre: 0 none, 1 light, 2 heavy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arms {
    pub up: u8,
    pub right: u8,
    pub down: u8,
    pub left: u8,
    /// The corner is a curve.
    pub round: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Arms(Arms),
    Part(Part),
    /// Covers the whole cell with this much ink.
    Shade(f64),
}

pub fn shape(c: char) -> Option<Shape> {
    let arms = |up, right, down, left| {
        let round = false;
        Some(Shape::Arms(Arms {
            up,
            right,
            down,
            left,
            round,
        }))
    };
    let corner = |up, right, down, left| {
        let round = true;
        Some(Shape::Arms(Arms {
            up,
            right,
            down,
            left,
            round,
        }))
    };
    let eighth = |n: u32| f64::from(n) / 8.0;
    match c {
        '─' => arms(0, 1, 0, 1),
        '━' => arms(0, 2, 0, 2),
        '│' => arms(1, 0, 1, 0),
        '┃' => arms(2, 0, 2, 0),
        '┌' => arms(0, 1, 1, 0),
        '┐' => arms(0, 0, 1, 1),
        '└' => arms(1, 1, 0, 0),
        '┘' => arms(1, 0, 0, 1),
        '├' => arms(1, 1, 1, 0),
        '┤' => arms(1, 0, 1, 1),
        '┬' => arms(0, 1, 1, 1),
        '┴' => arms(1, 1, 0, 1),
        '┼' => arms(1, 1, 1, 1),
        '┏' => arms(0, 2, 2, 0),
        '┓' => arms(0, 0, 2, 2),
        '┗' => arms(2, 2, 0, 0),
        '┛' => arms(2, 0, 0, 2),
        '┣' => arms(2, 2, 2, 0),
        '┫' => arms(2, 0, 2, 2),
        '┳' => arms(0, 2, 2, 2),
        '┻' => arms(2, 2, 0, 2),
        '╋' => arms(2, 2, 2, 2),
        '╴' => arms(0, 0, 0, 1),
        '╵' => arms(1, 0, 0, 0),
        '╶' => arms(0, 1, 0, 0),
        '╷' => arms(0, 0, 1, 0),
        '╭' => corner(0, 1, 1, 0),
        '╮' => corner(0, 0, 1, 1),
        '╯' => corner(1, 0, 0, 1),
        '╰' => corner(1, 1, 0, 0),
        '▀' => Some(Shape::Part((0.0, 0.0, 1.0, 0.5))),
        // Lower blocks, one eighth to the full cell.
        '▁'..='█' => {
            let height = eighth(c as u32 - '▁' as u32 + 1);
            Some(Shape::Part((0.0, 1.0 - height, 1.0, height)))
        }
        // Left blocks, seven eighths to one.
        '▉'..='▏' => {
            let width = eighth('▏' as u32 - c as u32 + 1);
            Some(Shape::Part((0.0, 0.0, width, 1.0)))
        }
        '▐' => Some(Shape::Part((0.5, 0.0, 0.5, 1.0))),
        '▔' => Some(Shape::Part((0.0, 0.0, 1.0, 0.125))),
        '▕' => Some(Shape::Part((0.875, 0.0, 0.125, 1.0))),
        '░' => Some(Shape::Shade(0.25)),
        '▒' => Some(Shape::Shade(0.5)),
        '▓' => Some(Shape::Shade(0.75)),
        '▖' => Some(Shape::Part((0.0, 0.5, 0.5, 0.5))),
        '▗' => Some(Shape::Part((0.5, 0.5, 0.5, 0.5))),
        '▘' => Some(Shape::Part((0.0, 0.0, 0.5, 0.5))),
        '▝' => Some(Shape::Part((0.5, 0.0, 0.5, 0.5))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_grow_from_their_side() {
        assert_eq!(shape('▁'), Some(Shape::Part((0.0, 0.875, 1.0, 0.125))));
        assert_eq!(shape('▄'), Some(Shape::Part((0.0, 0.5, 1.0, 0.5))));
        assert_eq!(shape('█'), Some(Shape::Part((0.0, 0.0, 1.0, 1.0))));
        assert_eq!(shape('▌'), Some(Shape::Part((0.0, 0.0, 0.5, 1.0))));
        assert_eq!(shape('▏'), Some(Shape::Part((0.0, 0.0, 0.125, 1.0))));
    }

    #[test]
    fn letters_are_left_to_the_font() {
        for c in ['a', ' ', 'é', '═', '🦀'] {
            assert_eq!(shape(c), None, "{c}");
        }
    }

    #[test]
    fn round_corners_have_two_arms() {
        for c in ['╭', '╮', '╯', '╰'] {
            let Some(Shape::Arms(arms)) = shape(c) else {
                panic!("{c}");
            };
            assert!(arms.round && arms.up + arms.right + arms.down + arms.left == 2);
        }
    }
}
