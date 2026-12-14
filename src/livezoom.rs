// xoomit - On-screen zoom and annotation tool for X11
// Copyright (C) 2026 Sara01-s
//
// This program is free software; you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation; either version 2 of the License, or
// (at your option) any later version.

//! Live zoom (Ctrl+4): the monitor under the pointer stays magnified while
//! everything on it keeps working (videos play, you can type and click).
//!
//! A screenshot of the screen would contain our own magnified window, so
//! instead every top-level window is composited here, like a compositor
//! does: with XComposite each window keeps its contents in a pixmap of its
//! own, and XRender copies the visible part of each one into a buffer and
//! then scales that buffer onto our window. Everything happens in the X
//! server (on the GPU with glamor); this thread only sends a few requests per
//! frame, and only when something changed: XDamage reports which windows
//! were drawn to, so a still screen costs (almost) nothing. Our window ignores the mouse (empty input shape), so clicks and
//! typing go to the windows below it; the point under the pointer is shown
//! exactly under the pointer, so they land where they appear to.
//!
//! F (held, or toggled, as in the still zoom) is the flashlight: while live
//! zoom is on, F without modifiers belongs to it.
//!
//! Runs on its own thread with its own X connection, like the hotkeys.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
use x11rb::protocol::damage::{self, ConnectionExt as _};
use x11rb::protocol::render::{self, ConnectionExt as _, CreatePictureAux, PictOp, Repeat, Transform};
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    self, AtomEnum, ButtonIndex, ClipOrdering, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux, EventMask,
    GrabMode, MapState, ModMask, PropMode, StackMode, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use crate::overlay::{Flashlight, FL_PUSH};

/// Same limits and step as the still zoom (below 1x makes no sense live).
pub const LEVEL_MIN: f64 = 1.0;
pub const LEVEL_MAX: f64 = 16.0;
const STEP: f64 = 1.25;
const FRAME: Duration = Duration::from_micros(16_667);

const XK_UP: u32 = 0xff52;
const XK_DOWN: u32 = 0xff54;
const XK_ESCAPE: u32 = 0xff1b;
const XK_F: u32 = 0x0066;
const LOCKS: [u16; 4] = [0, 1 << 1, 1 << 4, (1 << 1) | (1 << 4)];

enum Command {
    /// Magnify this monitor (x, y, width, height), starting at `level`.
    Start { monitor: [i32; 4], level: f64, animate: bool, flashlight_toggle: bool },
    Stop,
}

/// Handle owned by the GTK side.
pub struct LiveZoom {
    tx: mpsc::Sender<Command>,
    active: Arc<AtomicBool>,
    /// Zoom level on screen (f64 bits), to hand over to the still zoom.
    level: Arc<AtomicU64>,
}

impl LiveZoom {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let active = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU64::new(1f64.to_bits()));
        let (a, l) = (active.clone(), level.clone());
        std::thread::spawn(move || {
            if let Err(e) = run(rx, &a, &l) {
                eprintln!("xoomit: live zoom stopped: {e}");
            }
            a.store(false, Ordering::SeqCst);
        });
        Self { tx, active, level }
    }

    pub fn start(&self, monitor: [i32; 4], level: f64, animate: bool, flashlight_toggle: bool) {
        self.active.store(true, Ordering::SeqCst);
        self.tx.send(Command::Start { monitor, level: level.clamp(LEVEL_MIN, LEVEL_MAX), animate, flashlight_toggle }).ok();
    }

    /// Stops it and returns the level it was at (None if it was not on).
    pub fn stop(&self) -> Option<f64> {
        if !self.active.swap(false, Ordering::SeqCst) {
            return None;
        }
        self.tx.send(Command::Stop).ok();
        Some(f64::from_bits(self.level.load(Ordering::SeqCst)))
    }
}

/// Things that stay for the whole run.
struct Ctx {
    conn: RustConnection,
    root: u32,
    root_visual: u32,
    root_depth: u8,
    /// Render format of each visual, and the formats that have alpha.
    formats: HashMap<u32, render::Pictformat>,
    window: u32,
    up_down: [Option<u8>; 2],
    escape: Option<u8>,
    f_key: Option<u8>,
    /// Override-redirect windows of this process (recording frame...):
    /// never magnified, and kept above ours.
    ours: HashMap<u32, bool>,
    pid_atom: u32,
    /// Damage object of each window we copy from.
    damages: HashMap<u32, u32>,
    /// A window was drawn to since the last frame.
    dirty: bool,
}

/// One live zoom, from Start to Stop.
struct Session {
    monitor: [i32; 4],
    level: f64,
    target: f64,
    animate: bool,
    flashlight: Flashlight,
    /// F switches the light on and off instead of lighting while held.
    flashlight_toggle: bool,
    /// Unscaled copy of the visible region, then scaled onto `win_pict`.
    back: u32,
    back_pict: u32,
    win_pict: u32,
    /// Offscreen frame for the flashlight: the zoomed view and its darkness
    /// are put together here and reach the window in one copy. Drawn in two
    /// steps on the window itself, the compositor sometimes showed the view
    /// without the darkness: a flash.
    front: u32,
    front_pict: u32,
    /// The wallpaper, if a program like feh set one.
    root_pict: Option<u32>,
    /// Windows to copy, bottom to top (not ours, mapped).
    wins: Vec<Win>,
    /// X reported windows created, moved, stacked, shown or hidden.
    tree_changed: bool,
    /// Pointer and level of the last frame.
    last: Option<Shown>,
}

/// Pointer, level, and flashlight darkness and radius of a frame.
type Shown = ((i16, i16), f64, (f64, f64));

struct Win {
    id: u32,
    rect: (i32, i32, i32, i32),
    visual: u32,
    depth: u8,
}

fn run(rx: mpsc::Receiver<Command>, active: &AtomicBool, level_out: &AtomicU64) -> Result<(), Box<dyn std::error::Error>> {
    let (conn, screen_num) = x11rb::connect(None)?;
    // Fail early (and once) if the server cannot do this.
    conn.extension_information(x11rb::protocol::composite::X11_EXTENSION_NAME)?.ok_or("no Composite extension")?;
    conn.extension_information(render::X11_EXTENSION_NAME)?.ok_or("no RENDER extension")?;
    conn.extension_information(shape::X11_EXTENSION_NAME)?.ok_or("no SHAPE extension")?;
    conn.composite_query_version(0, 4)?.reply()?;
    conn.render_query_version(0, 11)?.reply()?;
    conn.extension_information(damage::X11_EXTENSION_NAME)?.ok_or("no DAMAGE extension")?;
    conn.damage_query_version(1, 1)?.reply()?;

    let screen = &conn.setup().roots[screen_num];
    let (root, root_visual, root_depth) = (screen.root, screen.root_visual, screen.root_depth);
    let mut formats = HashMap::new();
    let pict_formats = conn.render_query_pict_formats()?.reply()?;
    for s in pict_formats.screens {
        for d in s.depths {
            for v in d.visuals {
                formats.insert(v.visual, v.format);
            }
        }
    }
    let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
    let mapping = conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
    let per = mapping.keysyms_per_keycode as usize;
    let keycode = |sym: u32| {
        mapping.keysyms.chunks(per).position(|s| s.iter().take(2).any(|&k| k == sym)).map(|i| min + i as u8)
    };
    let up_down = [keycode(XK_UP), keycode(XK_DOWN)];
    let escape = keycode(XK_ESCAPE);
    let f_key = keycode(XK_F);
    // Holding F repeats press/release pairs; with this X sends only presses
    // until the real release, so "held" is reliable.
    if conn.xkb_use_extension(1, 0).ok().and_then(|c| c.reply().ok()).is_some_and(|r| r.supported) {
        let flag = xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT;
        let none = xkb::BoolCtrl::from(0u32);
        conn.xkb_per_client_flags(xkb::ID::USE_CORE_KBD.into(), flag, flag, none, none, none)?.reply().ok();
    }
    let pid_atom = conn.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;

    let window = conn.generate_id()?;
    conn.create_window(
        root_depth,
        window,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_OUTPUT,
        root_visual,
        &CreateWindowAux::new().override_redirect(1).background_pixmap(x11rb::NONE),
    )?;
    // Clicks and the wheel go through to whatever is below.
    conn.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, window, 0, 0, &[])?;
    conn.change_property32(PropMode::REPLACE, window, pid_atom, AtomEnum::CARDINAL, &[std::process::id()])?;
    conn.change_property8(PropMode::REPLACE, window, AtomEnum::WM_CLASS, AtomEnum::STRING, b"xoomit\0xoomit\0")?;
    conn.change_property8(PropMode::REPLACE, window, AtomEnum::WM_NAME, AtomEnum::STRING, b"xoomit live zoom")?;
    conn.flush()?;

    let mut ctx = Ctx {
        conn,
        root,
        root_visual,
        root_depth,
        formats,
        window,
        up_down,
        escape,
        f_key,
        ours: HashMap::new(),
        pid_atom,
        damages: HashMap::new(),
        dirty: true,
    };
    let mut session: Option<Session> = None;
    let mut last = Instant::now();

    loop {
        // Idle: wait for a command without spending anything.
        let cmd = if session.is_none() {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => return Ok(()),
            }
        } else {
            match rx.try_recv() {
                Ok(c) => Some(c),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if let Some(s) = session.take() {
                        stop(&mut ctx, s)?;
                    }
                    return Ok(());
                }
            }
        };
        match cmd {
            Some(Command::Start { monitor, level, animate, flashlight_toggle }) => {
                if let Some(s) = session.take() {
                    stop(&mut ctx, s)?;
                }
                match start(&mut ctx, monitor, level, animate, flashlight_toggle) {
                    Ok(s) => session = Some(s),
                    Err(e) => {
                        eprintln!("xoomit: could not start the live zoom: {e}");
                        active.store(false, Ordering::SeqCst);
                    }
                }
                last = Instant::now();
            }
            Some(Command::Stop) => {
                if let Some(s) = session.take() {
                    stop(&mut ctx, s)?;
                }
                continue;
            }
            None => {}
        }
        let Some(s) = session.as_mut() else { continue };

        let mut escape = false;
        while let Some(ev) = ctx.conn.poll_for_event()? {
            let factor = match ev {
                Event::KeyPress(k) if Some(k.detail) == ctx.escape => {
                    escape = true;
                    continue;
                }
                Event::KeyPress(k) if Some(k.detail) == ctx.f_key => {
                    let fl = &mut s.flashlight;
                    if !fl.f_down {
                        fl.f_down = true;
                        fl.on = if s.flashlight_toggle { !fl.on } else { true };
                        grab_wheel(&ctx, true)?; // F + wheel: size of the light
                    }
                    continue;
                }
                Event::KeyRelease(k) if Some(k.detail) == ctx.f_key => {
                    let fl = &mut s.flashlight;
                    fl.f_down = false;
                    if !s.flashlight_toggle {
                        fl.on = false;
                    }
                    grab_wheel(&ctx, false)?;
                    continue;
                }
                Event::ButtonPress(b) if (b.detail == 4 || b.detail == 5) && s.flashlight.f_down => {
                    s.flashlight.speed += if b.detail == 4 { FL_PUSH } else { -FL_PUSH };
                    continue;
                }
                Event::KeyPress(k) if Some(k.detail) == ctx.up_down[0] => STEP,
                Event::KeyPress(k) if Some(k.detail) == ctx.up_down[1] => 1.0 / STEP,
                Event::ButtonPress(b) if b.detail == 4 => STEP,
                Event::ButtonPress(b) if b.detail == 5 => 1.0 / STEP,
                Event::DamageNotify(_) => {
                    ctx.dirty = true;
                    continue;
                }
                Event::CreateNotify(_)
                | Event::DestroyNotify(_)
                | Event::MapNotify(_)
                | Event::UnmapNotify(_)
                | Event::ConfigureNotify(_)
                | Event::ReparentNotify(_)
                | Event::CirculateNotify(_) => {
                    s.tree_changed = true;
                    continue;
                }
                // Errors from windows that vanished in the middle of a frame.
                _ => continue,
            };
            s.target = (s.target * factor).clamp(LEVEL_MIN, LEVEL_MAX);
            if !s.animate {
                s.level = s.target;
            }
        }
        if escape {
            active.store(false, Ordering::SeqCst);
            if let Some(s) = session.take() {
                stop(&mut ctx, s)?;
            }
            continue;
        }
        let Some(s) = session.as_mut() else { continue };

        let now = Instant::now();
        let dt = (now - last).as_secs_f64().min(0.1);
        last = now;
        if s.level != s.target {
            // Same easing as the still zoom: in log space, so in and out feel alike.
            let (a, b) = (s.level.ln(), s.target.ln());
            let next = b + (a - b) * (-12.0 * dt).exp();
            s.level = if (next - b).abs() < 0.002 { s.target } else { next.exp() };
        }
        s.flashlight.animate(dt);
        level_out.store(s.level.to_bits(), Ordering::SeqCst);

        frame(&mut ctx, s)?;
        let spent = now.elapsed();
        if spent < FRAME {
            std::thread::sleep(FRAME - spent);
        }
    }
}

fn start(
    ctx: &mut Ctx,
    monitor: [i32; 4],
    level: f64,
    animate: bool,
    flashlight_toggle: bool,
) -> Result<Session, Box<dyn std::error::Error>> {
    let c = &ctx.conn;
    let [x, y, w, h] = monitor;
    // Every top-level window gets its own pixmap. With a compositor running
    // (picom) they already have one; without, the X server composites them
    // itself and nothing changes on screen. Undone in `stop`, or by the X
    // server if xoomit dies.
    c.composite_redirect_subwindows(ctx.root, Redirect::AUTOMATIC)?;

    let format = *ctx.formats.get(&ctx.root_visual).ok_or("no format for the root visual")?;
    // Big enough for 1x, plus one pixel for the fractional offset.
    let back = c.generate_id()?;
    c.create_pixmap(ctx.root_depth, back, ctx.window, w as u16 + 2, h as u16 + 2)?;
    let back_pict = c.generate_id()?;
    c.render_create_picture(back_pict, back, format, &CreatePictureAux::new().repeat(Repeat::PAD))?;
    c.render_set_picture_filter(back_pict, b"bilinear", &[])?;

    c.configure_window(
        ctx.window,
        &ConfigureWindowAux::new().x(x).y(y).width(w as u32).height(h as u32).stack_mode(StackMode::ABOVE),
    )?;
    let win_pict = c.generate_id()?;
    c.render_create_picture(win_pict, ctx.window, format, &CreatePictureAux::new())?;
    let front = c.generate_id()?;
    c.create_pixmap(ctx.root_depth, front, ctx.window, w as u16, h as u16)?;
    let front_pict = c.generate_id()?;
    c.render_create_picture(front_pict, front, format, &CreatePictureAux::new())?;

    // The wallpaper lives in a pixmap on the root window; draw it ourselves.
    let root_pict = (|| {
        let atom = c.intern_atom(true, b"_XROOTPMAP_ID").ok()?.reply().ok()?.atom;
        let prop = c.get_property(false, ctx.root, atom, AtomEnum::PIXMAP, 0, 1).ok()?.reply().ok()?;
        let pixmap = prop.value32()?.next()?;
        let geom = c.get_geometry(pixmap).ok()?.reply().ok()?;
        if geom.depth != ctx.root_depth {
            return None;
        }
        let pict = c.generate_id().ok()?;
        c.render_create_picture(pict, pixmap, format, &CreatePictureAux::new()).ok()?.check().ok()?;
        Some(pict)
    })();

    let mut s = Session {
        monitor,
        level: if animate { 1.0 } else { level },
        target: level,
        animate,
        flashlight: Flashlight::new(),
        flashlight_toggle,
        back,
        back_pict,
        win_pict,
        front,
        front_pict,
        root_pict,
        wins: Vec::new(),
        tree_changed: true,
        last: None,
    };
    ctx.dirty = true;
    // Tells us when windows appear, move or restack, instead of asking every frame.
    c.change_window_attributes(ctx.root, &xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY))?;
    ctx.conn.map_window(ctx.window)?;
    frame(ctx, &mut s)?;
    grab(ctx, true)?;
    ctx.conn.flush()?;
    Ok(s)
}

fn stop(ctx: &mut Ctx, s: Session) -> Result<(), Box<dyn std::error::Error>> {
    let c = &ctx.conn;
    c.unmap_window(ctx.window)?;
    c.change_window_attributes(ctx.root, &xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::NO_EVENT))?;
    grab(ctx, false)?;
    grab_wheel(ctx, false)?; // in case F is still held
    c.render_free_picture(s.win_pict)?;
    c.render_free_picture(s.front_pict)?;
    c.free_pixmap(s.front)?;
    c.render_free_picture(s.back_pict)?;
    if let Some(p) = s.root_pict {
        c.render_free_picture(p)?;
    }
    c.free_pixmap(s.back)?;
    for (_, d) in ctx.damages.drain() {
        c.damage_destroy(d)?;
    }
    c.composite_unredirect_subwindows(ctx.root, Redirect::AUTOMATIC)?;
    // Wait until the server has done it all: the still zoom may take a
    // screenshot right after.
    c.get_input_focus()?.reply()?;
    Ok(())
}

/// Ctrl+Up / Ctrl+Down and Ctrl+wheel change the level while it is on, Esc
/// leaves it. The rest of the keyboard and mouse stays with the other programs.
fn grab(ctx: &Ctx, on: bool) -> Result<(), Box<dyn std::error::Error>> {
    let c = &ctx.conn;
    let ctrl = u16::from(ModMask::CONTROL);
    for lock in LOCKS {
        for kc in [ctx.escape, ctx.f_key].into_iter().flatten() {
            let m = ModMask::from(lock);
            if on {
                c.grab_key(true, ctx.root, m, kc, GrabMode::ASYNC, GrabMode::ASYNC)?;
            } else {
                c.ungrab_key(kc, ctx.root, m)?;
            }
        }
        let m = ModMask::from(ctrl | lock);
        for kc in ctx.up_down.into_iter().flatten() {
            if on {
                c.grab_key(true, ctx.root, m, kc, GrabMode::ASYNC, GrabMode::ASYNC)?;
            } else {
                c.ungrab_key(kc, ctx.root, m)?;
            }
        }
        for button in [ButtonIndex::M4, ButtonIndex::M5] {
            if on {
                c.grab_button(
                    false,
                    ctx.root,
                    EventMask::BUTTON_PRESS,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                    x11rb::NONE,
                    x11rb::NONE,
                    button,
                    m,
                )?;
            } else {
                c.ungrab_button(button, ctx.root, m)?;
            }
        }
    }
    Ok(())
}

/// The wheel without Ctrl, only while F is held (it sizes the flashlight).
fn grab_wheel(ctx: &Ctx, on: bool) -> Result<(), Box<dyn std::error::Error>> {
    for lock in LOCKS {
        for button in [ButtonIndex::M4, ButtonIndex::M5] {
            if on {
                ctx.conn.grab_button(
                    false,
                    ctx.root,
                    EventMask::BUTTON_PRESS,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                    x11rb::NONE,
                    x11rb::NONE,
                    button,
                    ModMask::from(lock),
                )?;
            } else {
                ctx.conn.ungrab_button(button, ctx.root, ModMask::from(lock))?;
            }
        }
    }
    Ok(())
}

/// Flashlight: darkens everything but a circle around the pointer, with a
/// hard edge like the still zoom's. Drawn as one radial gradient (clear
/// inside, dark from the edge on, padded to the whole monitor): the X server
/// does it on the GPU in one go. (Triangles reaching past the monitor made it
/// rasterize a huge mask on the CPU every frame.)
fn darken(ctx: &Ctx, s: &Session, (cx, cy): (f64, f64), r: f64) -> Result<(), Box<dyn std::error::Error>> {
    let c = &ctx.conn;
    let [_, _, mw, mh] = s.monitor;
    let alpha = (s.flashlight.shadow.clamp(0.0, 1.0) * 65535.0) as u16;
    let clear = render::Color { red: 0, green: 0, blue: 0, alpha: 0 };
    let dark = render::Color { red: 0, green: 0, blue: 0, alpha };
    // One pixel of antialiasing at the edge.
    let outer = r + 0.5;
    let edge = ((r - 0.5).max(0.0) / outer).clamp(0.0, 1.0);
    let center = render::Pointfix { x: fixed(cx), y: fixed(cy) };
    let light = c.generate_id()?;
    c.render_create_radial_gradient(
        light,
        center,
        center,
        0,
        fixed(outer),
        &[0, fixed(edge), fixed(1.0)],
        &[clear, clear, dark],
    )?;
    c.render_change_picture(light, &render::ChangePictureAux::new().repeat(Repeat::PAD))?;
    c.render_composite(PictOp::OVER, light, x11rb::NONE, s.front_pict, 0, 0, 0, 0, 0, 0, mw as u16, mh as u16)?;
    c.render_free_picture(light)?;
    Ok(())
}

fn fixed(v: f64) -> render::Fixed {
    (v * 65536.0).round() as render::Fixed
}

/// Rectangle intersection: (x, y, w, h) or None.
fn intersect(a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)) -> Option<(i32, i32, i32, i32)> {
    let (x0, y0) = (a.0.max(b.0), a.1.max(b.1));
    let (x1, y1) = ((a.0 + a.2).min(b.0 + b.2), (a.1 + a.3).min(b.1 + b.3));
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
}

/// Pointer -> region of the screen to show, ZoomIt-style: the pointer's
/// relative position in the monitor picks the same relative position in the
/// magnified image, so the point under the pointer stays under it.
fn region(monitor: [i32; 4], pointer: (f64, f64), level: f64) -> (f64, f64, f64, f64) {
    let [mx, my, mw, mh] = monitor.map(f64::from);
    let px = pointer.0.clamp(mx, mx + mw);
    let py = pointer.1.clamp(my, my + mh);
    let keep = 1.0 - 1.0 / level;
    (mx + (px - mx) * keep, my + (py - my) * keep, mw / level, mh / level)
}

/// Re-reads the windows on the screen (after X said something changed):
/// which ones to copy, in stacking order, and puts ours back on top.
fn scan(ctx: &mut Ctx, s: &mut Session) -> Result<(), Box<dyn std::error::Error>> {
    let children = ctx.conn.query_tree(ctx.root)?.reply()?.children;
    // Ask for everything at once, then read the answers: one round trip.
    let mut cookies = Vec::with_capacity(children.len());
    for &w in &children {
        if w != ctx.window {
            cookies.push((w, ctx.conn.get_window_attributes(w)?, ctx.conn.get_geometry(w)?));
        }
    }
    let mut wins = Vec::new();
    for (id, attrs, geom) in cookies {
        let (Ok(a), Ok(g)) = (attrs.reply(), geom.reply()) else { continue }; // gone meanwhile
        if a.map_state != MapState::VIEWABLE || a.class != WindowClass::INPUT_OUTPUT {
            continue;
        }
        // Only override-redirect windows can be ours (managed ones are wrapped
        // in a window manager frame), so only those are looked up, once each.
        if a.override_redirect && !ctx.ours.contains_key(&id) {
            let mine = ctx
                .conn
                .get_property(false, id, ctx.pid_atom, AtomEnum::CARDINAL, 0, 1)?
                .reply()
                .ok()
                .and_then(|r| r.value32()?.next())
                == Some(std::process::id());
            ctx.ours.insert(id, mine);
        }
        let bw = 2 * g.border_width as i32;
        wins.push(Win {
            id,
            rect: (g.x as i32, g.y as i32, g.width as i32 + bw, g.height as i32 + bw),
            visual: a.visual,
            depth: g.depth,
        });
    }
    if ctx.ours.len() > 4096 {
        ctx.ours.retain(|id, _| children.contains(id));
    }
    let is_ours = |id: u32| ctx.ours.get(&id).copied().unwrap_or(false);

    // Menus and new windows open above us: go back on top, under our own
    // windows only (the recording frame must stay visible).
    if let Some(pos) = children.iter().position(|&w| w == ctx.window) {
        let above: Vec<u32> = children[pos + 1..].iter().copied().filter(|id| wins.iter().any(|w| w.id == *id)).collect();
        if above.iter().any(|id| !is_ours(*id)) {
            ctx.conn.configure_window(ctx.window, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
            for id in above.into_iter().filter(|id| is_ours(*id)) {
                ctx.conn.configure_window(id, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
            }
        }
    }
    wins.retain(|w| !is_ours(w.id));

    // Watch every window we copy from (and stop watching the ones that went).
    let gone: Vec<u32> = ctx.damages.keys().filter(|id| !wins.iter().any(|w| w.id == **id)).copied().collect();
    for id in gone {
        if let Some(d) = ctx.damages.remove(&id) {
            ctx.conn.damage_destroy(d)?; // already freed if the window was destroyed: harmless error
        }
    }
    for w in &wins {
        if !ctx.damages.contains_key(&w.id) {
            let d = ctx.conn.generate_id()?;
            ctx.conn.damage_create(d, w.id, damage::ReportLevel::NON_EMPTY)?;
            ctx.damages.insert(w.id, d);
        }
    }
    s.wins = wins;
    Ok(())
}

fn frame(ctx: &mut Ctx, s: &mut Session) -> Result<(), Box<dyn std::error::Error>> {
    let p = ctx.conn.query_pointer(ctx.root)?.reply()?;
    if std::mem::take(&mut s.tree_changed) {
        scan(ctx, s)?;
        ctx.dirty = true;
    }
    // Nothing moved, nothing was drawn: the last frame is still right.
    let fl = (s.flashlight.shadow, s.flashlight.radius);
    let now = ((p.root_x, p.root_y), s.level, fl);
    if !ctx.dirty && s.last == Some(now) {
        return Ok(());
    }
    ctx.dirty = false;
    s.last = Some(now);
    // Re-arm the damage reports before copying: drawing that happens
    // meanwhile shows in the next frame.
    for &d in ctx.damages.values() {
        ctx.conn.damage_subtract(d, x11rb::NONE, x11rb::NONE)?;
    }

    let (sx, sy, sw, sh) = region(s.monitor, (p.root_x as f64, p.root_y as f64), s.level);
    // The buffer starts at whole pixels; the rest is done by the transform.
    let (bx, by) = (sx.floor() as i32, sy.floor() as i32);
    let area = (bx, by, (sw.ceil() as i32 + 1).min(s.monitor[2] + 2), (sh.ceil() as i32 + 1).min(s.monitor[3] + 2));
    let c = &ctx.conn;

    let (w, h) = (area.2 as u16, area.3 as u16);
    match s.root_pict {
        Some(root) => c.render_composite(PictOp::SRC, root, x11rb::NONE, s.back_pict, bx as i16, by as i16, 0, 0, 0, 0, w, h)?,
        None => c.render_fill_rectangles(
            PictOp::SRC,
            s.back_pict,
            render::Color { red: 0, green: 0, blue: 0, alpha: 0xffff },
            &[xproto::Rectangle { x: 0, y: 0, width: w, height: h }],
        )?,
    };
    for win in &s.wins {
        let Some((x, y, w, h)) = intersect(win.rect, area) else { continue };
        let Some(&format) = ctx.formats.get(&win.visual) else { continue };
        let pixmap = c.generate_id()?;
        let pict = c.generate_id()?;
        c.composite_name_window_pixmap(win.id, pixmap)?;
        c.render_create_picture(pict, pixmap, format, &CreatePictureAux::new())?;
        // Windows with transparency blend over what is below them.
        let op = if win.depth == 32 { PictOp::OVER } else { PictOp::SRC };
        c.render_composite(
            op,
            pict,
            x11rb::NONE,
            s.back_pict,
            (x - win.rect.0) as i16,
            (y - win.rect.1) as i16,
            0,
            0,
            (x - bx) as i16,
            (y - by) as i16,
            w as u16,
            h as u16,
        )?;
        c.render_free_picture(pict)?;
        c.free_pixmap(pixmap)?;
    }

    // Screen pixel (dx, dy) shows buffer pixel (dx / level + fx, dy / level + fy).
    let inv = 1.0 / s.level;
    let one = fixed(1.0);
    let transform = Transform {
        matrix11: fixed(inv),
        matrix12: 0,
        matrix13: fixed(sx - bx as f64),
        matrix21: 0,
        matrix22: fixed(inv),
        matrix23: fixed(sy - by as f64),
        matrix31: 0,
        matrix32: 0,
        matrix33: one,
    };
    c.render_set_picture_transform(s.back_pict, transform)?;
    let [_, _, mw, mh] = s.monitor;
    let (mw, mh) = (mw as u16, mh as u16);
    if s.flashlight.shadow > 0.0 {
        c.render_composite(PictOp::SRC, s.back_pict, x11rb::NONE, s.front_pict, 0, 0, 0, 0, 0, 0, mw, mh)?;
        let (cx, cy) = ((p.root_x as i32 - s.monitor[0]) as f64, (p.root_y as i32 - s.monitor[1]) as f64);
        // Radius in screen pixels at 1x: it grows with the zoom, like the still zoom's.
        let r = s.flashlight.radius * s.level;
        darken(ctx, s, (cx, cy), r)?;
        c.render_composite(PictOp::SRC, s.front_pict, x11rb::NONE, s.win_pict, 0, 0, 0, 0, 0, 0, mw, mh)?;
    } else {
        // A single copy is already atomic: no need for the extra one.
        c.render_composite(PictOp::SRC, s.back_pict, x11rb::NONE, s.win_pict, 0, 0, 0, 0, 0, 0, mw, mh)?;
    }
    ctx.conn.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_stays_on_the_same_spot() {
        let m = [2560, 0, 1920, 1080];
        for level in [1.0, 1.5, 2.0, 4.0, 16.0] {
            for p in [(2560.0, 0.0), (3000.0, 500.0), (4480.0, 1080.0)] {
                let (sx, sy, _, _) = region(m, p, level);
                // Screen position of the shown pixel p: monitor origin + (p - s) * level.
                let shown = (2560.0 + (p.0 - sx) * level, (p.1 - sy) * level);
                assert!((shown.0 - p.0).abs() < 1e-6 && (shown.1 - p.1).abs() < 1e-6, "{level} {p:?}");
            }
        }
    }

    #[test]
    fn region_stays_inside_the_monitor() {
        let m = [0, 0, 2560, 1440];
        for p in [(-50.0, -50.0), (5000.0, 3000.0), (1280.0, 720.0)] {
            let (sx, sy, sw, sh) = region(m, p, 3.0);
            assert!(sx >= 0.0 && sy >= 0.0 && sx + sw <= 2560.0 + 1e-9 && sy + sh <= 1440.0 + 1e-9);
        }
    }

    #[test]
    fn intersection() {
        assert_eq!(intersect((0, 0, 10, 10), (5, 5, 10, 10)), Some((5, 5, 5, 5)));
        assert_eq!(intersect((0, 0, 10, 10), (10, 0, 5, 5)), None);
    }
}
