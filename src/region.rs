// xoomit - On-screen zoom and annotation tool for X11
// Copyright (C) 2026 Sara01-s
//
// This program is free software; you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation; either version 2 of the License, or
// (at your option) any later version.

//! Area picker for Ctrl+Shift+5. Shows a frozen, darkened copy of the
//! screen; dragging lights up the area to record. A click without dragging
//! picks the whole monitor under the pointer, Esc or right click cancels.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::gdk::{self, keys::constants as k};
use gtk::glib::Propagation;
use gtk::prelude::*;

use crate::i18n::tr;
use crate::overlay;
use crate::recorder::YELLOW;

/// Drags smaller than this (in either direction) count as a click.
const MIN_DRAG: i32 = 8;

struct Picker {
    shot: cairo::ImageSurface,
    start: Option<(f64, f64)>,
    end: (f64, f64),
    done: Option<Box<dyn FnOnce(Option<gdk::Rectangle>)>>,
}

/// Lets the user pick an area, then calls `done` with it (root window
/// coordinates), or with None if they cancelled.
pub fn select(done: impl FnOnce(Option<gdk::Rectangle>) + 'static) {
    let Some((shot, w, h)) = overlay::capture_screen() else {
        done(None);
        return;
    };
    let pointer = overlay::pointer_position().unwrap_or((w as f64 / 2.0, h as f64 / 2.0));
    let st = Rc::new(RefCell::new(Picker { shot, start: None, end: pointer, done: Some(Box::new(done)) }));

    let win = gtk::Window::new(gtk::WindowType::Popup);
    win.set_title("xoomit");
    win.set_app_paintable(true);
    win.add_events(
        gdk::EventMask::BUTTON_PRESS_MASK
            | gdk::EventMask::BUTTON_RELEASE_MASK
            | gdk::EventMask::POINTER_MOTION_MASK
            | gdk::EventMask::KEY_PRESS_MASK,
    );
    win.connect_map_event(|w, _| {
        overlay::grab_input(w, 0);
        if let (Some(gw), Some(d)) = (w.window(), gdk::Display::default()) {
            gw.set_cursor(gdk::Cursor::from_name(&d, "crosshair").as_ref());
        }
        Propagation::Proceed
    });

    {
        let st = st.clone();
        win.connect_draw(move |_, cr| {
            paint(cr, &st.borrow());
            Propagation::Stop
        });
    }
    {
        let st = st.clone();
        win.connect_button_press_event(move |w, ev| {
            match ev.button() {
                1 => {
                    let mut s = st.borrow_mut();
                    s.start = Some(ev.position());
                    s.end = ev.position();
                    w.queue_draw();
                }
                3 => finish(w, &st, None),
                _ => {}
            }
            Propagation::Stop
        });
    }
    {
        let st = st.clone();
        win.connect_motion_notify_event(move |w, ev| {
            st.borrow_mut().end = ev.position();
            w.queue_draw();
            Propagation::Stop
        });
    }
    {
        let st = st.clone();
        win.connect_button_release_event(move |w, ev| {
            if ev.button() != 1 {
                return Propagation::Stop;
            }
            let picked = {
                let mut s = st.borrow_mut();
                s.end = ev.position();
                match selection(&s) {
                    Some(r) if r.width() >= MIN_DRAG && r.height() >= MIN_DRAG => Some(r),
                    // A click: the monitor under the pointer.
                    _ => monitor_at(s.end),
                }
            };
            finish(w, &st, picked);
            Propagation::Stop
        });
    }
    {
        let st = st.clone();
        win.connect_key_press_event(move |w, ev| {
            if ev.keyval() == k::Escape {
                finish(w, &st, None);
            }
            Propagation::Stop
        });
    }

    win.move_(0, 0);
    win.resize(w, h);
    win.show_all();
}

/// Closes the picker and reports the result.
fn finish(w: &gtk::Window, st: &Rc<RefCell<Picker>>, picked: Option<gdk::Rectangle>) {
    let Some(done) = st.borrow_mut().done.take() else { return };
    if let Some(seat) = gdk::Display::default().and_then(|d| d.default_seat()) {
        seat.ungrab();
    }
    // SAFETY: nothing else keeps this window.
    unsafe { w.destroy() };
    done(picked);
}

/// The dragged rectangle, if a drag started.
fn selection(s: &Picker) -> Option<gdk::Rectangle> {
    let (x0, y0) = s.start?;
    let (x1, y1) = s.end;
    let (l, t) = (x0.min(x1).round() as i32, y0.min(y1).round() as i32);
    let (r, b) = (x0.max(x1).round() as i32, y0.max(y1).round() as i32);
    Some(gdk::Rectangle::new(l, t, r - l, b - t))
}

fn monitor_at((x, y): (f64, f64)) -> Option<gdk::Rectangle> {
    gdk::Display::default()?.monitor_at_point(x as i32, y as i32).map(|m| m.geometry())
}

fn paint(cr: &cairo::Context, s: &Picker) {
    cr.set_source_surface(&s.shot, 0.0, 0.0).ok();
    cr.paint().ok();

    // Darken everything but the selection (or the monitor a click would pick).
    let sel = selection(s).filter(|r| r.width() >= MIN_DRAG && r.height() >= MIN_DRAG);
    let lit = sel.or_else(|| monitor_at(s.end));
    cr.rectangle(0.0, 0.0, s.shot.width() as f64, s.shot.height() as f64);
    if let Some(r) = &lit {
        cr.rectangle(r.x() as f64, r.y() as f64, r.width() as f64, r.height() as f64);
    }
    cr.set_fill_rule(cairo::FillRule::EvenOdd);
    cr.set_source_rgba(0.0, 0.0, 0.0, 0.5);
    cr.fill().ok();

    let (yr, yg, yb) = YELLOW;
    if let Some(r) = &sel {
        cr.rectangle(r.x() as f64 - 1.0, r.y() as f64 - 1.0, r.width() as f64 + 2.0, r.height() as f64 + 2.0);
        cr.set_source_rgb(yr, yg, yb);
        cr.set_line_width(2.0);
        cr.stroke().ok();
        // Size, just under the bottom-right corner.
        let text = format!("{} × {}", r.width(), r.height());
        label(cr, &text, (r.x() + r.width()) as f64, (r.y() + r.height()) as f64 + 8.0, 1.0, 14.0);
    } else if let Some(m) = monitor_at(s.end) {
        // No drag yet: explain what to do, in the middle of this monitor.
        let mut y = m.y() as f64 + m.height() as f64 / 2.0 - 30.0;
        for line in tr("record.select_hint").lines() {
            label(cr, line, m.x() as f64 + m.width() as f64 / 2.0, y, 0.5, 20.0);
            y += 42.0;
        }
    }
}

/// White text on a dark rounded box. `align`: 0 = starts at `x`, 0.5 =
/// centred on it, 1 = ends at it.
fn label(cr: &cairo::Context, text: &str, x: f64, y: f64, align: f64, size: f64) {
    cr.save().ok();
    cr.select_font_face("Sans", cairo::FontSlant::Normal, cairo::FontWeight::Bold);
    cr.set_font_size(size);
    let Ok(ext) = cr.text_extents(text) else { return };
    let (pad_x, pad_y) = (10.0, 6.0);
    let (w, h) = (ext.x_advance() + 2.0 * pad_x, size + 2.0 * pad_y);
    let left = x - w * align;
    rounded(cr, left, y, w, h, 5.0);
    cr.set_source_rgba(0.1, 0.1, 0.1, 0.85);
    cr.fill().ok();
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.move_to(left + pad_x, y + pad_y + size * 0.82);
    cr.show_text(text).ok();
    cr.restore().ok();
}

fn rounded(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::PI;
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -PI / 2.0, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, PI / 2.0);
    cr.arc(x + r, y + h - r, r, PI / 2.0, PI);
    cr.arc(x + r, y + r, r, PI, 1.5 * PI);
    cr.close_path();
}
