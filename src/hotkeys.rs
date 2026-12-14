// xoomit - On-screen zoom and annotation tool for X11
// Copyright (C) 2026 Sara01-s
//
// This program is free software; you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation; either version 2 of the License, or
// (at your option) any later version.

//! Global hotkeys on X11 using XGrabKey on the root window.
//!
//! Runs on its own thread with its own X connection. The main thread sends
//! `Command`s (new bindings, pause while the user records a shortcut) and
//! gets `Msg`s back (hotkey pressed, grab worked or not).

use std::sync::mpsc;
use std::time::Duration;

use gtk::glib;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt, GrabMode, ModMask};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

use crate::{Action, Msg};

/// X keysym + X modifier mask (see `config::x_binding`).
#[derive(Clone, Copy, Debug)]
pub struct Binding {
    pub keysym: u32,
    pub mods: u16,
    pub action: Action,
}

pub enum Command {
    /// Replace every grab with these.
    Bind(Vec<Binding>),
    /// Release all grabs (true) or take them again (false), e.g. while the
    /// settings window records a new shortcut.
    Suspend(bool),
}

pub fn spawn(tx: glib::Sender<Msg>, bindings: Vec<Binding>) -> mpsc::Sender<Command> {
    let (cmd_tx, cmd_rx) = mpsc::channel();
    std::thread::spawn(move || {
        if let Err(e) = run(tx, cmd_rx, bindings) {
            eprintln!("xoomit: hotkey thread stopped: {e}");
        }
    });
    cmd_tx
}

// NumLock (M2) and CapsLock must not matter.
const LOCKS: u16 = (1 << 1) | (1 << 4);

struct Grabber {
    conn: RustConnection,
    root: u32,
    min_keycode: u8,
    keysyms: Vec<u32>,
    per_keycode: usize,
    /// (keycode, mods, action) currently grabbed.
    active: Vec<(u8, u16, Action)>,
}

impl Grabber {
    fn keycode_for(&self, keysym: u32) -> Option<u8> {
        self.keysyms
            .chunks(self.per_keycode)
            .position(|syms| syms.iter().take(2).any(|&s| s == keysym))
            .map(|i| self.min_keycode + i as u8)
    }

    fn grab(&mut self, bindings: &[Binding], tx: &glib::Sender<Msg>) -> Result<(), Box<dyn std::error::Error>> {
        for b in bindings {
            let ok = match self.keycode_for(b.keysym) {
                // The same key twice would be grabbed fine but only the first would ever fire.
                Some(kc) if self.active.iter().any(|(k, m, _)| *k == kc && *m == b.mods) => false,
                Some(kc) => self.grab_one(kc, b.mods)?,
                None => false,
            };
            if ok {
                self.active.push((self.keycode_for(b.keysym).unwrap(), b.mods, b.action));
            } else {
                eprintln!("xoomit: could not grab the hotkey for {:?} (already in use?)", b.action);
            }
            tx.send(Msg::Grabbed(b.action, ok)).ok();
        }
        self.conn.flush()?;
        Ok(())
    }

    /// Grabs with every NumLock/CapsLock combination; undoes it on failure.
    fn grab_one(&self, keycode: u8, mods: u16) -> Result<bool, Box<dyn std::error::Error>> {
        let locks = [0, 1 << 1, 1 << 4, (1 << 1) | (1 << 4)];
        for (i, lock) in locks.iter().enumerate() {
            let m = ModMask::from(mods | lock);
            let res = self
                .conn
                .grab_key(true, self.root, m, keycode, GrabMode::ASYNC, GrabMode::ASYNC)?
                .check();
            if res.is_err() {
                for lock in &locks[..i] {
                    self.conn.ungrab_key(keycode, self.root, ModMask::from(mods | lock))?;
                }
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn ungrab_all(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        for (kc, mods, _) in self.active.drain(..) {
            for lock in [0, 1 << 1, 1 << 4, (1 << 1) | (1 << 4)] {
                self.conn.ungrab_key(kc, self.root, ModMask::from(mods | lock))?;
            }
        }
        self.conn.flush()?;
        Ok(())
    }
}

fn run(
    tx: glib::Sender<Msg>,
    commands: mpsc::Receiver<Command>,
    mut bindings: Vec<Binding>,
) -> Result<(), Box<dyn std::error::Error>> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let setup = conn.setup();
    let root = setup.roots[screen_num].root;
    let (min, max) = (setup.min_keycode, setup.max_keycode);
    let mapping = conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;

    let mut g = Grabber {
        root,
        min_keycode: min,
        per_keycode: mapping.keysyms_per_keycode as usize,
        keysyms: mapping.keysyms,
        conn,
        active: Vec::new(),
    };
    g.grab(&bindings, &tx)?;
    let mut suspended = false;

    loop {
        while let Some(event) = g.conn.poll_for_event()? {
            if let Event::KeyPress(ev) = event {
                let mods = u16::from(ev.state) & 0xff & !LOCKS;
                let hit = g.active.iter().find(|(kc, m, _)| *kc == ev.detail && *m == mods);
                if let Some(&(_, _, action)) = hit {
                    if tx.send(Msg::Run(action)).is_err() {
                        return Ok(()); // main loop is gone
                    }
                }
            }
        }
        loop {
            match commands.try_recv() {
                Ok(Command::Bind(new)) => {
                    g.ungrab_all()?;
                    bindings = new;
                    if !suspended {
                        g.grab(&bindings, &tx)?;
                    }
                }
                Ok(Command::Suspend(s)) if s != suspended => {
                    suspended = s;
                    g.ungrab_all()?;
                    if !s {
                        g.grab(&bindings, &tx)?;
                    }
                }
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
            }
        }
        // X events and commands arrive on two different channels; a short
        // poll keeps this simple and costs nothing noticeable.
        std::thread::sleep(Duration::from_millis(15));
    }
}
