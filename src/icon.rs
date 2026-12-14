// xoomit - On-screen zoom and annotation tool for X11
// Copyright (C) 2026 Sara01-s
//
// This program is free software; you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation; either version 2 of the License, or
// (at your option) any later version.

//! xoomit's icon, drawn with cairo so it scales to any size without
//! shipping image files: a magnifying glass with a pen stroke inside,
//! in Arc's foreground grey and accent blue.

use std::f64::consts::PI;

use gtk::gdk;
use gtk::gdk_pixbuf::Pixbuf;

const FG: (f64, f64, f64) = (0.827, 0.855, 0.890); // #d3dae3
const ACCENT: (f64, f64, f64) = (0.322, 0.580, 0.886); // #5294e2

pub fn pixbuf(size: i32) -> Option<Pixbuf> {
    pixbuf_for(size, false)
}

/// The icon, with a red "recording" dot in its corner if `recording`.
pub fn pixbuf_for(size: i32, recording: bool) -> Option<Pixbuf> {
    let size = size.max(16);
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, size, size).ok()?;
    {
        let cr = cairo::Context::new(&surface).ok()?;
        let s = size as f64;
        cr.scale(s, s);
        cr.set_line_cap(cairo::LineCap::Round);

        // Handle.
        cr.set_source_rgb(ACCENT.0, ACCENT.1, ACCENT.2);
        cr.set_line_width(0.14);
        cr.move_to(0.64, 0.64);
        cr.line_to(0.88, 0.88);
        cr.stroke().ok()?;

        // Lens: faint fill + ring.
        cr.arc(0.42, 0.42, 0.30, 0.0, 2.0 * PI);
        cr.set_source_rgba(FG.0, FG.1, FG.2, 0.12);
        cr.fill_preserve().ok()?;
        cr.set_source_rgb(FG.0, FG.1, FG.2);
        cr.set_line_width(0.085);
        cr.stroke().ok()?;

        // Pen stroke inside the lens.
        cr.set_source_rgb(ACCENT.0, ACCENT.1, ACCENT.2);
        cr.set_line_width(0.07);
        cr.move_to(0.27, 0.48);
        cr.curve_to(0.33, 0.30, 0.40, 0.56, 0.46, 0.40);
        cr.curve_to(0.50, 0.30, 0.55, 0.36, 0.58, 0.42);
        cr.stroke().ok()?;

        if recording {
            cr.arc(0.76, 0.24, 0.22, 0.0, 2.0 * PI);
            cr.set_source_rgb(0.92, 0.20, 0.20);
            cr.fill_preserve().ok()?;
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(0.06);
            cr.stroke().ok()?;
        }
    }
    gdk::pixbuf_get_from_surface(&surface, 0, 0, size, size)
}
