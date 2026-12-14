// xoomit - On-screen zoom and annotation tool for X11
// Copyright (C) 2026 Sara01-s
//
// This program is free software; you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation; either version 2 of the License, or
// (at your option) any later version.

//! User settings, stored in `~/.config/xoomit/config.ini` (GLib key file).
//! Every change in the settings window is saved right away.

use std::path::{Path, PathBuf};

use gtk::gdk;
use gtk::glib;

pub const DEFAULT_ZOOM_HOTKEY: &str = "<Primary>1";
pub const DEFAULT_DRAW_HOTKEY: &str = "<Primary>2";
pub const DEFAULT_RECORD_HOTKEY: &str = "<Primary>5";
pub const DEFAULT_RECORD_REGION_HOTKEY: &str = "<Primary><Shift>5";
pub const DEFAULT_LIVE_ZOOM_HOTKEY: &str = "<Primary>4";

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
        crate::Action::LiveZoom => DEFAULT_LIVE_ZOOM_HOTKEY,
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
    pub live_zoom_hotkey: String,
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
    /// Encode recordings on the graphics card (VAAPI) when it can: barely
    /// uses the processor. False: x264 on the processor, smaller files.
    pub record_gpu: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            zoom_hotkey: DEFAULT_ZOOM_HOTKEY.into(),
            draw_hotkey: DEFAULT_DRAW_HOTKEY.into(),
            record_hotkey: DEFAULT_RECORD_HOTKEY.into(),
            record_region_hotkey: DEFAULT_RECORD_REGION_HOTKEY.into(),
            live_zoom_hotkey: DEFAULT_LIVE_ZOOM_HOTKEY.into(),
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
            record_gpu: true,
        }
    }
}

fn path() -> PathBuf {
    glib::user_config_dir().join("xoomit").join("config.ini")
}

impl Config {
    /// Missing file or missing keys fall back to the defaults.
    pub fn load() -> Self {
        Self::load_from(&path())
    }

    /// A missing file gives the defaults. A file that exists but cannot be
    /// parsed also gives the defaults, but is first copied to `<file>.bak`
    /// so the next `save()` does not destroy the user's settings.
    fn load_from(path: &Path) -> Self {
        let Ok(bytes) = std::fs::read(path) else { return Self::default() };
        Self::try_from_bytes(&bytes).unwrap_or_else(|| {
            let bak = path.with_extension("ini.bak");
            match std::fs::write(&bak, &bytes) {
                Ok(()) => eprintln!("xoomit: {} is invalid; a copy was kept in {}", path.display(), bak.display()),
                Err(e) => eprintln!("xoomit: {} is invalid and could not be backed up: {e}", path.display()),
            }
            Self::default()
        })
    }

    #[cfg(test)]
    fn from_bytes(bytes: &[u8]) -> Self {
        Self::try_from_bytes(bytes).unwrap_or_default()
    }

    /// Parses the contents of a config file (a UTF-8 BOM is ignored).
    /// `None` if the file is not valid key-file syntax.
    fn try_from_bytes(bytes: &[u8]) -> Option<Self> {
        let mut c = Self::default();
        let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
        let kf = glib::KeyFile::new();
        kf.load_from_bytes(&glib::Bytes::from(bytes), glib::KeyFileFlags::NONE).ok()?;
        let s = |g: &str, k: &str| kf.string(g, k).ok().map(|v| v.to_string());
        if let Some(v) = s("zoom", "hotkey").filter(|v| valid_hotkey(v)) {
            c.zoom_hotkey = v;
        }
        if let Some(v) = s("draw", "hotkey").filter(|v| valid_hotkey(v)) {
            c.draw_hotkey = v;
        }
        if let Some(v) = s("record", "hotkey").filter(|v| valid_hotkey(v)) {
            c.record_hotkey = v;
        }
        if let Some(v) = s("record", "region_hotkey").filter(|v| valid_hotkey(v)) {
            c.record_region_hotkey = v;
        }
        if let Some(v) = s("zoom", "live_hotkey").filter(|v| valid_hotkey(v)) {
            c.live_zoom_hotkey = v;
        }
        if let Ok(v) = kf.boolean("record", "microphone") {
            c.record_mic = v;
        }
        if let Ok(v) = kf.double("record", "scale") {
            c.record_scale = nearest(RECORD_SCALES, v);
        }
        if let Ok(v) = kf.integer("record", "fps") {
            c.record_fps = *RECORD_FPS.iter().min_by_key(|f| (**f as i64 - v as i64).abs()).unwrap();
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
        if let Some(v) = s("record", "encoder") {
            c.record_gpu = v != "cpu";
        }
        if let Some(v) = kf.double("zoom", "start").ok().filter(|v| !v.is_nan()) {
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
        if let Some(v) = kf.double("draw", "pen_width").ok().filter(|v| !v.is_nan()) {
            c.pen_width = v.clamp(1.0, 80.0);
        }
        if let Some(v) = kf.double("draw", "eraser_size").ok().filter(|v| !v.is_nan()) {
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
        // Only a file that sets hotkeys can contain duplicates (defaults are unique).
        if ["zoom", "draw", "record"].iter().any(|g| kf.has_key(g, "hotkey").unwrap_or(false))
            || kf.has_key("record", "region_hotkey").unwrap_or(false)
            || kf.has_key("zoom", "live_hotkey").unwrap_or(false)
        {
            c.dedupe_hotkeys();
        }
        Some(c)
    }

    pub fn hotkey(&self, action: crate::Action) -> String {
        match action {
            crate::Action::ToggleZoom => self.zoom_hotkey.clone(),
            crate::Action::ToggleDraw => self.draw_hotkey.clone(),
            crate::Action::Record => self.record_hotkey.clone(),
            crate::Action::RecordRegion => self.record_region_hotkey.clone(),
            crate::Action::LiveZoom => self.live_zoom_hotkey.clone(),
        }
    }

    /// Two actions on the same key would leave one of them dead without any
    /// warning (X lets one client grab a key twice). Later ones go back to
    /// their default, or to "unassigned" if the default is taken too.
    fn dedupe_hotkeys(&mut self) {
        let current = crate::Action::ALL.map(|a| self.hotkey(a));
        let fixed = resolve_duplicates(current.clone(), crate::Action::ALL.map(default_hotkey), |a| parse(a));
        for (i, action) in crate::Action::ALL.into_iter().enumerate() {
            if fixed[i] != current[i] {
                eprintln!("xoomit: the hotkey of {action:?} was already in use; using {:?}", fixed[i]);
                self.set_hotkey(action, fixed[i].clone());
            }
        }
    }

    /// True if `accel` is already the hotkey of an action other than `action`.
    pub fn hotkey_taken(&self, action: crate::Action, accel: &str) -> bool {
        let Some(b) = parse(accel) else { return false };
        crate::Action::ALL.into_iter().filter(|a| *a != action).any(|a| parse(&self.hotkey(a)) == Some(b))
    }

    pub fn set_hotkey(&mut self, action: crate::Action, accel: String) {
        match action {
            crate::Action::ToggleZoom => self.zoom_hotkey = accel,
            crate::Action::ToggleDraw => self.draw_hotkey = accel,
            crate::Action::Record => self.record_hotkey = accel,
            crate::Action::RecordRegion => self.record_region_hotkey = accel,
            crate::Action::LiveZoom => self.live_zoom_hotkey = accel,
        }
    }

    pub fn save(&self) {
        let kf = glib::KeyFile::new();
        kf.set_string("zoom", "hotkey", &self.zoom_hotkey);
        kf.set_string("zoom", "live_hotkey", &self.live_zoom_hotkey);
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
        kf.set_string("record", "encoder", if self.record_gpu { "gpu" } else { "cpu" });
        let theme = match self.theme {
            Theme::ArcDark => "arc-dark",
            Theme::ArcLight => "arc-light",
            Theme::System => "system",
        };
        kf.set_string("general", "theme", theme);
        kf.set_boolean("general", "tray", self.tray);
        kf.set_string("general", "language", &self.language);

        let p = path();
        let res = std::fs::create_dir_all(p.parent().unwrap()).and_then(|_| write_atomic(&p, kf.to_data().as_bytes()));
        if let Err(e) = res {
            eprintln!("xoomit: could not save {}: {e}", p.display());
        }
    }
}

/// Writes through a temporary file and a rename, so a crash or a full disk
/// never leaves a truncated file behind.
fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("ini.tmp");
    let res = std::fs::write(&tmp, data).and_then(|_| std::fs::rename(&tmp, path));
    if res.is_err() {
        std::fs::remove_file(&tmp).ok();
    }
    res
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

/// Walks the hotkeys in order; one that repeats an earlier key goes back to
/// its default, or to "" (unassigned) if the default is taken as well.
fn resolve_duplicates<K: PartialEq, const N: usize>(
    mut keys: [String; N],
    defaults: [&str; N],
    parse: impl Fn(&str) -> Option<K>,
) -> [String; N] {
    for i in 0..keys.len() {
        let taken = |keys: &[String; N], accel: &str| {
            let k = parse(accel);
            k.is_some() && keys[..i].iter().any(|o| parse(o) == k)
        };
        if taken(&keys, &keys[i]) {
            keys[i] = if taken(&keys, defaults[i]) { String::new() } else { defaults[i].to_string() };
        }
    }
    keys
}

/// A hotkey that is safe to grab globally: it parses, uses at least one of
/// Ctrl/Alt/Super (a bare "a" would be stolen from every application) and
/// has no modifier that `parse` would silently drop (Hyper, Meta, Release...).
pub fn valid_hotkey(accel: &str) -> bool {
    let (key, raw) = gtk::accelerator_parse(accel);
    key != 0 && mods_ok(raw)
}

/// At least one of Ctrl/Alt/Super, and nothing `parse` would drop.
fn mods_ok(raw: gdk::ModifierType) -> bool {
    let needed = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::MOD1_MASK | gdk::ModifierType::SUPER_MASK;
    raw.intersects(needed) && (raw & !hotkey_mods()).is_empty()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str) -> Config {
        Config::from_bytes(text.as_bytes())
    }

    #[test]
    fn nan_values_fall_back_to_defaults() {
        let d = Config::default();
        let c = load("[zoom]\nstart=nan\n[draw]\npen_width=nan\neraser_size=NaN\n");
        assert_eq!(c.zoom_start, d.zoom_start);
        assert_eq!(c.pen_width, d.pen_width);
        assert_eq!(c.eraser_size, d.eraser_size);
    }

    #[test]
    fn infinite_values_are_clamped() {
        let c = load("[zoom]\nstart=inf\n[draw]\npen_width=-inf\n");
        assert_eq!(c.zoom_start, 8.0);
        assert_eq!(c.pen_width, 1.0);
    }

    #[test]
    fn extreme_fps_does_not_overflow() {
        for v in [i32::MIN, i32::MAX, -5, 0] {
            let c = load(&format!("[record]\nfps={v}\n"));
            assert!(RECORD_FPS.contains(&c.record_fps));
        }
    }

    #[test]
    fn utf8_bom_does_not_hide_the_first_group() {
        let mut bytes = b"\xEF\xBB\xBF".to_vec();
        bytes.extend_from_slice(b"[zoom]\nstart=3\n");
        assert_eq!(Config::from_bytes(&bytes).zoom_start, 3.0);
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("xoomit-cfg-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn invalid_config_is_backed_up_before_defaults_take_over() {
        let dir = temp_dir("bak");
        let file = dir.join("config.ini");
        let bad = b"[draw]\npen_width=9\nthis line has no equals\n";
        std::fs::write(&file, bad).unwrap();

        let c = Config::load_from(&file);
        assert_eq!(c.pen_width, Config::default().pen_width);
        assert_eq!(std::fs::read(dir.join("config.ini.bak")).unwrap(), bad);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn valid_or_missing_config_creates_no_backup() {
        let dir = temp_dir("nobak");
        let file = dir.join("config.ini");
        Config::load_from(&file); // missing
        std::fs::write(&file, "[draw]\npen_width=9\n").unwrap();
        assert_eq!(Config::load_from(&file).pen_width, 9.0);
        assert!(!dir.join("config.ini.bak").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn atomic_write_replaces_the_file_and_leaves_no_temp() {
        let dir = temp_dir("atomic");
        let file = dir.join("config.ini");
        std::fs::write(&file, "old").unwrap();
        write_atomic(&file, b"new").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
        assert!(!dir.join("config.ini.tmp").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn garbage_input_never_panics() {
        for input in [&b""[..], b"\xff\xfe\x00", b"[", b"=", b"[zoom]\nstart\n", b"start=3\n"] {
            let _ = Config::from_bytes(input);
        }
    }
}

#[cfg(test)]
mod hotkey_tests {
    use super::*;
    use crate::Action;

    // Stand-in for GTK parsing (which needs a display): case-insensitive.
    fn fake(a: &str) -> Option<String> {
        (!a.is_empty()).then(|| a.to_lowercase())
    }
    fn keys(a: [&str; 4]) -> [String; 4] {
        a.map(String::from)
    }
    const DEFAULTS: [&str; 4] = ["d0", "d1", "d2", "d3"];

    #[test]
    fn duplicate_goes_back_to_its_default() {
        let r = resolve_duplicates(keys(["x", "X", "d2", "d3"]), DEFAULTS, fake);
        assert_eq!(r, keys(["x", "d1", "d2", "d3"]));
    }

    #[test]
    fn duplicate_whose_default_is_taken_becomes_unassigned() {
        let r = resolve_duplicates(keys(["d1", "d1", "d2", "d3"]), DEFAULTS, fake);
        assert_eq!(r, keys(["d1", "", "d2", "d3"]));
    }

    #[test]
    fn unique_hotkeys_and_unassigned_ones_are_untouched() {
        let k = keys(["a", "b", "", ""]);
        assert_eq!(resolve_duplicates(k.clone(), DEFAULTS, fake), k);
    }

    #[test]
    fn defaults_are_unique() {
        let all = Action::ALL.map(default_hotkey);
        let r = resolve_duplicates(all.map(String::from), all, |a| Some(a.to_string()));
        assert_eq!(r, all.map(String::from));
    }

    #[test]
    fn modifier_rules() {
        use gdk::ModifierType as M;
        assert!(mods_ok(M::CONTROL_MASK));
        assert!(mods_ok(M::SUPER_MASK | M::SHIFT_MASK));
        assert!(mods_ok(M::MOD1_MASK));
        assert!(!mods_ok(M::empty())); // bare key
        assert!(!mods_ok(M::SHIFT_MASK)); // shift alone
        assert!(!mods_ok(M::CONTROL_MASK | M::HYPER_MASK)); // would be dropped
        assert!(!mods_ok(M::META_MASK | M::CONTROL_MASK));
        assert!(!mods_ok(M::RELEASE_MASK | M::CONTROL_MASK));
    }
}
