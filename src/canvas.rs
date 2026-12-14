//! Drawing model: a list of vector strokes (no bitmaps), so undo/redo is
//! just moving strokes between two Vecs.

use std::f64::consts::PI;

pub type Rgba = (f64, f64, f64, f64);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Pen,
    Line,
    Rect,
    Ellipse,
    /// Freehand, but clears what it touches instead of painting.
    Eraser,
    /// Typed text; `points[0]` is the top-left corner, `width` the font size.
    Text,
}

/// Font for text strokes (cairo "toy" font: family + bold/italic).
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub family: String,
    pub bold: bool,
    pub italic: bool,
}

impl Default for Font {
    fn default() -> Self {
        Self { family: "Sans".into(), bold: true, italic: false }
    }
}
/// Line spacing for multi-line text, as a multiple of the font size.
const LINE_SPACING: f64 = 1.2;

#[derive(Clone, Debug)]
pub struct Stroke {
    pub tool: Tool,
    pub color: Rgba,
    pub width: f64,
    /// Pen: every sampled point. Other tools: [start, current/end].
    pub points: Vec<(f64, f64)>,
    /// Only used by `Tool::Text`; lines separated by '\n'.
    pub text: String,
    pub font: Font,
}

impl Stroke {
    pub fn render(&self, cr: &cairo::Context) {
        let Some(&first) = self.points.first() else { return };
        let last = *self.points.last().unwrap();
        cr.save().ok();
        if self.tool == Tool::Text {
            let (r, g, b, a) = self.color;
            cr.set_source_rgba(r, g, b, a);
            set_font(cr, &self.font, self.width);
            let ascent = cr.font_extents().map(|e| e.ascent()).unwrap_or(self.width);
            for (i, line) in self.text.split('\n').enumerate() {
                let y = first.1 + ascent + i as f64 * self.width * LINE_SPACING;
                cr.move_to(first.0, y);
                cr.show_text(line).ok();
            }
            cr.restore().ok();
            return;
        }
        if self.tool == Tool::Eraser {
            cr.set_operator(cairo::Operator::Clear);
        } else {
            cr.set_operator(cairo::Operator::Over);
            let (r, g, b, a) = self.color;
            cr.set_source_rgba(r, g, b, a);
        }
        cr.set_line_width(self.width);
        cr.set_line_cap(cairo::LineCap::Round);
        cr.set_line_join(cairo::LineJoin::Round);

        match self.tool {
            Tool::Pen | Tool::Eraser => {
                cr.move_to(first.0, first.1);
                // A single point still draws a dot thanks to the round cap.
                for p in &self.points[1..] {
                    cr.line_to(p.0, p.1);
                }
                if self.points.len() == 1 {
                    cr.line_to(first.0, first.1);
                }
            }
            Tool::Line => {
                cr.move_to(first.0, first.1);
                cr.line_to(last.0, last.1);
            }
            Tool::Rect => {
                cr.rectangle(first.0, first.1, last.0 - first.0, last.1 - first.1);
            }
            Tool::Text => unreachable!("handled above"),
            Tool::Ellipse => {
                let (cx, cy) = ((first.0 + last.0) / 2.0, (first.1 + last.1) / 2.0);
                let (rx, ry) = ((last.0 - first.0).abs() / 2.0, (last.1 - first.1).abs() / 2.0);
                if rx < 0.5 || ry < 0.5 {
                    cr.restore().ok();
                    return;
                }
                // Scale only while building the path so the line width stays uniform.
                cr.save().ok();
                cr.translate(cx, cy);
                cr.scale(rx, ry);
                cr.arc(0.0, 0.0, 1.0, 0.0, 2.0 * PI);
                cr.restore().ok();
            }
        }
        cr.stroke().ok();
        cr.restore().ok();
    }
}

pub struct Canvas {
    strokes: Vec<Stroke>,
    redo: Vec<Stroke>,
    current: Option<Stroke>,
    pub color: Rgba,
    /// Line width for the pen and shapes.
    pub width: f64,
    /// Eraser diameter.
    pub eraser_size: f64,
    pub font_size: f64,
    pub font: Font,
}

impl Canvas {
    pub fn new() -> Self {
        Self {
            strokes: Vec::new(),
            redo: Vec::new(),
            current: None,
            color: RED,
            width: 5.0,
            eraser_size: 30.0,
            font_size: 36.0,
            font: Font::default(),
        }
    }

    pub fn begin(&mut self, tool: Tool, p: (f64, f64)) {
        self.redo.clear();
        self.current = Some(Stroke {
            tool,
            color: self.color,
            width: self.size_for(tool),
            points: vec![p],
            text: String::new(),
            font: self.font.clone(),
        });
    }

    /// The tool can change mid-drag (e.g. user presses Shift), so it is passed every time.
    pub fn update(&mut self, tool: Tool, p: (f64, f64)) {
        if let Some(s) = self.current.as_mut() {
            s.tool = tool;
            if matches!(tool, Tool::Pen | Tool::Eraser) {
                s.points.push(p);
            } else {
                s.points.truncate(1);
                s.points.push(p);
            }
        }
    }

    /// Diameter / line width used by `tool`.
    pub fn size_for(&self, tool: Tool) -> f64 {
        match tool {
            Tool::Eraser => self.eraser_size,
            Tool::Text => self.font_size,
            _ => self.width,
        }
    }

    /// Mouse wheel: `steps` > 0 grows the eraser (if `eraser`) or the pen/shape width.
    /// Mouse wheel: `steps` > 0 grows the size used by `tool`.
    pub fn resize(&mut self, tool: Tool, steps: f64) {
        let factor = 1.15f64.powf(steps);
        match tool {
            Tool::Eraser => self.eraser_size = (self.eraser_size * factor).clamp(4.0, 400.0),
            Tool::Text => {
                self.font_size = (self.font_size * factor).clamp(8.0, 300.0);
                // Text being typed follows the new size right away.
                if let Some(s) = self.current.as_mut().filter(|s| s.tool == Tool::Text) {
                    s.width = self.font_size;
                }
            }
            _ => self.width = (self.width * factor).clamp(1.0, 80.0),
        }
    }

    /// Text being typed, if any.
    fn typing(&mut self) -> Option<&mut Stroke> {
        self.current.as_mut().filter(|s| s.tool == Tool::Text)
    }

    pub fn type_char(&mut self, c: char) {
        if let Some(s) = self.typing() {
            s.text.push(c);
        }
    }

    pub fn backspace(&mut self) {
        if let Some(s) = self.typing() {
            s.text.pop();
        }
    }

    /// Text caret at the end of the text being typed: a vertical bar in its color.
    pub fn render_caret(&self, cr: &cairo::Context) {
        let Some(s) = self.current.as_ref().filter(|s| s.tool == Tool::Text) else { return };
        let (x0, y0) = s.points[0];
        let last = s.text.rsplit('\n').next().unwrap_or("");
        let lines = s.text.split('\n').count();
        cr.save().ok();
        set_font(cr, &s.font, s.width);
        let advance = cr.text_extents(last).map(|e| e.x_advance()).unwrap_or(0.0);
        let x = x0 + advance + s.width * 0.08;
        let top = y0 + (lines - 1) as f64 * s.width * LINE_SPACING;
        let (r, g, b, a) = s.color;
        cr.set_source_rgba(r, g, b, a);
        cr.set_line_width((s.width / 14.0).max(2.0));
        cr.move_to(x, top);
        cr.line_to(x, top + s.width * 1.15);
        cr.stroke().ok();
        cr.restore().ok();
    }

    pub fn end(&mut self) {
        if let Some(s) = self.current.take() {
            // Pressing T and leaving without typing leaves nothing behind.
            if s.tool != Tool::Text || !s.text.is_empty() {
                self.strokes.push(s);
            }
        }
    }

    pub fn undo(&mut self) {
        if let Some(s) = self.strokes.pop() {
            self.redo.push(s);
        }
    }

    pub fn redo(&mut self) {
        if let Some(s) = self.redo.pop() {
            self.strokes.push(s);
        }
    }

    pub fn clear(&mut self) {
        self.strokes.clear();
        self.redo.clear();
        self.current = None;
    }

    /// Strokes are drawn on their own transparent layer so the eraser can
    /// clear them without touching the background underneath.
    pub fn render(&self, cr: &cairo::Context) {
        cr.push_group();
        for s in self.strokes.iter().chain(self.current.iter()) {
            s.render(cr);
        }
        cr.pop_group_to_source().ok();
        cr.paint().ok();
    }
}

pub const RED: Rgba = (0.93, 0.15, 0.15, 1.0);
pub const GREEN: Rgba = (0.13, 0.70, 0.25, 1.0);
pub const BLUE: Rgba = (0.15, 0.35, 0.95, 1.0);
pub const ORANGE: Rgba = (1.0, 0.55, 0.0, 1.0);
pub const YELLOW: Rgba = (1.0, 0.92, 0.0, 1.0);
pub const PINK: Rgba = (1.0, 0.40, 0.75, 1.0);

fn set_font(cr: &cairo::Context, font: &Font, size: f64) {
    let slant = if font.italic { cairo::FontSlant::Italic } else { cairo::FontSlant::Normal };
    let weight = if font.bold { cairo::FontWeight::Bold } else { cairo::FontWeight::Normal };
    cr.select_font_face(&font.family, slant, weight);
    cr.set_font_size(size);
}

/// Pen colors: (id saved in the config and used for the "color.<id>"
/// translation, key in draw mode, color).
pub const COLORS: &[(&str, char, Rgba)] = &[
    ("red", 'R', RED),
    ("green", 'G', GREEN),
    ("blue", 'B', BLUE),
    ("orange", 'O', ORANGE),
    ("yellow", 'Y', YELLOW),
    ("pink", 'P', PINK),
];

pub fn color_by_id(id: &str) -> Option<Rgba> {
    COLORS.iter().find(|c| c.0 == id).map(|c| c.2)
}
