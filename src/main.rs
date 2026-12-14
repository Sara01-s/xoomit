// xoomit - On-screen zoom and annotation tool for X11
// Copyright (C) 2026 Sara01-s
//
// This program is free software; you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation; either version 2 of the License, or
// (at your option) any later version.

mod autostart;
mod canvas;
mod config;
mod hotkeys;
mod i18n;
mod icon;
mod livezoom;
mod overlay;
mod recorder;
mod region;
mod settings;
mod tray;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use gtk::gio;
use gtk::glib;
use gtk::prelude::*;

use config::Config;
use i18n::tr;
use overlay::Overlay;

/// Things the hotkeys and the tray menu can ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Enter / leave zoom mode (Ctrl+1 by default, like ZoomIt).
    ToggleZoom,
    /// Enter / leave draw mode (Ctrl+2 by default, like ZoomIt).
    ToggleDraw,
    /// Start / stop recording the screen under the pointer (Ctrl+5).
    Record,
    /// Pick an area and record it, or stop (Ctrl+Shift+5).
    RecordRegion,
    /// Magnify the screen while it keeps working (Ctrl+4).
    LiveZoom,
}

impl Action {
    pub const ALL: [Action; 5] =
        [Action::ToggleZoom, Action::ToggleDraw, Action::Record, Action::RecordRegion, Action::LiveZoom];
}

/// Messages from the hotkey thread to the GTK main loop.
pub enum Msg {
    Run(Action),
    /// Whether grabbing that action's hotkey worked (false: another program has it).
    Grabbed(Action, bool),
}

/// Everything the program shares. Lives for the whole run.
pub struct App {
    pub gtk_app: gtk::Application,
    pub config: overlay::SharedConfig,
    pub overlay: Overlay,
    pub recorder: Rc<recorder::Recorder>,
    livezoom: livezoom::LiveZoom,
    hotkeys: mpsc::Sender<hotkeys::Command>,
    tray: RefCell<Option<tray::Tray>>,
    settings: RefCell<Option<settings::Settings>>,
    /// Grab result per action, in `Action::ALL` order.
    grabbed: Cell<[bool; 5]>,
    /// GTK theme the desktop uses, to go back to it from Arc-Dark.
    system_theme: Option<String>,
}

impl App {
    fn bindings(config: &Config) -> Vec<hotkeys::Binding> {
        Action::ALL
            .into_iter()
            .filter_map(|action| {
                let (keysym, mods) = config::x_binding(&config.hotkey(action))?;
                Some(hotkeys::Binding { keysym, mods, action })
            })
            .collect()
    }

    pub fn rebind(&self) {
        let b = Self::bindings(&self.config.borrow());
        self.hotkeys.send(hotkeys::Command::Bind(b)).ok();
    }

    pub fn suspend_hotkeys(&self, suspend: bool) {
        self.hotkeys.send(hotkeys::Command::Suspend(suspend)).ok();
    }

    pub fn save(&self) {
        self.config.borrow().save();
    }

    pub fn grab_ok(&self, action: Action) -> bool {
        self.grabbed.get()[action as usize]
    }

    fn set_grab_ok(&self, action: Action, ok: bool) {
        let mut g = self.grabbed.get();
        g[action as usize] = ok;
        self.grabbed.set(g);
        if let Some(s) = self.settings.borrow().as_ref() {
            s.set_grab_status(action, ok);
        }
    }

    pub fn apply_theme(&self) {
        let Some(settings) = gtk::Settings::default() else { return };
        let theme = self.config.borrow().theme;
        let name = match theme.gtk_name() {
            Some(n) if theme_installed(n) => Some(n),
            _ => self.system_theme.as_deref(),
        };
        settings.set_gtk_theme_name(name);
    }

    pub fn update_tray(&self) {
        if let Some(t) = self.tray.borrow().as_ref() {
            // While recording the icon stays visible: it is the way to see the time.
            let recording = self.recorder.elapsed();
            t.set_visible(self.config.borrow().tray || recording.is_some());
            t.set_recording(recording.is_some());
            match recording {
                Some(d) => {
                    let secs = d.as_secs();
                    let time = format!("{}:{:02}", secs / 60, secs % 60);
                    let key = config::label(&self.config.borrow().record_hotkey);
                    t.set_tooltip(&i18n::trf("tray.recording", &[("time", &time), ("shortcut", &key)]));
                }
                None => t.set_tooltip(&tr("tray.tooltip")),
            }
        }
    }

    pub fn set_record_mic(&self, on: bool) {
        self.config.borrow_mut().record_mic = on;
        self.save();
        if let Some(s) = self.settings.borrow().as_ref() {
            s.set_record_mic(on);
        }
    }

    /// Switches the interface language and rebuilds the open window in it.
    pub fn set_language(self: &Rc<Self>, code: &str) {
        if self.config.borrow().language == code {
            return;
        }
        self.config.borrow_mut().language = code.to_string();
        self.save();
        i18n::set_language(code);
        self.update_tray();
        let old = self.settings.borrow_mut().take();
        if let Some(old) = old {
            let (page, visible) = (old.notebook.current_page(), old.window.is_visible());
            let s = settings::build(self);
            s.notebook.set_current_page(page);
            if visible {
                s.window.present();
            }
            *self.settings.borrow_mut() = Some(s);
            // SAFETY: the old window is no longer referenced anywhere.
            unsafe { old.window.destroy() };
        }
    }

    pub fn show_settings(self: &Rc<Self>) {
        if self.settings.borrow().is_none() {
            let s = settings::build(self);
            *self.settings.borrow_mut() = Some(s);
        }
        if let Some(s) = self.settings.borrow().as_ref() {
            s.window.present();
        }
    }

    fn toggle_settings(self: &Rc<Self>) {
        let visible = self.settings.borrow().as_ref().is_some_and(|s| s.window.is_visible());
        if visible {
            if let Some(s) = self.settings.borrow().as_ref() {
                s.window.hide();
            }
        } else {
            self.show_settings();
        }
    }

    pub fn run(&self, action: Action) {
        // From the live zoom, Ctrl+1 / Ctrl+2 continue in the still zoom at the
        // same level, like ZoomIt. Its window must be gone from the screen
        // before the screenshot is taken.
        if matches!(action, Action::ToggleZoom | Action::ToggleDraw) {
            if let Some(level) = self.livezoom.stop() {
                let overlay = self.overlay.clone();
                let draw = action == Action::ToggleDraw;
                glib::timeout_add_local_once(Duration::from_millis(100), move || overlay.zoom_at(level, draw));
                return;
            }
        }
        match action {
            Action::ToggleZoom => self.overlay.toggle_zoom(),
            Action::ToggleDraw => self.overlay.toggle_draw(),
            Action::LiveZoom => {
                if self.livezoom.stop().is_none() {
                    self.start_live_zoom();
                }
            }
            Action::Record | Action::RecordRegion => {
                let area = action == Action::RecordRegion;
                if area {
                    self.livezoom.stop();
                }
                // Stopping, or picking an area, closes the zoom first. Recording the
                // whole screen keeps it, so a zoom can be recorded from its start.
                if self.recorder.is_recording() || area {
                    self.overlay.close();
                }
                self.recorder.toggle(area);
            }
        }
        if self.overlay.is_active() {
            self.recorder.raise_borders();
        }
    }

    /// Live zoom on the monitor under the pointer. From the still zoom it
    /// keeps its level; otherwise it starts like the still zoom does.
    fn start_live_zoom(&self) {
        let from_still = self.overlay.zoom_level();
        self.overlay.close();
        let Some(display) = gtk::gdk::Display::default() else { return };
        let (px, py) = overlay::pointer_position().unwrap_or((0.0, 0.0));
        let Some(monitor) = display.monitor_at_point(px as i32, py as i32).map(|m| m.geometry()) else { return };
        let c = self.config.borrow();
        let level = from_still.unwrap_or(c.zoom_start).max(livezoom::LEVEL_MIN);
        let animate = from_still.is_none() && c.zoom_animate;
        let rect = [monitor.x(), monitor.y(), monitor.width(), monitor.height()];
        self.livezoom.start(rect, level, animate, c.flashlight_toggle);
    }

    pub fn quit(&self) {
        self.livezoom.stop();
        self.recorder.shutdown();
        if let Some(t) = self.tray.borrow().as_ref() {
            t.set_visible(false);
        }
        self.gtk_app.quit();
    }
}

pub fn theme_installed(name: &str) -> bool {
    let home = glib::home_dir();
    [
        std::path::PathBuf::from("/usr/share/themes"),
        glib::user_data_dir().join("themes"),
        home.join(".themes"),
    ]
    .iter()
    .any(|d| d.join(name).join("gtk-3.0").is_dir())
}

fn tray_menu(app: &Rc<App>) -> gtk::Menu {
    let menu = gtk::Menu::new();
    // Text on the left, shortcut (if any) right-aligned and dimmed, like native menus.
    let add = |text: &str, f: Box<dyn Fn()>| {
        let (text, accel) = text.split_once('\t').unwrap_or((text, ""));
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 24);
        let l = gtk::Label::new(Some(text));
        l.set_xalign(0.0);
        row.pack_start(&l, true, true, 0);
        if !accel.is_empty() {
            let a = gtk::Label::new(Some(accel));
            a.style_context().add_class("dim-label");
            row.pack_end(&a, false, false, 0);
        }
        let item = gtk::MenuItem::new();
        item.add(&row);
        item.connect_activate(move |_| f());
        menu.append(&item);
    };
    let recording = app.recorder.is_recording();
    let mut items = vec![
        (Action::ToggleZoom, tr("tray.zoom")),
        (Action::LiveZoom, tr("tray.live_zoom")),
        (Action::ToggleDraw, tr("tray.draw")),
    ];
    if recording {
        items.push((Action::Record, tr("tray.stop")));
    } else {
        items.push((Action::Record, tr("tray.record")));
        items.push((Action::RecordRegion, tr("tray.record_region")));
    }
    for (action, name) in items {
        let label = format!("{name}\t{}", config::label(&app.config.borrow().hotkey(action)));
        let app = app.clone();
        add(
            &label,
            Box::new(move || {
                // Let the menu disappear first, or it ends up in the screenshot.
                let app = app.clone();
                glib::timeout_add_local_once(Duration::from_millis(200), move || app.run(action));
            }),
        );
    }
    {
        let mic = gtk::CheckMenuItem::with_label(&tr("tray.mic"));
        mic.set_active(app.config.borrow().record_mic);
        mic.set_sensitive(!recording);
        let app = app.clone();
        mic.connect_toggled(move |m| app.set_record_mic(m.is_active()));
        menu.append(&mic);
    }
    menu.append(&gtk::SeparatorMenuItem::new());
    {
        let app = app.clone();
        add(&tr("tray.preferences"), Box::new(move || app.show_settings()));
    }
    {
        let app = app.clone();
        add(&tr("tray.quit"), Box::new(move || app.quit()));
    }
    menu
}

fn startup(gapp: &gtk::Application) -> Rc<App> {
    let config = Rc::new(RefCell::new(Config::load()));
    i18n::set_language(&config.borrow().language);
    autostart::refresh();

    // The hotkey thread talks to the GTK main loop through this channel.
    #[allow(deprecated)] // TODO: switch to async-channel + spawn_future_local
    let (tx, rx) = glib::MainContext::channel::<Msg>(glib::Priority::DEFAULT);
    let hotkeys = hotkeys::spawn(tx, App::bindings(&config.borrow()));

    let app = Rc::new(App {
        gtk_app: gapp.clone(),
        overlay: Overlay::new(config.clone()),
        recorder: recorder::Recorder::new(config.clone(), gapp),
        livezoom: livezoom::LiveZoom::new(),
        config,
        hotkeys,
        tray: RefCell::new(None),
        settings: RefCell::new(None),
        grabbed: Cell::new([true; 5]),
        system_theme: gtk::Settings::default()
            .and_then(|s| s.gtk_theme_name())
            .map(|s| s.to_string()),
    });
    app.apply_theme();
    {
        let weak = Rc::downgrade(&app);
        app.overlay.set_hotkey_handler(move |action| {
            if let Some(app) = weak.upgrade() {
                app.run(action);
            }
        });
        let weak = Rc::downgrade(&app);
        app.recorder.set_on_change(move || {
            if let Some(app) = weak.upgrade() {
                app.overlay.set_recording_frame(app.recorder.frame());
                app.update_tray();
            }
        });
    }

    {
        let app = app.clone();
        rx.attach(None, move |msg| {
            match msg {
                Msg::Run(action) => app.run(action),
                Msg::Grabbed(action, ok) => app.set_grab_ok(action, ok),
            }
            glib::ControlFlow::Continue
        });
    }

    let tray = {
        let on_click = app.clone();
        let for_menu = app.clone();
        tray::Tray::new(move || on_click.toggle_settings(), Box::new(move || tray_menu(&for_menu)))
    };
    *app.tray.borrow_mut() = Some(tray);
    app.update_tray();

    // Keep running with no window open (tray + hotkeys).
    std::mem::forget(gapp.hold());
    app
}

fn main() {
    // --hidden (used by autostart): start in the background, no window.
    let hidden = std::env::args_os().any(|a| a == "--hidden");

    // Single instance: running xoomit again just opens the preferences of
    // the copy that is already running.
    let gapp = gtk::Application::new(Some("io.github.xoomit"), gio::ApplicationFlags::empty());
    let app: Rc<RefCell<Option<Rc<App>>>> = Rc::new(RefCell::new(None));
    {
        let app = app.clone();
        gapp.connect_startup(move |g| {
            let a = startup(g);
            // Ctrl+C / `kill` quit cleanly, which also stops a running recording.
            for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                let a = a.clone();
                glib::unix_signal_add_local(sig, move || {
                    a.quit();
                    glib::ControlFlow::Break
                });
            }
            *app.borrow_mut() = Some(a);
            println!("xoomit running in the background. Use the tray icon or run xoomit again for the settings.");
        });
    }
    {
        let first = Cell::new(true);
        gapp.connect_activate(move |_| {
            let skip = first.replace(false) && hidden;
            if let Some(app) = app.borrow().as_ref() {
                if !skip {
                    app.show_settings();
                }
            }
        });
    }
    // Our own flags are handled above; don't let GApplication reject them.
    gapp.run_with_args::<&str>(&[]);
}
