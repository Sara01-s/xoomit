//! User settings, stored in `~/.config/xoomit/config.ini` (GLib key file).
//! Every change in the settings window is saved right away.

use std::path::PathBuf;

use gtk::gdk;
use gtk::glib;

pub const DEFAULT_ZOOM_HOTKEY: &str = "<Primary>1";
pub const DEFAULT_DRAW_HOTKEY: &str = "<Primary>2";
pub const DEFAULT_RECORD_HOTKEY: &str = "<Primary>5";
pub const DEFAULT_RECORD_REGION_HOTKEY: &str = "<Primary><Shift>5";

/// Resolution scales offered for recordings (1.0 = the screen's own resolution).
pub const RECORD_SCALES: &[f64] = &[1.0, 0.75, 0.66, 0.5, 0.33, 0.25];
/// Frame rates offered for recordings.
pub const RECORD_FPS: &[u32] = &[15, 24, 30, 60];

/// Default shortcut of each action.
pub fn default_hotkey(action: crate::Action) -> &'static str {
    match action {
        crate::Action::ToggleZoom => DEFAULT_ZOOM_HOTKEY,
        crate::Action::ToggleDraw => DEFAULT_DRAW_HOTKEY,
        crate::Action::Record => DEFAULT_RECORD_HOTKEY,
        crate::Action::RecordRegion => DEFAULT_RECORD_REGION_HOTKEY,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Theme {
    /// Arc-Dark for xoomit's own windows, whatever the desktop uses.
    ArcDark,
    /// Arc (light) for xoomit's own windows.
    ArcLight,
    /// Whatever GTK theme the desktop uses.
    System,
}

impl Theme {
    /// Name of the GTK theme to load, none for the system one. Arc's light variant is just "Arc".
    pub fn gtk_name(self) -> Option<&'static str> {
        match self {
            Theme::ArcDark => Some("Arc-Dark"),
            Theme::ArcLight => Some("Arc"),
            Theme::System => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub zoom_hotkey: String,
    pub draw_hotkey: String,
    pub record_hotkey: String,
    pub record_region_hotkey: String,
    pub zoom_start: f64,
    pub zoom_animate: bool,
    /// Flashlight (F in zoom mode): false = on while F is held, true = F switches it on and off.
    pub flashlight_toggle: bool,
    /// Color id from `canvas::COLORS`.
    pub color: String,
    pub pen_width: f64,
    pub eraser_size: f64,
    /// Pango font description, e.g. "Sans Bold 36" (the size is in pixels).
    pub font: String,
    pub theme: Theme,
    pub tray: bool,
    /// Interface language code ("en", "es"...) or `i18n::SYSTEM`.
    pub language: String,
    /// Record the default microphone too.
    pub record_mic: bool,
    /// Resolution scale of recordings, one of `RECORD_SCALES`.
    pub record_scale: f64,
    pub record_fps: u32,
    /// Folder the save dialog opens in; empty = the user's Videos folder.
    pub record_folder: String,
    /// Extension picked last time in the save dialog ("mp4", "webm", "mkv", "gif").
    pub record_format: String,
    /// Also put the saved file on the clipboard, to paste it into a chat or a file manager.
    pub record_copy: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            zoom_hotkey: DEFAULT_ZOOM_HOTKEY.into(),
            draw_hotkey: DEFAULT_DRAW_HOTKEY.into(),
            record_hotkey: DEFAULT_RECORD_HOTKEY.into(),
            record_region_hotkey: DEFAULT_RECORD_REGION_HOTKEY.into(),
            zoom_start: 2.0,
            zoom_animate: true,
            flashlight_toggle: false,
            color: "red".into(),
            pen_width: 5.0,
            eraser_size: 30.0,
            font: "Sans Bold 36".into(),
            theme: Theme::ArcDark,
            tray: true,
            language: crate::i18n::DEFAULT.into(),
            record_mic: false,
            record_scale: 1.0,
            record_fps: 30,
            record_folder: String::new(),
            record_format: "mp4".into(),
            record_copy: false,
        }
    }
}

fn path() -> PathBuf {
    glib::user_config_dir().join("xoomit").join("config.ini")
}

impl Config {
    /// Missing file or missing keys fall back to the defaults.
    pub fn load() -> Self {
        let mut c = Self::default();
        let kf = glib::KeyFile::new();
        if kf.load_from_file(path(), glib::KeyFileFlags::NONE).is_err() {
            return c;
        }
        let s = |g: &str, k: &str| kf.string(g, k).ok().map(|v| v.to_string());
        if let Some(v) = s("zoom", "hotkey").filter(|v| parse(v).is_some()) {
            c.zoom_hotkey = v;
        }
        if let Some(v) = s("draw", "hotkey").filter(|v| parse(v).is_some()) {
            c.draw_hotkey = v;
        }
        if let Some(v) = s("record", "hotkey").filter(|v| parse(v).is_some()) {
            c.record_hotkey = v;
        }
        if let Some(v) = s("record", "region_hotkey").filter(|v| parse(v).is_some()) {
            c.record_region_hotkey = v;
        }
        if let Ok(v) = kf.boolean("record", "microphone") {
            c.record_mic = v;
        }
        if let Ok(v) = kf.double("record", "scale") {
            c.record_scale = nearest(RECORD_SCALES, v);
        }
        if let Ok(v) = kf.integer("record", "fps") {
            c.record_fps = *RECORD_FPS.iter().min_by_key(|f| (**f as i32 - v).abs()).unwrap();
        }
        if let Some(v) = s("record", "folder") {
            c.record_folder = v;
        }
        if let Some(v) = s("record", "format").filter(|v| crate::recorder::Format::from_ext(v).is_some()) {
            c.record_format = v;
        }
        if let Ok(v) = kf.boolean("record", "copy_to_clipboard") {
            c.record_copy = v;
        }
        if let Ok(v) = kf.double("zoom", "start") {
            c.zoom_start = v.clamp(1.25, 8.0);
        }
        if let Ok(v) = kf.boolean("zoom", "animate") {
            c.zoom_animate = v;
        }
        if let Some(v) = s("zoom", "flashlight") {
            c.flashlight_toggle = v == "toggle";
        }
        if let Some(v) = s("draw", "color").filter(|v| crate::canvas::color_by_id(v).is_some()) {
            c.color = v;
        }
        if let Ok(v) = kf.double("draw", "pen_width") {
            c.pen_width = v.clamp(1.0, 80.0);
        }
        if let Ok(v) = kf.double("draw", "eraser_size") {
            c.eraser_size = v.clamp(4.0, 400.0);
        }
        if let Some(v) = s("text", "font") {
            c.font = v;
        }
        if let Some(v) = s("general", "theme") {
            c.theme = match v.as_str() {
                "system" => Theme::System,
                "arc-light" => Theme::ArcLight,
                _ => Theme::ArcDark,
            };
        }
        if let Ok(v) = kf.boolean("general", "tray") {
            c.tray = v;
        }
        if let Some(v) = s("general", "language").filter(|v| !v.is_empty()) {
            c.language = v;
        }
        c
    }

    pub fn hotkey(&self, action: crate::Action) -> String {
        match action {
            crate::Action::ToggleZoom => self.zoom_hotkey.clone(),
            crate::Action::ToggleDraw => self.draw_hotkey.clone(),
            crate::Action::Record => self.record_hotkey.clone(),
            crate::Action::RecordRegion => self.record_region_hotkey.clone(),
        }
    }

    pub fn set_hotkey(&mut self, action: crate::Action, accel: String) {
        match action {
            crate::Action::ToggleZoom => self.zoom_hotkey = accel,
            crate::Action::ToggleDraw => self.draw_hotkey = accel,
            crate::Action::Record => self.record_hotkey = accel,
            crate::Action::RecordRegion => self.record_region_hotkey = accel,
        }
    }

    pub fn save(&self) {
        let kf = glib::KeyFile::new();
        kf.set_string("zoom", "hotkey", &self.zoom_hotkey);
        kf.set_double("zoom", "start", self.zoom_start);
        kf.set_boolean("zoom", "animate", self.zoom_animate);
        kf.set_string("zoom", "flashlight", if self.flashlight_toggle { "toggle" } else { "hold" });
        kf.set_string("draw", "hotkey", &self.draw_hotkey);
        kf.set_string("draw", "color", &self.color);
        kf.set_double("draw", "pen_width", self.pen_width);
        kf.set_double("draw", "eraser_size", self.eraser_size);
        kf.set_string("text", "font", &self.font);
        kf.set_string("record", "hotkey", &self.record_hotkey);
        kf.set_string("record", "region_hotkey", &self.record_region_hotkey);
        kf.set_boolean("record", "microphone", self.record_mic);
        kf.set_double("record", "scale", self.record_scale);
        kf.set_integer("record", "fps", self.record_fps as i32);
        kf.set_string("record", "folder", &self.record_folder);
        kf.set_string("record", "format", &self.record_format);
        kf.set_boolean("record", "copy_to_clipboard", self.record_copy);
        let theme = match self.theme {
            Theme::ArcDark => "arc-dark",
            Theme::ArcLight => "arc-light",
            Theme::System => "system",
        };
        kf.set_string("general", "theme", theme);
        kf.set_boolean("general", "tray", self.tray);
        kf.set_string("general", "language", &self.language);

        let p = path();
        let res = std::fs::create_dir_all(p.parent().unwrap())
            .and_then(|_| std::fs::write(&p, kf.to_data().as_str()));
        if let Err(e) = res {
            eprintln!("xoomit: could not save {}: {e}", p.display());
        }
    }
}

/// The value of `options` closest to `v`.
fn nearest(options: &[f64], v: f64) -> f64 {
    *options
        .iter()
        .min_by(|a, b| (*a - v).abs().total_cmp(&(*b - v).abs()))
        .unwrap()
}

// ---------------------------------------------------------------------------
// Hotkeys as GTK accelerator strings ("<Primary>1", "<Super><Shift>z").

/// Modifiers a hotkey may use.
fn hotkey_mods() -> gdk::ModifierType {
    gdk::ModifierType::SHIFT_MASK
        | gdk::ModifierType::CONTROL_MASK
        | gdk::ModifierType::MOD1_MASK
        | gdk::ModifierType::SUPER_MASK
}

/// (keyval, modifiers), or None if the string is not a valid accelerator.
pub fn parse(accel: &str) -> Option<(u32, gdk::ModifierType)> {
    let (key, mods) = gtk::accelerator_parse(accel);
    (key != 0).then_some((key, mods & hotkey_mods()))
}

/// Human readable form, e.g. "Ctrl+1".
pub fn label(accel: &str) -> String {
    parse(accel)
        .and_then(|(k, m)| gtk::accelerator_get_label(k, m))
        .map(|s| s.to_string())
        .unwrap_or_else(|| crate::i18n::tr("shortcut.unassigned"))
}

/// Keyval and modifiers of a key press, normalised the same way `parse`
/// does: the key's unshifted symbol (Ctrl+Shift+1 is "1", not "!").
pub fn event_accel(ev: &gdk::EventKey) -> (u32, gdk::ModifierType) {
    let display = gdk::Display::default();
    let keymap = display.as_ref().and_then(gdk::Keymap::for_display);
    let base = keymap
        .as_ref()
        .and_then(|km| {
            km.entries_for_keycode(ev.hardware_keycode() as u32)
                .into_iter()
                .find(|(k, _)| k.group() == 0 && k.level() == 0)
                .map(|(_, kv)| kv)
        })
        .unwrap_or(*ev.keyval());
    let base = *gdk::keys::Key::from(base).to_lower();

    let mut mods = ev.state();
    if let Some(km) = &keymap {
        km.add_virtual_modifiers(&mut mods);
    }
    if mods.contains(gdk::ModifierType::MOD4_MASK) {
        mods |= gdk::ModifierType::SUPER_MASK;
    }
    (base, mods & hotkey_mods())
}

pub fn matches(accel: &str, ev: &gdk::EventKey) -> bool {
    parse(accel).is_some_and(|a| a == event_accel(ev))
}

/// X keysym and X modifier mask for XGrabKey. On X11 GDK keyvals are keysyms.
pub fn x_binding(accel: &str) -> Option<(u32, u16)> {
    let (key, mods) = parse(accel)?;
    let mut x = 0u16;
    if mods.contains(gdk::ModifierType::SHIFT_MASK) {
        x |= 1;
    }
    if mods.contains(gdk::ModifierType::CONTROL_MASK) {
        x |= 4;
    }
    if mods.contains(gdk::ModifierType::MOD1_MASK) {
        x |= 8;
    }
    if mods.contains(gdk::ModifierType::SUPER_MASK) {
        x |= 64; // Mod4
    }
    Some((key, x))
}
