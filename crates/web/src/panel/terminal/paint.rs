//! Drawing rows on a canvas, in device pixels so that text is sharp on any screen.

use super::emulator::{Cursor, CursorShape, Painted, RowPicture};
use super::glyphs::{Arms, Shape, shape};
use super::palette::{Palette, css};
use wasm_bindgen::JsCast;
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement};

const LINE_HEIGHT: f64 = 1.35;

/// Size of a cell and of the text in it, in device pixels.
#[derive(Clone, Debug, PartialEq)]
struct Metrics {
    /// Device pixels per CSS pixel.
    ratio: f64,
    width: f64,
    height: f64,
    font: f64,
    family: String,
}

pub struct Painter {
    canvas: HtmlCanvasElement,
    context: CanvasRenderingContext2d,
    metrics: Metrics,
    /// What is on the canvas.
    shown: Vec<RowPicture>,
    cols: u16,
}

impl Painter {
    pub fn new(canvas: HtmlCanvasElement) -> Option<Self> {
        let context = canvas.get_context("2d").ok()??.dyn_into().ok()?;
        let metrics = Metrics {
            ratio: 1.0,
            width: 8.0,
            height: 16.0,
            font: 13.0,
            family: "monospace".into(),
        };
        Some(Self {
            canvas,
            context,
            metrics,
            shown: Vec::new(),
            cols: 0,
        })
    }

    /// Measures the font again, once it is loaded or its size changed.
    pub fn measure(&mut self, font_size: f64, ratio: f64, family: &str) {
        let font = (font_size * ratio).round().max(1.0);
        self.context.set_font(&format!("{font}px {family}"));
        let advance = self
            .context
            .measure_text("0")
            .map_or(font * 0.6, |text| text.width());
        let metrics = Metrics {
            ratio,
            width: advance.round().max(1.0),
            height: (font * LINE_HEIGHT).round(),
            font,
            family: family.to_owned(),
        };
        if metrics != self.metrics {
            self.metrics = metrics;
            self.forget();
        }
    }

    /// Paints every row next time.
    pub fn forget(&mut self) {
        self.cols = 0;
        self.shown.clear();
    }

    /// Size of a cell in CSS pixels.
    pub fn cell(&self) -> (f64, f64) {
        let Metrics {
            ratio,
            width,
            height,
            ..
        } = self.metrics;
        (width / ratio, height / ratio)
    }

    pub fn paint(&mut self, rows: Vec<RowPicture>, cols: u16, palette: &Palette) {
        if (self.cols, self.shown.len()) != (cols, rows.len()) {
            self.resize(cols, rows.len());
        }
        for (at, row) in rows.iter().enumerate() {
            if self.shown.get(at) != Some(row) {
                self.row(at, row, palette);
            }
        }
        self.shown = rows;
    }

    fn resize(&mut self, cols: u16, rows: usize) {
        let width = f64::from(cols) * self.metrics.width;
        let height = rows as f64 * self.metrics.height;
        self.canvas.set_width(width as u32);
        self.canvas.set_height(height as u32);
        let style = self.canvas.style();
        let ratio = self.metrics.ratio;
        let _ = style.set_property("width", &format!("{}px", width / ratio));
        let _ = style.set_property("height", &format!("{}px", height / ratio));
        self.cols = cols;
        self.shown.clear();
    }

    fn row(&self, at: usize, row: &RowPicture, palette: &Palette) {
        let Metrics { width, height, .. } = self.metrics;
        let top = at as f64 * height;
        self.fill(&css(palette.background));
        self.context
            .fill_rect(0.0, top, f64::from(self.cols) * width, height);
        // All backgrounds first: letters may reach into the next cell.
        for cell in &row.cells {
            if let Some(background) = cell.background {
                self.fill(&css(background));
                let left = f64::from(cell.col) * width;
                self.context
                    .fill_rect(left, top, f64::from(cell.width) * width, height);
            }
        }
        let block = row.cursor.filter(|c| c.shape == CursorShape::Block);
        for cell in row
            .cells
            .iter()
            .filter(|cell| block.is_none_or(|cursor| cursor.col != cell.col))
        {
            self.cell_text(cell, top, &css(cell.colour));
        }
        if let Some(cursor) = row.cursor {
            self.cursor(cursor, row, top, palette);
        }
    }

    fn fill(&self, colour: &str) {
        self.context.set_fill_style_str(colour);
    }

    fn cell_text(&self, cell: &Painted, top: f64, colour: &str) {
        let Metrics {
            ratio,
            width,
            height,
            font,
            ref family,
        } = self.metrics;
        let left = f64::from(cell.col) * width;
        self.fill(colour);
        if cell.underline {
            let line = ratio.round().max(1.0);
            let y = top + height - 2.0 * line;
            self.context
                .fill_rect(left, y, f64::from(cell.width) * width, line);
        }
        let mut chars = cell.text.chars();
        let Some(first) = chars.next() else { return };
        if chars.next().is_none()
            && let Some(shape) = shape(first)
        {
            return self.shape(shape, left, top, colour);
        }
        let slant = if cell.italic { "italic " } else { "" };
        let weight = if cell.bold { "700 " } else { "" };
        self.context
            .set_font(&format!("{slant}{weight}{font}px {family}"));
        self.context.set_text_baseline("middle");
        let _ = self
            .context
            .fill_text(&cell.text, left, (top + height / 2.0).round());
    }

    fn shape(&self, shape: Shape, left: f64, top: f64, colour: &str) {
        let Metrics { width, height, .. } = self.metrics;
        match shape {
            Shape::Part((x, y, w, h)) => {
                let (from_x, from_y) = ((x * width).round(), (y * height).round());
                let (to_x, to_y) = (((x + w) * width).round(), ((y + h) * height).round());
                self.context
                    .fill_rect(left + from_x, top + from_y, to_x - from_x, to_y - from_y);
            }
            Shape::Shade(ink) => {
                self.context.set_global_alpha(ink);
                self.context.fill_rect(left, top, width, height);
                self.context.set_global_alpha(1.0);
            }
            Shape::Arms(arms) if arms.round => self.corner(arms, left, top, colour),
            Shape::Arms(arms) => self.arms(arms, left, top),
        }
    }

    fn stroke(&self, weight: u8) -> f64 {
        (self.metrics.ratio * f64::from(weight)).round().max(1.0)
    }

    fn arms(&self, arms: Arms, left: f64, top: f64) {
        let Metrics { width, height, .. } = self.metrics;
        let widest = [arms.up, arms.right, arms.down, arms.left]
            .into_iter()
            .max()
            .unwrap_or(1);
        // Arms meet in a square as wide as the widest of them.
        let joint = self.stroke(widest);
        let middle = |size: f64, stroke: f64| ((size - stroke) / 2.0).floor();
        let rect = |x: f64, y: f64, w: f64, h: f64| {
            self.context.fill_rect(left + x, top + y, w, h);
        };
        if arms.up > 0 {
            let stroke = self.stroke(arms.up);
            rect(
                middle(width, stroke),
                0.0,
                stroke,
                middle(height, joint) + joint,
            );
        }
        if arms.down > 0 {
            let stroke = self.stroke(arms.down);
            let from = middle(height, joint);
            rect(middle(width, stroke), from, stroke, height - from);
        }
        if arms.left > 0 {
            let stroke = self.stroke(arms.left);
            rect(
                0.0,
                middle(height, stroke),
                middle(width, joint) + joint,
                stroke,
            );
        }
        if arms.right > 0 {
            let stroke = self.stroke(arms.right);
            let from = middle(width, joint);
            rect(from, middle(height, stroke), width - from, stroke);
        }
    }

    /// A quarter turn from one side of the cell to another.
    fn corner(&self, arms: Arms, left: f64, top: f64, colour: &str) {
        let Metrics { width, height, .. } = self.metrics;
        let stroke = self.stroke(1);
        // The middle of the strokes `arms` draws in the cells around.
        let x = left + ((width - stroke) / 2.0).floor() + stroke / 2.0;
        let y = top + ((height - stroke) / 2.0).floor() + stroke / 2.0;
        let end_x = if arms.right > 0 { left + width } else { left };
        let end_y = if arms.down > 0 { top + height } else { top };
        self.context.set_stroke_style_str(colour);
        self.context.set_line_width(stroke);
        self.context.begin_path();
        self.context.move_to(x, end_y);
        let _ = self.context.arc_to(x, y, end_x, y, width / 2.0);
        self.context.line_to(end_x, y);
        self.context.stroke();
    }

    fn cursor(&self, cursor: Cursor, row: &RowPicture, top: f64, palette: &Palette) {
        let Metrics {
            ratio,
            width,
            height,
            ..
        } = self.metrics;
        let left = f64::from(cursor.col) * width;
        let wide = f64::from(cursor.width) * width;
        let line = ratio.round().max(1.0);
        let colour = css(palette.cursor);
        self.fill(&colour);
        match cursor.shape {
            CursorShape::Block => {
                self.context.fill_rect(left, top, wide, height);
                if let Some(cell) = row.cells.iter().find(|cell| cell.col == cursor.col) {
                    self.cell_text(cell, top, &css(palette.background));
                }
            }
            CursorShape::Bar => self.context.fill_rect(left, top, 2.0 * line, height),
            CursorShape::Underline => {
                self.context
                    .fill_rect(left, top + height - 2.0 * line, wide, 2.0 * line);
            }
            CursorShape::Hollow => {
                self.context.set_stroke_style_str(&colour);
                self.context.set_line_width(line);
                self.context.stroke_rect(
                    left + line / 2.0,
                    top + line / 2.0,
                    wide - line,
                    height - line,
                );
            }
        }
    }
}
