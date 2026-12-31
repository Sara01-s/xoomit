// xoomit - On-screen zoom and annotation tool for X11
// Copyright (C) 2026 Sara01-s
//
// This program is free software; you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation; either version 2 of the License, or
// (at your option) any later version.

//! Full-screen overlay, ZoomIt style. Freezes a screenshot of the whole screen,
//! shows it in a borderless window that covers every monitor and then either:
//!
//! - **Zoom mode** (Ctrl+1 by default): magnifies the monitor under the pointer. The view
//!   pans with the mouse, the wheel zooms in/out and a left click freezes the
//!   current view and switches to draw mode on top of it.
//! - **Draw mode** (Ctrl+2 by default, or click while zoomed): draw on the frozen image.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::gdk::{self, keys::constants as k, prelude::*};
use gtk::glib::{self, Propagation};
use gtk::prelude::*;

use crate::canvas::{self, Canvas, Tool};
use crate::config::{self, Config};

pub type SharedConfig = Rc<RefCell<Config>>;

/// Below 1x the screenshot shrinks to the middle of its monitor, on the
/// theme's background color.
const ZOOM_MIN: f64 = 0.25;
const ZOOM_MAX: f64 = 16.0;
/// Multiplier for one wheel notch / arrow key press.
const ZOOM_STEP: f64 = 1.25;

// Flashlight (hold F while zoomed), after tsoding's boomer: everything but a
// circle around the pointer goes dark.
/// Darkness outside the circle (boomer uses 0.8).
pub(crate) const FL_SHADOW: f64 = 0.8;
/// Fade speed of the darkness, per second (0 to 0.8 in about 0.13 s).
pub(crate) const FL_FADE: f64 = 6.0;
/// Radius in screenshot pixels: on screen it grows with the zoom.
pub(crate) const FL_RADIUS: f64 = 200.0;
pub(crate) const FL_RADIUS_MIN: f64 = 20.0;
pub(crate) const FL_RADIUS_MAX: f64 = 2000.0;
/// One wheel notch pushes the radius with this speed (px/s), which then
/// slows down by `FL_FRICTION` per second: about 25 px per notch, smoothly.
pub(crate) const FL_PUSH: f64 = 250.0;
pub(crate) const FL_FRICTION: f64 = 10.0;

/// Shared by the still zoom and the live zoom.
pub(crate) struct Flashlight {
    /// The light is on (F held, or switched on with F in toggle mode).
    pub on: bool,
    /// F is physically down (key repeat sends more presses; only the first counts).
    pub f_down: bool,
    /// Current darkness, fades towards FL_SHADOW or 0.
    pub shadow: f64,
    pub radius: f64,
    /// Radius speed from the wheel, in px/s.
    pub speed: f64,
}

impl Flashlight {
    pub fn new() -> Self {
        Flashlight { on: false, f_down: false, shadow: 0.0, radius: FL_RADIUS, speed: 0.0 }
    }

    pub fn settled(&self) -> bool {
        let target = if self.on { FL_SHADOW } else { 0.0 };
        self.shadow == target && self.speed.abs() < 1.0
    }

    /// One animation step of `dt` seconds: darkness fades, the radius glides.
    pub fn animate(&mut self, dt: f64) {
        let target = if self.on { FL_SHADOW } else { 0.0 };
        self.shadow = if self.shadow < target {
            (self.shadow + FL_FADE * dt).min(target)
        } else {
            (self.shadow - FL_FADE * dt).max(target)
        };
        if self.speed.abs() >= 1.0 {
            self.radius = (self.radius + self.speed * dt).clamp(FL_RADIUS_MIN, FL_RADIUS_MAX);
            self.speed -= self.speed * (FL_FRICTION * dt).min(1.0);
        } else {
            self.speed = 0.0;
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Background {
    Screenshot,
    Whiteboard,
    Blackboard,
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Zoom,
    /// `from_zoom`: right click goes back to zoom mode instead of closing.
    Draw { from_zoom: bool },
}

/// Zoom mode state.
struct Zoom {
    /// The untouched screenshot that is being magnified.
    source: Option<cairo::ImageSurface>,
    /// Monitor being magnified (root window coordinates).
    monitor: gdk::Rectangle,
    /// Last pointer position (root window coordinates).
    pointer: (f64, f64),
    /// Zoom factor currently on screen; animates towards `target`.
    level: f64,
    target: f64,
    /// Theme background color, shown around the screenshot below 1x.
    background: gdk::RGBA,
    /// `source` copied to the X server once: scaling it there is much faster
    /// (with glamor, on the GPU) than scaling client memory every frame.
    fast: Option<cairo::Surface>,
    /// Mirrored left to right (M) / upside down (V).
    flip_h: bool,
    flip_v: bool,
}

/// Draw mode's view rotation (Ctrl+R): the screenshot and the drawing turn
/// together around `pivot`; the pen keeps working in the rotated view.
#[derive(Default)]
struct Rotation {
    /// Radians, clockwise on screen.
    angle: f64,
    /// Ctrl+R pressed: the angle follows the mouse around `pivot`.
    following: bool,
    /// Centre of the monitor where the rotation started.
    pivot: (f64, f64),
    /// Angle of the mouse around `pivot`, and `angle`, when following began.
    mouse_start: f64,
    angle_start: f64,
}

impl Rotation {
    fn mouse_angle(&self, p: (f64, f64)) -> f64 {
        (p.1 - self.pivot.1).atan2(p.0 - self.pivot.0)
    }

    /// Screen position -> position in the unrotated drawing.
    fn to_canvas(&self, p: (f64, f64)) -> (f64, f64) {
        if self.angle == 0.0 {
            return p;
        }
        let (s, c) = (-self.angle).sin_cos();
        let (dx, dy) = (p.0 - self.pivot.0, p.1 - self.pivot.1);
        (self.pivot.0 + dx * c - dy * s, self.pivot.1 + dx * s + dy * c)
    }
}

struct State {
    mode: Mode,
    rot: Rotation,
    canvas: Canvas,
    tab_down: bool,
    /// Eraser tool selected (E).
    eraser: bool,
    /// Typing text (T); keys go to the text until Esc or a click.
    typing: bool,
    /// T pressed: the pointer picks where the text goes; a click puts it there.
    placing: Option<bool>,
    /// Pointer position in draw mode, for the size indicator.
    cursor: Option<(f64, f64)>,
    /// Background for draw mode (the raw screenshot, or the frozen zoomed view).
    screenshot: Option<cairo::ImageSurface>,
    /// `screenshot` copied to the X server, for painting it quickly.
    screenshot_fast: Option<cairo::Surface>,
    background: Background,
    zoom: Zoom,
    /// A tick callback is running to animate the zoom level / flashlight.
    animating: bool,
    /// Frame time of the last animation tick (µs), for the flashlight.
    last_tick: Option<i64>,
    flashlight: Flashlight,
    config: SharedConfig,
    /// While recording: the yellow frame and the recorded area inside it.
    recording_frame: Option<(gdk::Rectangle, gdk::Rectangle)>,
}

/// Receives the shortcuts of other actions pressed while the overlay holds the keyboard.
pub type HotkeyHandler = Rc<RefCell<Option<Box<dyn Fn(crate::Action)>>>>;

type Shared = Rc<RefCell<State>>;

#[derive(Clone)]
pub struct Overlay {
    window: gtk::Window,
    state: Shared,
    on_hotkey: HotkeyHandler,
}

impl Overlay {
    pub fn new(config: SharedConfig) -> Self {
        let state = Rc::new(RefCell::new(State {
            mode: Mode::Draw { from_zoom: false },
            rot: Rotation::default(),
            canvas: Canvas::new(),
            tab_down: false,
            eraser: false,
            typing: false,
            placing: None,
            cursor: None,
            screenshot: None,
            screenshot_fast: None,
            background: Background::Screenshot,
            zoom: Zoom {
                source: None,
                monitor: gdk::Rectangle::new(0, 0, 1, 1),
                pointer: (0.0, 0.0),
                level: 1.0,
                target: 1.0,
                background: gdk::RGBA::BLACK,
                fast: None,
                flip_h: false,
                flip_v: false,
            },
            animating: false,
            last_tick: None,
            flashlight: Flashlight::new(),
            config,
            recording_frame: None,
        }));
        let on_hotkey: HotkeyHandler = Rc::new(RefCell::new(None));

        // A popup (override-redirect) window: the WM doesn't move, decorate or
        // clamp it to one monitor, so it can span the whole root window.
        let win = gtk::Window::new(gtk::WindowType::Popup);
        win.set_title("xoomit");
        win.set_app_paintable(true);
        win.set_can_focus(true);
        win.add_events(
            gdk::EventMask::BUTTON_PRESS_MASK
                | gdk::EventMask::BUTTON_RELEASE_MASK
                | gdk::EventMask::POINTER_MOTION_MASK
                | gdk::EventMask::KEY_PRESS_MASK
                | gdk::EventMask::KEY_RELEASE_MASK
                | gdk::EventMask::SCROLL_MASK
                | gdk::EventMask::SMOOTH_SCROLL_MASK,
        );

        // Popups get no focus from the WM, so grab keyboard + pointer ourselves.
        win.connect_map_event(|w, _| {
            grab_input(w, 0);
            Propagation::Proceed
        });

        // --- painting ---
        {
            let st = state.clone();
            win.connect_draw(move |w, cr| {
                let mut s = st.borrow_mut();
                cr.set_operator(cairo::Operator::Source);
                if s.mode == Mode::Zoom {
                    let src = s.zoom.fast.as_ref().or(s.zoom.source.as_deref());
                    if let Some(src) = src {
                        paint_zoomed(cr, src, &s.zoom);
                    }
                    paint_flashlight(cr, &s);
                    return Propagation::Proceed;
                }
                let rotated = s.rot.angle != 0.0;
                if rotated {
                    // The turned picture leaves the corners bare.
                    cr.set_source_rgb(0.08, 0.08, 0.08);
                    cr.paint().ok();
                    cr.save().ok();
                    cr.set_operator(cairo::Operator::Over);
                    cr.translate(s.rot.pivot.0, s.rot.pivot.1);
                    cr.rotate(s.rot.angle);
                    cr.translate(-s.rot.pivot.0, -s.rot.pivot.1);
                }
                let shot = s.screenshot_fast.as_ref().or(s.screenshot.as_deref());
                match (s.background, shot) {
                    (Background::Screenshot, Some(shot)) => {
                        cr.set_source_surface(shot, 0.0, 0.0).ok();
                    }
                    (Background::Blackboard, _) => cr.set_source_rgb(0.0, 0.0, 0.0),
                    _ => cr.set_source_rgb(1.0, 1.0, 1.0),
                }
                cr.paint().ok();
                cr.set_operator(cairo::Operator::Over);
                let (ww, wh) = (w.allocated_width(), w.allocated_height());
                s.canvas.render(cr, ww, wh);
                if s.typing {
                    s.canvas.render_caret(cr);
                }
                if rotated {
                    cr.restore().ok();
                    cr.set_operator(cairo::Operator::Over);
                }
                if let Some(pos) = s.cursor.filter(|_| !s.typing) {
                    if s.placing.is_some() {
                        paint_text_marker(cr, &s, pos);
                    } else {
                        paint_indicator(cr, &s, pos);
                    }
                }
                Propagation::Proceed
            });
        }

        // --- mouse ---
        {
            let st = state.clone();
            win.connect_button_press_event(move |w, ev| {
                // Ignore the synthetic double/triple-click events.
                if ev.event_type() != gdk::EventType::ButtonPress {
                    return Propagation::Stop;
                }
                let mode = st.borrow().mode;
                match (mode, ev.button()) {
                    (Mode::Zoom, 1) => freeze_zoom(w, &st),
                    (Mode::Zoom, 3) => exit(w, &mut st.borrow_mut()),
                    (Mode::Draw { .. }, 1) => {
                        let mut s = st.borrow_mut();
                        // A click while the view follows the mouse just fixes the rotation.
                        if std::mem::take(&mut s.rot.following) {
                            return Propagation::Stop;
                        }
                        finish_text(&mut s);
                        let p = s.rot.to_canvas(ev.position());
                        if let Some(right) = s.placing.take() {
                            s.typing = true;
                            s.canvas.begin_text(p, right);
                            w.queue_draw();
                            return Propagation::Stop;
                        }
                        let tool = tool_for(ev.state(), s.tab_down, s.eraser);
                        s.canvas.begin(tool, p);
                        w.queue_draw();
                    }
                    // Ctrl+Shift + right button: arrow whose head follows the pointer.
                    (Mode::Draw { .. }, 3)
                        if ev.state().contains(gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::CONTROL_MASK) =>
                    {
                        let mut s = st.borrow_mut();
                        if s.rot.following {
                            return Propagation::Stop;
                        }
                        finish_text(&mut s);
                        let p = s.rot.to_canvas(ev.position());
                        s.canvas.begin(Tool::ArrowHead, p);
                        w.queue_draw();
                    }
                    (Mode::Draw { from_zoom }, 3) => {
                        finish_text(&mut st.borrow_mut());
                        leave_draw(w, &st, from_zoom);
                    }
                    _ => {}
                }
                Propagation::Stop
            });
        }
        {
            let st = state.clone();
            win.connect_motion_notify_event(move |w, ev| {
                let mut s = st.borrow_mut();
                match s.mode {
                    Mode::Zoom => {
                        s.zoom.pointer = ev.position();
                        // Zoomed out the view is centred and doesn't follow the
                        // mouse: only the flashlight needs a repaint then.
                        if s.zoom.level >= 1.0 || s.flashlight.shadow > 0.0 {
                            queue_monitor(w, &s);
                        }
                    }
                    Mode::Draw { .. } => {
                        let old = s.cursor.replace(ev.position());
                        let r = indicator_radius(&s);
                        if s.rot.following {
                            let turn = s.rot.mouse_angle(ev.position()) - s.rot.mouse_start;
                            s.rot.angle = s.rot.angle_start + turn;
                            w.queue_draw();
                        } else if s.placing.is_some() {
                            w.queue_draw();
                        } else if !s.typing
                            && (ev.state().contains(gdk::ModifierType::BUTTON1_MASK)
                            || (ev.state().contains(gdk::ModifierType::BUTTON3_MASK)
                                && s.canvas.current_tool() == Some(Tool::ArrowHead)))
                        {
                            let tool = tool_for(ev.state(), s.tab_down, s.eraser);
                            let before = (s.canvas.current_tool(), s.canvas.current_bounds());
                            let p = s.rot.to_canvas(ev.position());
                            s.canvas.update(tool, p);
                            if before.0 != Some(tool) || s.rot.angle != 0.0 {
                                w.queue_draw();
                            } else {
                                // Only what changed: the old and new shape, or the new segment.
                                for b in [before.1, s.canvas.current_bounds()].into_iter().flatten() {
                                    w.queue_draw_area(b.0, b.1, b.2, b.3);
                                }
                                for p in old.into_iter().chain(s.cursor) {
                                    queue_draw_around(w, p, r);
                                }
                            }
                        } else {
                            // Only the indicator moved: repaint just around it.
                            let r = indicator_radius(&s);
                            for p in old.into_iter().chain(s.cursor) {
                                queue_draw_around(w, p, r);
                            }
                        }
                    }
                }
                Propagation::Stop
            });
        }
        {
            let st = state.clone();
            win.connect_button_release_event(move |w, ev| {
                let mut s = st.borrow_mut();
                let arrow = ev.button() == 3 && s.canvas.current_tool() == Some(Tool::ArrowHead);
                if (ev.button() == 1 || arrow) && !s.typing && matches!(s.mode, Mode::Draw { .. }) {
                    s.canvas.end();
                    w.queue_draw();
                }
                Propagation::Stop
            });
        }
        {
            let st = state.clone();
            win.connect_scroll_event(move |w, ev| {
                // Positive = wheel up = zoom in / thicker pen.
                let step = match ev.direction() {
                    gdk::ScrollDirection::Up => 1.0,
                    gdk::ScrollDirection::Down => -1.0,
                    gdk::ScrollDirection::Smooth => -ev.delta().1,
                    _ => 0.0,
                };
                if step == 0.0 {
                    return Propagation::Stop;
                }
                let mode = st.borrow().mode;
                match mode {
                    Mode::Zoom => {
                        let flashlight = {
                            let mut s = st.borrow_mut();
                            s.zoom.pointer = ev.position();
                            s.flashlight.on
                        };
                        if flashlight {
                            // With F held the wheel sizes the light, not the zoom.
                            st.borrow_mut().flashlight.speed += FL_PUSH * step;
                            start_animation(w, &st);
                        } else {
                            zoom_by(w, &st, ZOOM_STEP.powf(step));
                        }
                    }
                    Mode::Draw { .. } => {
                        let mut s = st.borrow_mut();
                        let tool = current_tool(&s);
                        s.canvas.resize(tool, step);
                        s.cursor = Some(ev.position());
                        w.queue_draw();
                    }
                }
                Propagation::Stop
            });
        }

        // --- keyboard ---
        // Input method for typed text: turns dead keys into accents (´ + a = á).
        let im = gtk::IMContextSimple::new();
        win.connect_realize({
            let im = im.clone();
            move |w| im.set_client_window(w.window().as_ref())
        });
        {
            let st = state.clone();
            let w = win.clone();
            im.connect_commit(move |_, text| {
                let mut s = st.borrow_mut();
                if s.typing {
                    text.chars().filter(|c| !c.is_control()).for_each(|c| s.canvas.type_char(c));
                    w.queue_draw();
                }
            });
        }
        {
            let st = state.clone();
            let on_hotkey = on_hotkey.clone();
            win.connect_key_press_event(move |w, ev| {
                let key = ev.keyval();
                let ctrl = ev.state().contains(gdk::ModifierType::CONTROL_MASK);
                let ch = key.to_unicode().map(|c| c.to_ascii_lowercase());
                let mode = st.borrow().mode;

                // While we hold the keyboard grab the global hotkeys don't
                // fire, so they are handled here too.
                let (zoom_key, draw_key) = {
                    let s = st.borrow();
                    let c = s.config.borrow();
                    (config::matches(&c.zoom_hotkey, ev), config::matches(&c.draw_hotkey, ev))
                };
                if zoom_key {
                    exit(w, &mut st.borrow_mut());
                    return Propagation::Stop;
                }
                let other = {
                    let s = st.borrow();
                    let c = s.config.borrow();
                    [crate::Action::Record, crate::Action::RecordRegion, crate::Action::LiveZoom]
                        .into_iter()
                        .find(|a| config::matches(&c.hotkey(*a), ev))
                };
                if let Some(action) = other {
                    let on_hotkey = on_hotkey.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(f) = on_hotkey.borrow().as_ref() {
                            f(action);
                        }
                    });
                    return Propagation::Stop;
                }
                if draw_key {
                    if mode == Mode::Zoom {
                        freeze_zoom(w, &st);
                    } else {
                        let mut s = st.borrow_mut();
                        finish_text(&mut s);
                        exit(w, &mut s);
                    }
                    return Propagation::Stop;
                }

                if mode == Mode::Zoom {
                    match key {
                        k::Escape => exit(w, &mut st.borrow_mut()),
                        k::Up | k::KP_Add | k::plus => zoom_by(w, &st, ZOOM_STEP),
                        k::Down | k::KP_Subtract | k::minus => zoom_by(w, &st, 1.0 / ZOOM_STEP),
                        // Boards: the whole screen white / black, to draw on.
                        k::w | k::W | k::k | k::K if !ctrl => {
                            let board = if key == k::w || key == k::W {
                                Background::Whiteboard
                            } else {
                                Background::Blackboard
                            };
                            freeze_zoom(w, &st);
                            st.borrow_mut().background = board;
                            w.queue_draw();
                        }
                        k::m | k::M if !ctrl => {
                            let mut s = st.borrow_mut();
                            s.zoom.flip_h = !s.zoom.flip_h;
                            w.queue_draw();
                        }
                        k::v | k::V if !ctrl => {
                            let mut s = st.borrow_mut();
                            s.zoom.flip_v = !s.zoom.flip_v;
                            w.queue_draw();
                        }
                        // Key repeat sends more presses: only the first one counts.
                        k::f | k::F if !ctrl && !st.borrow().flashlight.f_down => {
                            let toggle = st.borrow().config.borrow().flashlight_toggle;
                            let mut s = st.borrow_mut();
                            s.flashlight.f_down = true;
                            s.flashlight.on = if toggle { !s.flashlight.on } else { true };
                            drop(s);
                            start_animation(w, &st);
                        }
                        _ => {}
                    }
                    return Propagation::Stop;
                }

                let mut s = st.borrow_mut();
                if s.typing && !ctrl {
                    match key {
                        // Like ZoomIt: Esc only ends the text.
                        k::Escape => finish_text(&mut s),
                        k::Return | k::KP_Enter => s.canvas.type_char('\n'),
                        k::BackSpace => s.canvas.backspace(),
                        _ => {
                            // The commit handler borrows the state.
                            drop(s);
                            im.filter_keypress(ev);
                            return Propagation::Stop;
                        }
                    }
                    w.queue_draw();
                    return Propagation::Stop;
                }
                // Ctrl+something while typing: keep the text, then handle the shortcut.
                finish_text(&mut s);

                // Esc while choosing where the text goes only cancels that.
                if key == k::Escape && s.placing.take().is_some() {
                    w.queue_draw();
                    return Propagation::Stop;
                }
                // Esc always closes everything, even when drawing on a zoom.
                if key == k::Escape {
                    exit(w, &mut s);
                    return Propagation::Stop;
                }
                if key == k::Tab {
                    s.tab_down = true;
                    return Propagation::Stop; // don't let GTK move focus
                }

                match ch {
                    // Ctrl+R: the view turns with the mouse until Ctrl+R or a click.
                    // Ctrl+Shift+R: back to upright.
                    Some('r') if ctrl => {
                        if ev.state().contains(gdk::ModifierType::SHIFT_MASK) {
                            s.rot = Rotation::default();
                        } else if s.rot.following {
                            s.rot.following = false;
                        } else {
                            let pos = s.cursor.or_else(pointer_position).unwrap_or((0.0, 0.0));
                            if s.rot.angle == 0.0 {
                                s.rot.pivot = monitor_center(pos);
                            }
                            s.rot.following = true;
                            s.rot.angle_start = s.rot.angle;
                            s.rot.mouse_start = s.rot.mouse_angle(pos);
                        }
                    }
                    Some('z') if ctrl => s.canvas.undo(),
                    Some('y') if ctrl => s.canvas.redo(),
                    Some('e') => s.eraser = !s.eraser,
                    Some('t') => {
                        im.reset();
                        start_text(&mut s, ctrl);
                    }
                    _ if key == k::Delete || key == k::KP_Delete => s.canvas.clear(),
                    Some('w') => s.background = toggle_bg(s.background, Background::Whiteboard),
                    Some('k') => s.background = toggle_bg(s.background, Background::Blackboard),
                    Some('r') => pick_color(&mut s, canvas::RED),
                    Some('g') => pick_color(&mut s, canvas::GREEN),
                    Some('b') => pick_color(&mut s, canvas::BLUE),
                    Some('o') => pick_color(&mut s, canvas::ORANGE),
                    Some('y') => pick_color(&mut s, canvas::YELLOW),
                    Some('p') => pick_color(&mut s, canvas::PINK),
                    _ => return Propagation::Proceed,
                }
                w.queue_draw();
                Propagation::Stop
            });
        }
        {
            let st = state.clone();
            win.connect_key_release_event(move |w, ev| {
                let key = ev.keyval();
                if key == k::Tab {
                    st.borrow_mut().tab_down = false;
                }
                if key == k::f || key == k::F {
                    let toggle = st.borrow().config.borrow().flashlight_toggle;
                    let mut s = st.borrow_mut();
                    s.flashlight.f_down = false;
                    // In toggle mode releasing F changes nothing.
                    if !toggle && std::mem::replace(&mut s.flashlight.on, false) {
                        drop(s);
                        start_animation(w, &st);
                    }
                }
                Propagation::Stop
            });
        }

        Self { window: win, state, on_hotkey }
    }

    /// Who handles the recording shortcuts while the overlay has the keyboard.
    pub fn set_hotkey_handler(&self, f: impl Fn(crate::Action) + 'static) {
        *self.on_hotkey.borrow_mut() = Some(Box::new(f));
    }

    /// The recording frame to keep out of screenshots, or None.
    pub fn set_recording_frame(&self, frame: Option<(gdk::Rectangle, gdk::Rectangle)>) {
        self.state.borrow_mut().recording_frame = frame;
    }

    pub fn close(&self) {
        if self.window.is_visible() {
            let mut s = self.state.borrow_mut();
            finish_text(&mut s);
            exit(&self.window, &mut s);
        }
    }

    /// Ctrl+2: draw directly on a screenshot.
    pub fn toggle_draw(&self) {
        if self.window.is_visible() {
            exit(&self.window, &mut self.state.borrow_mut());
            return;
        }
        let Some((shot, w, h)) = capture_screen() else {
            eprintln!("xoomit: could not capture the screen");
            return;
        };
        if let Some((frame, inner)) = self.state.borrow().recording_frame {
            hide_frame(&shot, frame, inner);
        }
        {
            let mut s = self.state.borrow_mut();
            apply_config(&mut s);
            s.rot = Rotation::default();
            s.mode = Mode::Draw { from_zoom: false };
            s.screenshot = Some(shot);
            s.background = Background::Screenshot;
            s.cursor = pointer_position();
        }
        self.show(w, h);
        {
            let mut s = self.state.borrow_mut();
            s.screenshot_fast = s.screenshot.as_ref().and_then(|i| upload(&self.window, i));
        }
        update_cursor(&self.window, &self.state.borrow());
    }

    /// Ctrl+1: magnify the monitor under the pointer.
    pub fn toggle_zoom(&self) {
        if self.window.is_visible() {
            exit(&self.window, &mut self.state.borrow_mut());
            return;
        }
        self.open_zoom(None);
    }

    /// Still zoom straight at `level`, without animation (coming from the
    /// live zoom, so the view does not jump); `draw`: frozen, ready to draw.
    pub fn zoom_at(&self, level: f64, draw: bool) {
        if self.window.is_visible() {
            return;
        }
        self.open_zoom(Some(level.clamp(ZOOM_MIN, ZOOM_MAX)));
        if draw && self.window.is_visible() {
            freeze_zoom(&self.window, &self.state);
        }
    }

    /// Level of the still zoom, if it is on screen.
    pub fn zoom_level(&self) -> Option<f64> {
        let s = self.state.borrow();
        (self.window.is_visible() && s.mode == Mode::Zoom).then_some(s.zoom.level)
    }

    fn open_zoom(&self, level: Option<f64>) {
        let Some((shot, w, h)) = capture_screen() else {
            eprintln!("xoomit: could not capture the screen");
            return;
        };
        if let Some((frame, inner)) = self.state.borrow().recording_frame {
            hide_frame(&shot, frame, inner);
        }
        let (px, py) = pointer_position().unwrap_or((w as f64 / 2.0, h as f64 / 2.0));
        let monitor = gdk::Display::default()
            .and_then(|d| d.monitor_at_point(px as i32, py as i32))
            .map(|m| m.geometry())
            .unwrap_or_else(|| gdk::Rectangle::new(0, 0, w, h));
        {
            let mut s = self.state.borrow_mut();
            apply_config(&mut s);
            let start = level.unwrap_or(s.config.borrow().zoom_start);
            s.mode = Mode::Zoom;
            s.zoom = Zoom {
                source: Some(shot),
                monitor,
                pointer: (px, py),
                level: if level.is_some() { start } else { 1.0 },
                target: start,
                background: theme_background(&self.window),
                fast: None,
                flip_h: false,
                flip_v: false,
            };
        }
        self.show(w, h);
        {
            let mut s = self.state.borrow_mut();
            s.zoom.fast = s.zoom.source.as_ref().and_then(|i| upload(&self.window, i));
        }
        update_cursor(&self.window, &self.state.borrow());
        start_animation(&self.window, &self.state);
    }

    pub fn is_active(&self) -> bool {
        self.window.is_visible()
    }

    fn show(&self, w: i32, h: i32) {
        // Re-read the size every time in case monitors changed.
        self.window.move_(0, 0);
        self.window.resize(w, h);
        self.window.show_all();
    }
}

/// Paints `src` with the zoom's monitor magnified. ZoomIt-style panning: the
/// pointer's relative position inside the monitor picks the same relative
/// position of the magnified image, so moving to an edge reveals that edge.
fn paint_zoomed(cr: &cairo::Context, src: &cairo::Surface, z: &Zoom) {
    let m = &z.monitor;
    let (mx, my) = (m.x() as f64, m.y() as f64);
    let (mw, mh) = (m.width() as f64, m.height() as f64);

    // Other monitors keep showing the plain screenshot (only painted where
    // they are, and usually clipped away: zoom redraws just its monitor).
    cr.save().ok();
    cr.rectangle(-1e5, -1e5, 2e5, 2e5);
    cr.rectangle(mx, my, mw, mh);
    cr.set_fill_rule(cairo::FillRule::EvenOdd);
    cr.set_source_surface(src, 0.0, 0.0).ok();
    cr.fill().ok();
    cr.restore().ok();
    // Zoomed in, the point under the pointer stays under it; zoomed out, the
    // screenshot stays centred. Both are the plain screenshot at 1x.
    let (mut px, mut py) = if z.level >= 1.0 {
        (z.pointer.0.clamp(mx, mx + mw), z.pointer.1.clamp(my, my + mh))
    } else {
        (mx + mw / 2.0, my + mh / 2.0)
    };
    // Mirrored, moving the mouse to an edge still reveals the edge you see there.
    if z.flip_h {
        px = 2.0 * mx + mw - px;
    }
    if z.flip_v {
        py = 2.0 * my + mh - py;
    }
    let keep = 1.0 - 1.0 / z.level;
    // Top-left corner of the visible region, in screenshot coordinates.
    let (ox, oy) = (mx + (px - mx) * keep, my + (py - my) * keep);

    cr.save().ok();
    cr.rectangle(mx, my, mw, mh);
    cr.clip();
    if z.level < 1.0 {
        let bg = &z.background;
        cr.set_source_rgb(bg.red(), bg.green(), bg.blue());
        cr.paint().ok();
    }
    if z.flip_h || z.flip_v {
        let (cx, cy) = (mx + mw / 2.0, my + mh / 2.0);
        cr.translate(cx, cy);
        cr.scale(if z.flip_h { -1.0 } else { 1.0 }, if z.flip_v { -1.0 } else { 1.0 });
        cr.translate(-cx, -cy);
    }
    cr.translate(mx, my);
    cr.scale(z.level, z.level);
    cr.translate(-ox, -oy);
    cr.set_source_surface(src, 0.0, 0.0).ok();
    // Enlarging, bilinear is as smooth as "good" and much cheaper; shrinking
    // needs "good" to avoid shimmering.
    let filter = if z.level >= 1.0 { cairo::Filter::Bilinear } else { cairo::Filter::Good };
    cr.source().set_filter(filter);
    // Only this monitor's part of the screenshot (zoomed out, the rest is
    // the background, not the neighbouring monitor).
    cr.rectangle(mx, my, mw, mh);
    cr.fill().ok();
    cr.restore().ok();
}

fn zoom_by(w: &gtk::Window, st: &Shared, factor: f64) {
    {
        let z = &mut st.borrow_mut().zoom;
        let next = (z.target * factor).clamp(ZOOM_MIN, ZOOM_MAX);
        // Crossing 1x stops at 1x first: the untouched screen is easy to get back to.
        let crosses = (z.target - 1.0) * (next - 1.0) < 0.0;
        z.target = if crosses { 1.0 } else { next };
    }
    start_animation(w, st);
}

/// Animates, one step per frame, until everything settles: `zoom.level`
/// towards `zoom.target`, and the flashlight's darkness and radius.
fn start_animation(w: &gtk::Window, st: &Shared) {
    {
        let mut s = st.borrow_mut();
        if !s.config.borrow().zoom_animate {
            s.zoom.level = s.zoom.target;
        }
        queue_monitor(w, &s);
        if s.zoom.level == s.zoom.target && s.flashlight.settled() {
            return;
        }
    }
    if std::mem::replace(&mut st.borrow_mut().animating, true) {
        return; // already running
    }
    st.borrow_mut().last_tick = None;
    let st = st.clone();
    w.add_tick_callback(move |w, clock| {
        let mut s = st.borrow_mut();
        if s.mode != Mode::Zoom || !w.is_visible() {
            s.animating = false;
            return glib::ControlFlow::Break;
        }
        let now = clock.frame_time();
        let dt = s.last_tick.map_or(1.0 / 60.0, |t| ((now - t) as f64 / 1e6).clamp(0.0, 0.1));
        s.last_tick = Some(now);

        let z = &mut s.zoom;
        if z.level != z.target {
            // Ease in log space so zooming in and out feel the same.
            let (cur, tgt) = (z.level.ln(), z.target.ln());
            let next = cur + (tgt - cur) * 0.3;
            z.level = if (tgt - next).abs() < 0.002 { z.target } else { next.exp() };
        }

        s.flashlight.animate(dt);

        queue_monitor(w, &s);
        if s.zoom.level == s.zoom.target && s.flashlight.settled() {
            s.animating = false;
            glib::ControlFlow::Break
        } else {
            glib::ControlFlow::Continue
        }
    });
}

/// Darkens everything except a circle around the pointer. Hard edge, like boomer.
fn paint_flashlight(cr: &cairo::Context, s: &State) {
    let fl = &s.flashlight;
    if fl.shadow <= 0.0 {
        return;
    }
    let (x, y) = s.zoom.pointer;
    cr.save().ok();
    cr.set_operator(cairo::Operator::Over);
    cr.new_path();
    let m = &s.zoom.monitor;
    cr.rectangle(m.x() as f64, m.y() as f64, m.width() as f64, m.height() as f64);
    cr.new_sub_path();
    cr.arc(x, y, fl.radius * s.zoom.level, 0.0, 2.0 * std::f64::consts::PI);
    cr.set_fill_rule(cairo::FillRule::EvenOdd);
    cr.set_source_rgba(0.0, 0.0, 0.0, fl.shadow);
    cr.fill().ok();
    cr.restore().ok();
}

/// Zoom only changes its own monitor: repaint just that.
fn queue_monitor(w: &gtk::Window, s: &State) {
    if s.mode == Mode::Zoom {
        let m = &s.zoom.monitor;
        w.queue_draw_area(m.x(), m.y(), m.width(), m.height());
    } else {
        w.queue_draw();
    }
}

/// Copies an image to the X server, next to the window, so painting it
/// (and scaling it) is done there instead of in our memory.
fn upload(w: &gtk::Window, img: &cairo::ImageSurface) -> Option<cairo::Surface> {
    let gw = w.window()?;
    let surf = gw.create_similar_surface(cairo::Content::Color, img.width(), img.height())?;
    let cr = cairo::Context::new(&surf).ok()?;
    cr.set_operator(cairo::Operator::Source);
    cr.set_source_surface(img, 0.0, 0.0).ok()?;
    cr.paint().ok()?;
    drop(cr);
    surf.flush();
    Some(surf)
}

/// The GTK theme's window background (Arc-Dark: #383c4a), for zooming out.
fn theme_background(w: &gtk::Window) -> gdk::RGBA {
    let ctx = w.style_context();
    ctx.lookup_color("theme_bg_color")
        .or_else(|| ctx.lookup_color("bg_color"))
        .unwrap_or_else(|| gdk::RGBA::new(0.22, 0.235, 0.29, 1.0))
}

/// Left click while zoomed: bake the current view into a new screenshot and
/// start drawing on it.
fn freeze_zoom(w: &gtk::Window, st: &Shared) {
    let mut s = st.borrow_mut();
    let Some(src) = s.zoom.source.as_ref() else { return };
    let frozen = cairo::ImageSurface::create(cairo::Format::Rgb24, src.width(), src.height())
        .ok()
        .and_then(|surf| {
            let cr = cairo::Context::new(&surf).ok()?;
            cr.set_operator(cairo::Operator::Source);
            paint_zoomed(&cr, src, &s.zoom);
            drop(cr);
            surf.flush();
            Some(surf)
        });
    let Some(frozen) = frozen else {
        eprintln!("xoomit: could not freeze the zoomed view");
        return;
    };
    s.zoom.target = s.zoom.level; // stop any running animation where it is
    s.screenshot_fast = upload(w, &frozen);
    s.screenshot = Some(frozen);
    s.background = Background::Screenshot;
    s.mode = Mode::Draw { from_zoom: true };
    s.rot = Rotation::default();
    s.cursor = pointer_position();
    update_cursor(w, &s);
    w.queue_draw();
}

/// Right click in draw mode: back to the zoom if we came from there,
/// otherwise close.
fn leave_draw(w: &gtk::Window, st: &Shared, from_zoom: bool) {
    let mut s = st.borrow_mut();
    if !from_zoom {
        exit(w, &mut s);
        return;
    }
    s.canvas.clear();
    s.rot = Rotation::default();
    s.tab_down = false;
    s.typing = false;
    s.placing = None;
    s.screenshot = None;
    s.screenshot_fast = None;
    s.mode = Mode::Zoom;
    s.cursor = None;
    if let Some(p) = pointer_position() {
        s.zoom.pointer = p;
    }
    update_cursor(w, &s);
    w.queue_draw();
}

/// Copies the whole root window (all monitors) into an image surface.
pub(crate) fn capture_screen() -> Option<(cairo::ImageSurface, i32, i32)> {
    let root = gdk::Screen::default()?.root_window()?;
    let (w, h) = (root.width(), root.height());
    let surface = cairo::ImageSurface::create(cairo::Format::Rgb24, w, h).ok()?;
    {
        let cr = cairo::Context::new(&surface).ok()?;
        cr.set_source_window(&root, 0.0, 0.0);
        // cairo keeps a copy of the root window after reading it once and can't
        // know that other programs draw there: without dropping that copy every
        // capture would be the first one again.
        let screen = cairo::SurfacePattern::try_from(cr.source()).ok()?.surface().ok()?;
        screen.flush(); // drops the copy (mark_dirty needs it gone)
        screen.mark_dirty();
        cr.paint().ok()?;
    }
    surface.flush();
    Some((surface, w, h))
}

/// Paints over the recording frame in a screenshot with the edge pixels of
/// the recorded area, so zooming near the edge doesn't pull yellow into the video.
fn hide_frame(shot: &cairo::ImageSurface, frame: gdk::Rectangle, inner: gdk::Rectangle) {
    let Ok(copy) = cairo::ImageSurface::create(cairo::Format::Rgb24, inner.width(), inner.height()) else {
        return;
    };
    let ok = cairo::Context::new(&copy).and_then(|cr| {
        cr.set_source_surface(shot, -inner.x() as f64, -inner.y() as f64)?;
        cr.paint()
    });
    if ok.is_err() {
        return;
    }
    let Ok(cr) = cairo::Context::new(shot) else { return };
    let r = |r: &gdk::Rectangle| cr.rectangle(r.x() as f64, r.y() as f64, r.width() as f64, r.height() as f64);
    r(&frame);
    r(&inner);
    cr.set_fill_rule(cairo::FillRule::EvenOdd);
    cr.clip();
    if cr.set_source_surface(&copy, inner.x() as f64, inner.y() as f64).is_ok() {
        cr.source().set_extend(cairo::Extend::Pad);
        cr.paint().ok();
    }
    drop(cr);
    shot.flush();
}

/// Centre of the monitor under `p` (root window coordinates).
fn monitor_center(p: (f64, f64)) -> (f64, f64) {
    gdk::Display::default()
        .and_then(|d| d.monitor_at_point(p.0 as i32, p.1 as i32))
        .map(|m| m.geometry())
        .map(|g| (g.x() as f64 + g.width() as f64 / 2.0, g.y() as f64 + g.height() as f64 / 2.0))
        .unwrap_or(p)
}

/// Pointer position in root window coordinates.
pub(crate) fn pointer_position() -> Option<(f64, f64)> {
    let pointer = gdk::Display::default()?.default_seat()?.pointer()?;
    let (_, x, y) = pointer.position();
    Some((x as f64, y as f64))
}

/// Grabs keyboard and pointer for our window. Right after the hotkey its own
/// passive grab may still be active (until the key is released), so retry
/// for a short while instead of failing.
pub(crate) fn grab_input(w: &gtk::Window, attempt: u32) {
    const MAX_ATTEMPTS: u32 = 40; // 40 * 25 ms = 1 s

    let (Some(gw), Some(display)) = (w.window(), gdk::Display::default()) else {
        return;
    };
    let Some(seat) = display.default_seat() else { return };
    // No grab cursor: the window's own cursor (see `update_cursor`) is used.
    let status = seat.grab(&gw, gdk::SeatCapabilities::ALL, false, None, None, None);
    if status == gdk::GrabStatus::Success {
        return;
    }
    if attempt >= MAX_ATTEMPTS {
        eprintln!("xoomit: could not grab keyboard/pointer: {status:?}");
        return;
    }
    let w = w.clone();
    glib::timeout_add_local_once(Duration::from_millis(25), move || {
        if w.is_visible() {
            grab_input(&w, attempt + 1);
        }
    });
}

/// Closes the overlay. The drawing and the screenshots are discarded, like ZoomIt.
fn exit(w: &gtk::Window, s: &mut State) {
    if let Some(seat) = gdk::Display::default().and_then(|d| d.default_seat()) {
        seat.ungrab();
    }
    s.canvas.clear();
    s.rot = Rotation::default();
    s.tab_down = false;
    s.eraser = false;
    s.typing = false;
    s.placing = None;
    s.cursor = None;
    s.screenshot = None;
    s.screenshot_fast = None;
    s.zoom.source = None;
    s.zoom.fast = None;
    s.background = Background::Screenshot;
    s.flashlight.on = false;
    s.flashlight.f_down = false;
    s.flashlight.shadow = 0.0;
    s.flashlight.speed = 0.0;
    w.hide();
}

/// Every session starts with the color, sizes and font from the settings.
fn apply_config(s: &mut State) {
    let c = s.config.borrow().clone();
    s.canvas.color = canvas::color_by_id(&c.color).unwrap_or(canvas::RED);
    s.canvas.width = c.pen_width;
    s.canvas.eraser_size = c.eraser_size;
    let desc = gtk::pango::FontDescription::from_string(&c.font);
    s.canvas.font = canvas::Font {
        family: desc.family().map(|f| f.to_string()).unwrap_or_else(|| "Sans".into()),
        bold: desc.weight() >= gtk::pango::Weight::Semibold,
        italic: desc.style() != gtk::pango::Style::Normal,
    };
    let size = desc.size() as f64 / gtk::pango::SCALE as f64;
    s.canvas.font_size = if size > 0.0 { size.clamp(8.0, 300.0) } else { 36.0 };
}

/// Pressing W (or K) once switches to that board, pressing it again goes back
/// to the screenshot.
fn toggle_bg(current: Background, wanted: Background) -> Background {
    if current == wanted {
        Background::Screenshot
    } else {
        wanted
    }
}

/// T: the pointer chooses where the text goes; the click starts it.
fn start_text(s: &mut State, right: bool) {
    s.eraser = false;
    s.placing = Some(right);
    if s.cursor.is_none() {
        s.cursor = pointer_position();
    }
}

/// While choosing where the text goes: a caret at the pointer, as tall as the text.
fn paint_text_marker(cr: &cairo::Context, s: &State, (x, y): (f64, f64)) {
    let size = s.canvas.size_for(Tool::Text);
    let (r, g, b, a) = s.canvas.color;
    cr.save().ok();
    cr.set_source_rgba(r, g, b, a);
    cr.set_line_width((size / 14.0).max(2.0));
    cr.move_to(x, y);
    cr.line_to(x, y + size * 1.15);
    cr.stroke().ok();
    cr.restore().ok();
}

/// Commits the text being typed (empty text is dropped).
fn finish_text(s: &mut State) {
    if std::mem::take(&mut s.typing) {
        s.canvas.end();
    }
}

/// Tool whose size the mouse wheel changes.
fn current_tool(s: &State) -> Tool {
    if s.typing || s.placing.is_some() {
        Tool::Text
    } else if s.eraser {
        Tool::Eraser
    } else {
        Tool::Pen
    }
}

/// Picking a color also leaves the eraser.
fn pick_color(s: &mut State, color: canvas::Rgba) {
    s.canvas.color = color;
    s.eraser = false;
}

/// Zoom mode shows a crosshair; draw mode hides the pointer and paints the
/// size indicator instead.
fn update_cursor(w: &gtk::Window, s: &State) {
    let (Some(gw), Some(display)) = (w.window(), gdk::Display::default()) else {
        return;
    };
    let name = if s.mode == Mode::Zoom { "crosshair" } else { "none" };
    gw.set_cursor(gdk::Cursor::from_name(&display, name).as_ref());
}

/// Radius of the indicator circle, in pixels.
fn indicator_radius(s: &State) -> f64 {
    (s.canvas.size_for(current_tool(s)) / 2.0).max(2.0)
}

/// Eraser: outlined circle of its radius. Pen and shapes: a dot of the
/// current color and width, so the wheel shows the size it is setting.
fn paint_indicator(cr: &cairo::Context, s: &State, (x, y): (f64, f64)) {
    let r = indicator_radius(s);
    cr.save().ok();
    cr.new_path();
    cr.arc(x, y, r, 0.0, 2.0 * std::f64::consts::PI);
    if !s.eraser {
        let (red, g, b, a) = s.canvas.color;
        cr.set_source_rgba(red, g, b, a);
        cr.fill_preserve().ok();
    }
    // Dark halo + light line: visible on any background.
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.8);
    cr.set_line_width(3.0);
    cr.stroke_preserve().ok();
    cr.set_source_rgba(1.0, 1.0, 1.0, 0.95);
    cr.set_line_width(1.2);
    cr.stroke().ok();
    cr.restore().ok();
}

fn queue_draw_around(w: &gtk::Window, (x, y): (f64, f64), r: f64) {
    let r = r + 3.0;
    w.queue_draw_area(
        (x - r).floor() as i32,
        (y - r).floor() as i32,
        (2.0 * r).ceil() as i32 + 1,
        (2.0 * r).ceil() as i32 + 1,
    );
}

/// ZoomIt-style modifiers: Shift = line, Ctrl = rectangle, Tab = ellipse.
fn tool_for(mods: gdk::ModifierType, tab_down: bool, eraser: bool) -> Tool {
    if eraser {
        Tool::Eraser
    } else if tab_down {
        Tool::Ellipse
    } else if mods.contains(gdk::ModifierType::BUTTON3_MASK) {
        // Only an arrow drag (Ctrl+Shift + right button) can start with this button.
        Tool::ArrowHead
    } else if mods.contains(gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::CONTROL_MASK) {
        Tool::Arrow
    } else if mods.contains(gdk::ModifierType::SHIFT_MASK) {
        Tool::Line
    } else if mods.contains(gdk::ModifierType::CONTROL_MASK) {
        Tool::Rect
    } else {
        Tool::Pen
    }
}
