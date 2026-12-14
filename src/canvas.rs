// xoomit - On-screen zoom and annotation tool for X11
// Copyright (C) 2026 Sara01-s
//
// This program is free software; you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation; either version 2 of the License, or
// (at your option) any later version.

//! Drawing model: a list of vector strokes, so undo/redo is just moving
//! strokes between two Vecs.
//!
//! For speed, finished strokes are cached in a transparent layer (the eraser
//! clears it, never the background), and the pen and eraser add only their
//! newest segment to it on each mouse move. Only undo, redo, clearing or a
//! tool change in the middle of a drag redraw the whole layer.

use std::f64::consts::PI;

pub type Rgba = (f64, f64, f64, f64);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Pen,
    Line,
    /// A line with the arrow head at the start point (`points[0]`).
    Arrow,
    /// Freehand line (follows the pointer) with the arrow head at its end.
    ArrowHead,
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
/// Arrow head barbs: length for a line width, and angle from the shaft.
fn arrow_head_len(width: f64) -> f64 {
    (width * 4.0).max(18.0)
}
const ARROW_SPREAD: f64 = 28.0 * PI / 180.0;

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
    /// Text only: `points[0]` is the top-right corner and every line ends at it.
    pub align_right: bool,
    pub font: Font,
}

impl Stroke {
    /// Pen and eraser: drawn point by point.
    pub fn is_freehand(&self) -> bool {
        matches!(self.tool, Tool::Pen | Tool::Eraser)
    }

    /// Strokes the points from `from` on (with the segment that joins them to
    /// the point before). All colors are opaque, so drawing a freehand stroke
    /// in pieces looks the same as drawing it at once.
    fn render_freehand(&self, cr: &cairo::Context, from: usize) {
        let pts = &self.points;
        if pts.is_empty() || from >= pts.len() {
            return;
        }
        cr.save().ok();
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
        let start = from.saturating_sub(1);
        cr.move_to(pts[start].0, pts[start].1);
        // A single point still draws a dot thanks to the round cap.
        for p in &pts[start..] {
            cr.line_to(p.0, p.1);
        }
        cr.stroke().ok();
        cr.restore().ok();
    }

    pub fn render(&self, cr: &cairo::Context) {
        if self.is_freehand() {
            self.render_freehand(cr, 0);
            return;
        }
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
                let x = if self.align_right {
                    first.0 - cr.text_extents(line).map(|e| e.x_advance()).unwrap_or(0.0)
                } else {
                    first.0
                };
                cr.move_to(x, y);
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
            Tool::Pen | Tool::Eraser => unreachable!("handled above"),
            Tool::Line => {
                cr.move_to(first.0, first.1);
                cr.line_to(last.0, last.1);
            }
            Tool::Arrow | Tool::ArrowHead => {
                // The tip is where the head goes, the tail the other end.
                let (tip, mut tail) = if self.tool == Tool::Arrow { (first, last) } else { (last, first) };
                cr.move_to(first.0, first.1);
                for p in &self.points[1..] {
                    cr.line_to(p.0, p.1);
                }
                if self.tool == Tool::ArrowHead {
                    // Aim the head along the last stretch of the path, not at
                    // the start, so it follows the curve.
                    let reach = arrow_head_len(self.width);
                    tail = self.points[0];
                    for &p in self.points.iter().rev() {
                        tail = p;
                        if (p.0 - tip.0).hypot(p.1 - tip.1) >= reach {
                            break;
                        }
                    }
                }
                let (dx, dy) = (tail.0 - tip.0, tail.1 - tip.1);
                let len = dx.hypot(dy);
                if len > 1.0 {
                    // Two barbs from the tip back along the line.
                    let head = arrow_head_len(self.width).min(len);
                    let angle = dy.atan2(dx);
                    for side in [-1.0, 1.0] {
                        let a = angle + side * ARROW_SPREAD;
                        cr.move_to(tip.0, tip.1);
                        cr.line_to(tip.0 + head * a.cos(), tip.1 + head * a.sin());
                    }
                }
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
    /// Cache of `strokes[..committed]` (plus the freehand stroke being drawn).
    layer: Option<cairo::ImageSurface>,
    committed: usize,
    /// Points of the freehand stroke being drawn that are already in `layer`.
    live_drawn: usize,
}

/// A rectangle (x, y, width, height) in window pixels.
pub type Bounds = (i32, i32, i32, i32);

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
            layer: None,
            committed: 0,
            live_drawn: 0,
        }
    }

    /// The layer no longer matches the strokes: redraw it all on next render.
    fn invalidate(&mut self) {
        self.committed = 0;
        self.live_drawn = 0;
        if let Some(l) = &self.layer {
            if let Ok(cr) = cairo::Context::new(l) {
                cr.set_operator(cairo::Operator::Clear);
                cr.paint().ok();
            }
        }
    }

    /// The layer holds every finished stroke.
    fn layer_ready(&self) -> bool {
        self.layer.is_some() && self.committed == self.strokes.len()
    }

    /// Adds the new points of the freehand stroke being drawn to the layer.
    fn draw_live(&mut self) {
        if !self.layer_ready() {
            return;
        }
        let (Some(layer), Some(cur)) = (&self.layer, &self.current) else { return };
        if !cur.is_freehand() || self.live_drawn >= cur.points.len() {
            return;
        }
        if let Ok(cr) = cairo::Context::new(layer) {
            cur.render_freehand(&cr, self.live_drawn);
            self.live_drawn = cur.points.len();
        }
    }

    /// Area to repaint for the stroke being drawn: the newest segment of a
    /// freehand stroke, or the whole shape.
    pub fn current_bounds(&self) -> Option<Bounds> {
        let cur = self.current.as_ref()?;
        if cur.tool == Tool::Text {
            return None;
        }
        let pts = &cur.points;
        let pts = if cur.is_freehand() || cur.tool == Tool::ArrowHead { &pts[pts.len().saturating_sub(2)..] } else { &pts[..] };
        let mut pad = cur.width / 2.0 + 3.0;
        if matches!(cur.tool, Tool::Arrow | Tool::ArrowHead) {
            pad += arrow_head_len(cur.width);
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for &(x, y) in pts {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        let (x0, y0) = ((x0 - pad).floor() as i32, (y0 - pad).floor() as i32);
        let (x1, y1) = ((x1 + pad).ceil() as i32, (y1 + pad).ceil() as i32);
        Some((x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)))
    }

    /// Starts typing text at `p`; `right`: `p` is where every line ends.
    pub fn begin_text(&mut self, p: (f64, f64), right: bool) {
        self.begin(Tool::Text, p);
        if let Some(s) = self.current.as_mut() {
            s.align_right = right;
        }
    }

    /// Tool of the stroke being drawn.
    pub fn current_tool(&self) -> Option<Tool> {
        self.current.as_ref().map(|s| s.tool)
    }

    pub fn begin(&mut self, tool: Tool, p: (f64, f64)) {
        self.redo.clear();
        if self.current.take().is_some_and(|s| s.is_freehand()) && self.live_drawn > 0 {
            // The abandoned stroke was already painted into the cached layer.
            self.invalidate();
        }
        self.live_drawn = 0;
        self.current = Some(Stroke {
            tool,
            color: self.color,
            width: self.size_for(tool),
            points: vec![p],
            text: String::new(),
            align_right: false,
            font: self.font.clone(),
        });
    }

    /// The tool can change mid-drag (e.g. user presses Shift), so it is passed every time.
    pub fn update(&mut self, tool: Tool, p: (f64, f64)) {
        let Some(s) = self.current.as_mut() else { return };
        let was_drawn = s.is_freehand() && self.live_drawn > 0;
        let changed = s.tool != tool;
        s.tool = tool;
        if s.is_freehand() || s.tool == Tool::ArrowHead {
            s.points.push(p);
        } else {
            s.points.truncate(1);
            s.points.push(p);
        }
        // E.g. Shift pressed mid-drag: the pen became a line, take the pen
        // part back out of the layer.
        if changed && was_drawn {
            self.invalidate();
        }
        self.draw_live();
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
        if !factor.is_finite() {
            return;
        }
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
        // Right-aligned lines end at the anchor, so the caret sits just after it.
        let x = if s.align_right { x0 } else { x0 + advance } + s.width * 0.08;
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
        self.draw_live();
        if let Some(s) = self.current.take() {
            // Already in the layer if it was drawn live.
            let in_layer = s.is_freehand() && self.layer_ready() && self.live_drawn == s.points.len();
            // Pressing T and leaving without typing leaves nothing behind.
            if s.tool != Tool::Text || !s.text.is_empty() {
                self.strokes.push(s);
                if in_layer {
                    self.committed += 1;
                }
            }
        }
        self.live_drawn = 0;
    }

    pub fn undo(&mut self) {
        if let Some(s) = self.strokes.pop() {
            self.redo.push(s);
            self.invalidate();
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
        self.invalidate();
    }

    /// Paints the drawing on a `width` x `height` window. Strokes live on their
    /// own transparent layer so the eraser can clear them without touching
    /// the background underneath.
    pub fn render(&mut self, cr: &cairo::Context, width: i32, height: i32) {
        let size_ok = self.layer.as_ref().is_some_and(|l| l.width() == width && l.height() == height);
        if !size_ok {
            self.layer = cairo::ImageSurface::create(cairo::Format::ARgb32, width, height).ok();
            self.committed = 0;
            self.live_drawn = 0;
        }
        let Some(layer) = self.layer.clone() else { return };
        if let Ok(lc) = cairo::Context::new(&layer) {
            // Finished strokes not in the layer yet (or all of them after an undo).
            for s in &self.strokes[self.committed.min(self.strokes.len())..] {
                s.render(&lc);
            }
            self.committed = self.strokes.len();
        }
        self.draw_live();
        layer.flush();

        cr.set_source_surface(&layer, 0.0, 0.0).ok();
        cr.paint().ok();
        // Shapes and text being made change completely on each move: drawn on top.
        if let Some(cur) = self.current.as_ref().filter(|c| !c.is_freehand()) {
            cur.render(cr);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_bounds_survives_extreme_coordinates() {
        for p in [(f64::NAN, f64::NAN), (-1e12, -1e12), (1e12, 1e12), (f64::INFINITY, 0.0)] {
            let mut c = Canvas::new();
            c.begin(Tool::Line, p);
            c.update(Tool::Line, (1e12, 1e12));
            let _ = c.current_bounds(); // must not panic (debug overflow)
        }
    }

    #[test]
    fn resize_ignores_non_finite_steps() {
        let mut c = Canvas::new();
        let before = c.width;
        c.resize(Tool::Pen, f64::NAN);
        c.resize(Tool::Pen, f64::INFINITY);
        assert!(c.width.is_finite());
        assert_eq!(c.width, before);
    }

    #[test]
    fn begin_over_a_freehand_stroke_leaves_no_ghost() {
        let mut c = Canvas::new();
        let mut out = cairo::ImageSurface::create(cairo::Format::ARgb32, 50, 50).unwrap();
        let paint = |c: &mut Canvas, out: &mut cairo::ImageSurface| {
            let cr = cairo::Context::new(&*out).unwrap();
            cr.set_operator(cairo::Operator::Clear);
            cr.paint().unwrap();
            cr.set_operator(cairo::Operator::Over);
            c.render(&cr, 50, 50);
        };
        c.begin(Tool::Pen, (5.0, 25.0));
        c.update(Tool::Pen, (45.0, 25.0));
        paint(&mut c, &mut out);
        c.begin(Tool::ArrowHead, (5.0, 5.0)); // abandons the pen stroke
        c.end();
        paint(&mut c, &mut out);
        out.flush();
        let data = out.data().unwrap();
        let px = &data[25 * 4 * 50 + 25 * 4..][..4];
        assert_eq!(px, &[0, 0, 0, 0], "abandoned stroke still painted");
    }
}
