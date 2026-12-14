// xoomit - On-screen zoom and annotation tool for X11
// Copyright (C) 2026 Sara01-s
//
// This program is free software; you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation; either version 2 of the License, or
// (at your option) any later version.

//! Settings window: one tab per action (Zoom, Draw, Text, Record) plus General and
//! About. All text comes from `i18n::tr`. Plain GTK widgets so it follows the GTK theme (Arc-Dark by
//! default); the only custom CSS is for titles, rows and keycaps, and it
//! derives its colors from the theme. Changes apply and save immediately.

use std::cell::Cell;
use std::rc::Rc;

use gtk::gdk::{self, keys::constants as k};
use gtk::glib::Propagation;
use gtk::prelude::*;

use crate::config::{self, Theme};
use crate::i18n::{self, tr, trf};
use crate::{autostart, canvas, icon, Action, App};

const CSS: &str = r#"
.xoomit-title { font-size: 1.55em; font-weight: bold; }
.xoomit-subtitle { margin-bottom: 6px; }
.xoomit-heading { font-weight: bold; margin-top: 14px; margin-bottom: 2px; }
.xoomit-sub { font-size: 0.9em; }
.xoomit-list row { padding: 9px 14px; }
.xoomit-keycap {
    border: 1px solid alpha(currentColor, 0.30);
    border-bottom-width: 2px;
    border-radius: 4px;
    padding: 1px 7px;
    background-color: alpha(currentColor, 0.07);
    font-size: 0.9em;
}
.xoomit-tab { padding: 4px 6px; }
.xoomit-shortcut { min-width: 120px; }
.xoomit-swatch { padding: 3px; min-width: 0; min-height: 0; }
"#;

pub struct Settings {
    pub window: gtk::ApplicationWindow,
    pub notebook: gtk::Notebook,
    /// "Shortcut in use" icon of each action, in `Action::ALL` order.
    warnings: Vec<gtk::Image>,
    record_mic: gtk::Switch,
}

impl Settings {
    pub fn set_grab_status(&self, action: Action, ok: bool) {
        self.warnings[action as usize].set_visible(!ok);
    }

    /// The microphone can also be switched from the tray menu.
    pub fn set_record_mic(&self, on: bool) {
        if self.record_mic.is_active() != on {
            self.record_mic.set_active(on);
        }
    }
}

pub fn build(app: &Rc<App>) -> Settings {
    install_css();

    let window = gtk::ApplicationWindow::new(&app.gtk_app);
    window.set_title(&tr("window.title"));
    window.set_default_size(860, 620);
    window.set_position(gtk::WindowPosition::Center);
    if let Some(pb) = icon::pixbuf(64) {
        window.set_icon(Some(&pb));
    }
    // Closing only hides: xoomit keeps running (tray / hotkeys).
    window.connect_delete_event(|w, _| {
        w.hide();
        Propagation::Stop
    });

    let notebook = gtk::Notebook::new();
    notebook.set_tab_pos(gtk::PositionType::Left);
    notebook.set_show_border(false);

    let (zoom_page, zoom_warning, live_warning) = zoom_page(app);
    let (draw_page, draw_warning) = draw_page(app);
    notebook.append_page(&zoom_page, Some(&tab("zoom-in-symbolic", &tr("tab.zoom"))));
    notebook.append_page(&draw_page, Some(&tab("document-edit-symbolic", &tr("tab.draw"))));
    notebook.append_page(&text_page(app), Some(&tab("insert-text-symbolic", &tr("tab.text"))));
    let (record_page, record_warnings, record_mic) = record_page(app);
    notebook.append_page(&record_page, Some(&tab("media-record-symbolic", &tr("tab.record"))));
    notebook.append_page(&general_page(app), Some(&tab("preferences-system-symbolic", &tr("tab.general"))));
    notebook.append_page(&about_page(), Some(&tab("help-about-symbolic", &tr("tab.about"))));

    window.add(&notebook);
    notebook.show_all();

    let mut warnings = vec![zoom_warning, draw_warning];
    warnings.extend(record_warnings);
    warnings.push(live_warning); // Action::LiveZoom comes last
    let settings = Settings { window, notebook, warnings, record_mic };
    for action in Action::ALL {
        settings.set_grab_status(action, app.grab_ok(action));
    }
    settings
}

fn install_css() {
    let provider = gtk::CssProvider::new();
    if provider.load_from_data(CSS.as_bytes()).is_err() {
        return;
    }
    if let Some(screen) = gdk::Screen::default() {
        gtk::StyleContext::add_provider_for_screen(
            &screen,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

// ---------------------------------------------------------------------------
// Pages

fn zoom_page(app: &Rc<App>) -> (gtk::ScrolledWindow, gtk::Image, gtk::Image) {
    let (scroll, page) = page(&tr("tab.zoom"), &tr("zoom.description"));

    let (shortcut, warning) = shortcut_editor(app, Action::ToggleZoom);
    let (live, live_warning) = shortcut_editor(app, Action::LiveZoom);
    group(
        &page,
        &tr("common.shortcuts"),
        &[
            row(&tr("zoom.toggle"), Some(&tr("common.works_everywhere")), &shortcut),
            row(&tr("zoom.live"), Some(&tr("zoom.live.sub")), &live),
        ],
    );

    let level = spin(1.25, 8.0, 0.25, 2, app.config.borrow().zoom_start, "x");
    {
        let app = app.clone();
        level.0.connect_value_changed(move |s| {
            app.config.borrow_mut().zoom_start = s.value();
            app.save();
        });
    }
    let animate = switch(app.config.borrow().zoom_animate);
    {
        let app = app.clone();
        animate.connect_active_notify(move |s| {
            app.config.borrow_mut().zoom_animate = s.is_active();
            app.save();
        });
    }
    let flashlight = gtk::ComboBoxText::new();
    flashlight.append(Some("hold"), &tr("zoom.flashlight.hold"));
    flashlight.append(Some("toggle"), &tr("zoom.flashlight.toggle"));
    flashlight.set_active_id(Some(if app.config.borrow().flashlight_toggle { "toggle" } else { "hold" }));
    {
        let app = app.clone();
        flashlight.connect_changed(move |c| {
            app.config.borrow_mut().flashlight_toggle = c.active_id().as_deref() == Some("toggle");
            app.save();
        });
    }
    group(
        &page,
        &tr("zoom.behavior"),
        &[
            row(&tr("zoom.start"), Some(&tr("zoom.start.sub")), &level.1),
            row(&tr("zoom.animate"), Some(&tr("zoom.animate.sub")), &animate),
            row(&tr("zoom.flashlight"), Some(&tr("zoom.flashlight.sub")), &flashlight),
        ],
    );

    controls(
        &page,
        &[
            ("zoom.ctl.zoom", &["@key.wheel", "↑", "↓"], OR),
            ("zoom.ctl.pan", &["@key.move_mouse"], ""),
            ("zoom.ctl.freeze", &["@key.left_click"], ""),
            ("zoom.ctl.flashlight", &["F"], ""),
            ("zoom.ctl.mirror", &["M", "V"], "/"),
            ("zoom.ctl.boards", &["W", "K"], OR),
            ("zoom.ctl.flashlight_size", &["F+@key.wheel"], ""),
            ("zoom.ctl.exit", &["Esc", "@key.right_click"], OR),
        ],
    );
    let (still, draw, live) = {
        let c = app.config.borrow();
        (config::label(&c.zoom_hotkey), config::label(&c.draw_hotkey), config::label(&c.live_zoom_hotkey))
    };
    controls_titled(
        &page,
        &tr("zoom.live.controls"),
        &[
            ("zoom.live.ctl.zoom", &["Ctrl+↑", "Ctrl+↓", "Ctrl+@key.wheel"], OR),
            ("zoom.live.ctl.use", &["@key.move_mouse"], ""),
            ("zoom.ctl.flashlight", &["F"], ""),
            ("zoom.ctl.flashlight_size", &["F+@key.wheel"], ""),
            ("zoom.live.ctl.still", &[&still], ""),
            ("zoom.live.ctl.draw", &[&draw], ""),
            ("zoom.live.ctl.exit", &["Esc", &live], OR),
        ],
    );
    (scroll, warning, live_warning)
}

fn draw_page(app: &Rc<App>) -> (gtk::ScrolledWindow, gtk::Image) {
    let (scroll, page) = page(&tr("tab.draw"), &tr("draw.description"));

    let (shortcut, warning) = shortcut_editor(app, Action::ToggleDraw);
    group(
        &page,
        &tr("common.shortcut"),
        &[row(&tr("draw.toggle"), Some(&tr("common.works_everywhere")), &shortcut)],
    );

    let width = spin(1.0, 80.0, 1.0, 0, app.config.borrow().pen_width, "px");
    {
        let app = app.clone();
        width.0.connect_value_changed(move |s| {
            app.config.borrow_mut().pen_width = s.value();
            app.save();
        });
    }
    let eraser = spin(4.0, 400.0, 2.0, 0, app.config.borrow().eraser_size, "px");
    {
        let app = app.clone();
        eraser.0.connect_value_changed(move |s| {
            app.config.borrow_mut().eraser_size = s.value();
            app.save();
        });
    }
    let heading = group(
        &page,
        &tr("draw.defaults"),
        &[
            row(&tr("draw.color"), None, &color_picker(app)),
            row(&tr("draw.pen_width"), Some(&tr("draw.pen_width.sub")), &width.1),
            row(&tr("draw.eraser_size"), Some(&tr("draw.eraser_size.sub")), &eraser.1),
        ],
    );
    heading.set_tooltip_text(Some(&tr("draw.defaults.tooltip")));

    controls(
        &page,
        &[
            ("draw.ctl.pen", &["@key.drag"], ""),
            ("draw.ctl.line", &["@key.shift+@key.drag"], ""),
            ("draw.ctl.arrow", &["Ctrl+@key.shift+@key.drag"], ""),
            ("draw.ctl.arrow_head", &["Ctrl+@key.shift+@key.right_click"], ""),
            ("draw.ctl.rect", &["Ctrl+@key.drag"], ""),
            ("draw.ctl.ellipse", &["Tab+@key.drag"], ""),
            ("draw.ctl.eraser", &["E"], ""),
            ("draw.ctl.size", &["@key.wheel"], ""),
            ("draw.ctl.color", &["R", "G", "B", "O", "Y", "P"], ""),
            ("draw.ctl.rotate", &["Ctrl+R", "Ctrl+Shift+R"], "/"),
            ("draw.ctl.undo", &["Ctrl+Z", "Ctrl+Y"], "/"),
            ("draw.ctl.boards", &["W", "K"], OR),
            ("draw.ctl.clear", &["@key.delete"], ""),
            ("draw.ctl.back_to_zoom", &["@key.right_click"], ""),
            ("draw.ctl.exit", &["Esc"], ""),
        ],
    );
    (scroll, warning)
}

fn text_page(app: &Rc<App>) -> gtk::ScrolledWindow {
    let (scroll, page) = page(&tr("tab.text"), &tr("text.description"));

    let font = gtk::FontButton::new();
    font.set_font(&app.config.borrow().font);
    font.set_use_font(true);
    font.set_title(&tr("text.font_dialog"));
    {
        let app = app.clone();
        font.connect_font_set(move |b| {
            if let Some(f) = b.font() {
                app.config.borrow_mut().font = f.to_string();
                app.save();
            }
        });
    }
    group(
        &page,
        &tr("text.font"),
        &[row(&tr("text.font_row"), Some(&tr("text.font_row.sub")), &font)],
    );

    controls(
        &page,
        &[
            ("text.ctl.start", &["T"], ""),
            ("text.ctl.start_right", &["Ctrl+T"], ""),
            ("text.ctl.newline", &["@key.enter"], ""),
            ("text.ctl.backspace", &["@key.backspace"], ""),
            ("text.ctl.size", &["@key.wheel"], ""),
            ("text.ctl.finish", &["Esc", "@key.click"], OR),
        ],
    );
    scroll
}

fn record_page(app: &Rc<App>) -> (gtk::ScrolledWindow, [gtk::Image; 2], gtk::Switch) {
    let (scroll, page) = page(&tr("tab.record"), &tr("record.description"));

    let (screen, screen_warning) = shortcut_editor(app, Action::Record);
    let (area, area_warning) = shortcut_editor(app, Action::RecordRegion);
    group(
        &page,
        &tr("common.shortcut"),
        &[
            row(&tr("record.toggle"), Some(&tr("record.toggle.sub")), &screen),
            row(&tr("record.toggle_region"), Some(&tr("record.toggle_region.sub")), &area),
        ],
    );

    let mic = switch(app.config.borrow().record_mic);
    {
        let app = app.clone();
        mic.connect_active_notify(move |s| {
            if app.config.borrow().record_mic != s.is_active() {
                app.set_record_mic(s.is_active());
            }
        });
    }

    // Resolution scale: the subtitle shows what it means on the main screen.
    let (mw, mh) = gdk::Display::default()
        .and_then(|d| d.primary_monitor().or_else(|| d.monitor(0)))
        .map(|m| (m.geometry().width(), m.geometry().height()))
        .unwrap_or((1920, 1080));
    let scale_hint = move |v: f64| {
        let size = format!("{} × {}", even(mw as f64 * v), even(mh as f64 * v));
        trf("record.scale.sub", &[("size", &size)])
    };
    let scale = gtk::ComboBoxText::new();
    for v in config::RECORD_SCALES {
        scale.append(Some(&v.to_string()), &format!("{}%", (v * 100.0).round()));
    }
    scale.set_active_id(Some(&app.config.borrow().record_scale.to_string()));
    let scale_row = row(&tr("record.scale"), Some(&scale_hint(app.config.borrow().record_scale)), &scale);
    {
        let app = app.clone();
        let sub = row_subtitle(&scale_row);
        scale.connect_changed(move |c| {
            if let Some(v) = c.active_id().and_then(|id| id.parse::<f64>().ok()) {
                app.config.borrow_mut().record_scale = v;
                app.save();
                if let Some(l) = &sub {
                    l.set_text(&scale_hint(v));
                }
            }
        });
    }

    let fps = gtk::ComboBoxText::new();
    for v in config::RECORD_FPS {
        fps.append(Some(&v.to_string()), &trf("record.fps.value", &[("fps", &v.to_string())]));
    }
    fps.set_active_id(Some(&app.config.borrow().record_fps.to_string()));
    {
        let app = app.clone();
        fps.connect_changed(move |c| {
            if let Some(v) = c.active_id().and_then(|id| id.parse::<u32>().ok()) {
                app.config.borrow_mut().record_fps = v;
                app.save();
            }
        });
    }
    let encoder = gtk::ComboBoxText::new();
    encoder.append(Some("gpu"), &tr("record.encoder.gpu"));
    encoder.append(Some("cpu"), &tr("record.encoder.cpu"));
    encoder.set_active_id(Some(if app.config.borrow().record_gpu { "gpu" } else { "cpu" }));
    {
        let app = app.clone();
        encoder.connect_changed(move |c| {
            app.config.borrow_mut().record_gpu = c.active_id().as_deref() != Some("cpu");
            app.save();
        });
    }
    group(
        &page,
        &tr("record.video"),
        &[
            row(&tr("record.mic"), Some(&tr("record.mic.sub")), &mic),
            scale_row,
            row(&tr("record.fps"), Some(&tr("record.fps.sub")), &fps),
            row(&tr("record.encoder"), Some(&tr("record.encoder.sub")), &encoder),
        ],
    );

    let folder = gtk::FileChooserButton::new(&tr("record.folder"), gtk::FileChooserAction::SelectFolder);
    let current = app.config.borrow().record_folder.clone();
    let current = if current.is_empty() {
        gtk::glib::user_special_dir(gtk::glib::UserDirectory::Videos).unwrap_or_else(gtk::glib::home_dir)
    } else {
        current.into()
    };
    folder.set_filename(&current);
    folder.set_width_chars(16);
    {
        let app = app.clone();
        folder.connect_file_set(move |b| {
            if let Some(f) = b.filename() {
                app.config.borrow_mut().record_folder = f.display().to_string();
                app.save();
            }
        });
    }
    let copy = switch(app.config.borrow().record_copy);
    {
        let app = app.clone();
        copy.connect_active_notify(move |s| {
            app.config.borrow_mut().record_copy = s.is_active();
            app.save();
        });
    }
    group(
        &page,
        &tr("record.saving_group"),
        &[
            row(&tr("record.folder"), Some(&tr("record.folder.sub")), &folder),
            row(&tr("record.copy"), Some(&tr("record.copy.sub")), &copy),
        ],
    );

    controls_titled(
        &page,
        &tr("record.picking"),
        &[
            ("record.ctl.area", &["@key.drag"], ""),
            ("record.ctl.screen", &["@key.click"], ""),
            ("record.ctl.cancel", &["Esc", "@key.right_click"], OR),
        ],
    );
    (scroll, [screen_warning, area_warning], mic)
}

/// Rounds down to an even number, like the recorder does.
fn even(v: f64) -> i32 {
    (v / 2.0).floor() as i32 * 2
}

/// The subtitle label of a `row`, to update it later.
fn row_subtitle(r: &gtk::ListBoxRow) -> Option<gtk::Label> {
    let line = r.child()?.downcast::<gtk::Box>().ok()?;
    let text = line.children().into_iter().next()?.downcast::<gtk::Box>().ok()?;
    text.children().into_iter().nth(1)?.downcast::<gtk::Label>().ok()
}

fn general_page(app: &Rc<App>) -> gtk::ScrolledWindow {
    let (scroll, page) = page(&tr("tab.general"), &tr("general.description"));

    let startup = switch(autostart::is_enabled());
    startup.connect_active_notify(|s| {
        if let Err(e) = autostart::set_enabled(s.is_active()) {
            eprintln!("xoomit: autostart: {e}");
            s.set_active(autostart::is_enabled());
        }
    });
    group(
        &page,
        &tr("general.startup"),
        &[row(&tr("general.autostart"), Some(&tr("general.autostart.sub")), &startup)],
    );

    let tray = switch(app.config.borrow().tray);
    {
        let app = app.clone();
        tray.connect_active_notify(move |s| {
            app.config.borrow_mut().tray = s.is_active();
            app.save();
            app.update_tray();
        });
    }
    group(
        &page,
        &tr("general.tray"),
        &[row(&tr("general.tray_icon"), Some(&tr("general.tray_icon.sub")), &tray)],
    );

    let theme = gtk::ComboBoxText::new();
    let dark = crate::theme_installed("Arc-Dark");
    let light = crate::theme_installed("Arc");
    if dark {
        theme.append(Some("arc-dark"), &tr("general.theme.arc"));
    }
    if light {
        theme.append(Some("arc-light"), &tr("general.theme.arc_light"));
    }
    theme.append(Some("system"), &tr("general.theme.system"));
    let arc = dark || light;
    let current = match app.config.borrow().theme {
        Theme::ArcDark if dark => "arc-dark",
        Theme::ArcLight if light => "arc-light",
        _ => "system",
    };
    theme.set_active_id(Some(current));
    theme.set_sensitive(arc);
    {
        let app = app.clone();
        theme.connect_changed(move |c| {
            let t = match c.active_id().as_deref() {
                Some("arc-dark") => Theme::ArcDark,
                Some("arc-light") => Theme::ArcLight,
                _ => Theme::System,
            };
            app.config.borrow_mut().theme = t;
            app.save();
            app.apply_theme();
        });
    }
    let theme_hint = tr(if arc { "general.theme.sub" } else { "general.theme.no_arc" });

    let language = gtk::ComboBoxText::new();
    language.append(Some(i18n::SYSTEM), &tr("general.language.system"));
    for (code, name) in i18n::available() {
        language.append(Some(&code), &name);
    }
    language.set_active_id(Some(&app.config.borrow().language));
    {
        let app = app.clone();
        language.connect_changed(move |c| {
            if let Some(id) = c.active_id() {
                // Rebuilds this window, so do it once the signal is done.
                let app = app.clone();
                gtk::glib::idle_add_local_once(move || app.set_language(&id));
            }
        });
    }
    group(
        &page,
        &tr("general.appearance"),
        &[
            row(&tr("general.language"), Some(&tr("general.language.sub")), &language),
            row(&tr("general.theme"), Some(&theme_hint), &theme),
        ],
    );

    let quit = gtk::Button::with_label(&tr("general.quit"));
    quit.style_context().add_class("destructive-action");
    quit.set_halign(gtk::Align::End);
    quit.set_margin_top(18);
    {
        let app = app.clone();
        quit.connect_clicked(move |_| app.quit());
    }
    page.pack_start(&quit, false, false, 0);
    scroll
}

fn about_page() -> gtk::ScrolledWindow {
    let (scroll, page) = page("", "");
    page.set_valign(gtk::Align::Center);
    page.set_halign(gtk::Align::Center);
    page.set_spacing(6);

    if let Some(pb) = icon::pixbuf(112) {
        page.pack_start(&gtk::Image::from_pixbuf(Some(&pb)), false, false, 0);
    }
    let name = label("xoomit", &["xoomit-title"]);
    name.set_xalign(0.5);
    page.pack_start(&name, false, false, 0);
    let version = label(&trf("about.version", &[("version", env!("CARGO_PKG_VERSION"))]), &["dim-label"]);
    version.set_xalign(0.5);
    page.pack_start(&version, false, false, 0);

    let desc = label(&tr("about.description"), &[]);
    desc.set_xalign(0.5);
    desc.set_justify(gtk::Justification::Center);
    desc.set_max_width_chars(48);
    desc.set_margin_top(12);
    page.pack_start(&desc, false, false, 0);

    let license = label(&tr("about.license"), &["dim-label", "xoomit-sub"]);
    license.set_xalign(0.5);
    license.set_margin_top(12);
    page.pack_start(&license, false, false, 0);
    scroll
}

// ---------------------------------------------------------------------------
// Building blocks

fn tab(icon_name: &str, text: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    b.style_context().add_class("xoomit-tab");
    b.pack_start(&gtk::Image::from_icon_name(Some(icon_name), gtk::IconSize::Menu), false, false, 0);
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    b.pack_start(&l, true, true, 0);
    b.show_all();
    b
}

fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_xalign(0.0);
    l.set_line_wrap(true);
    for c in classes {
        l.style_context().add_class(c);
    }
    l
}

/// A page: title + description, then groups. Returns (scrollable, content box).
fn page(title: &str, description: &str) -> (gtk::ScrolledWindow, gtk::Box) {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 8);
    content.set_margin_top(26);
    content.set_margin_bottom(26);
    content.set_margin_start(30);
    content.set_margin_end(30);
    if !title.is_empty() {
        content.pack_start(&label(title, &["xoomit-title"]), false, false, 0);
    }
    if !description.is_empty() {
        let d = label(description, &["dim-label", "xoomit-subtitle"]);
        d.set_max_width_chars(70);
        content.pack_start(&d, false, false, 0);
    }
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.add(&content);
    (scroll, content)
}

/// A bold heading followed by a framed list of rows. Returns the heading.
fn group(page: &gtk::Box, heading: &str, rows: &[gtk::ListBoxRow]) -> gtk::Label {
    let h = label(heading, &["xoomit-heading"]);
    page.pack_start(&h, false, false, 0);
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::None);
    list.style_context().add_class("xoomit-list");
    for r in rows {
        list.add(r);
    }
    let frame = gtk::Frame::new(None);
    frame.add(&list);
    page.pack_start(&frame, false, false, 0);
    h
}

/// Title (+ optional explanation) on the left, the control on the right.
fn row(title: &str, subtitle: Option<&str>, control: &impl IsA<gtk::Widget>) -> gtk::ListBoxRow {
    let text = gtk::Box::new(gtk::Orientation::Vertical, 3);
    text.set_valign(gtk::Align::Center);
    text.pack_start(&label(title, &[]), false, false, 0);
    if let Some(sub) = subtitle {
        let s = label(sub, &["dim-label", "xoomit-sub"]);
        s.set_max_width_chars(46);
        text.pack_start(&s, false, false, 0);
    }
    let control = control.as_ref();
    control.set_valign(gtk::Align::Center);

    let line = gtk::Box::new(gtk::Orientation::Horizontal, 24);
    line.pack_start(&text, true, true, 0);
    line.pack_end(control, false, false, 0);

    let r = gtk::ListBoxRow::new();
    r.set_activatable(false);
    r.add(&line);
    r
}

/// Separator meaning "or", translated.
const OR: &str = "@word.or";

/// "@key.wheel" -> translated text; anything else (Ctrl, Esc, Z) is shown as is.
fn text_of(s: &str) -> String {
    match s.strip_prefix('@') {
        Some(key) => tr(key),
        None => s.to_string(),
    }
}

/// Reference list of keys for a page: (description key, keys, separator).
fn controls(page: &gtk::Box, items: &[(&str, &[&str], &str)]) {
    controls_titled(page, &tr("common.controls"), items);
}

fn controls_titled(page: &gtk::Box, heading: &str, items: &[(&str, &[&str], &str)]) {
    let rows: Vec<_> = items
        .iter()
        .map(|(what, combos, sep)| row(&tr(what), None, &keys(combos, sep)))
        .collect();
    group(page, heading, &rows);
}

/// Keycaps: each item may be a combo like "Ctrl+Z"; items are separated by
/// `sep` (e.g. `OR`), or just placed side by side if it is empty.
fn keys(items: &[&str], sep: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 5);
    for (i, item) in items.iter().enumerate() {
        if i > 0 && !sep.is_empty() {
            b.pack_start(&label(&text_of(sep), &["dim-label"]), false, false, 0);
        }
        for (j, part) in item.split('+').enumerate() {
            if j > 0 {
                b.pack_start(&label("+", &["dim-label"]), false, false, 0);
            }
            b.pack_start(&label(&text_of(part), &["xoomit-keycap"]), false, false, 0);
        }
    }
    b
}

fn switch(active: bool) -> gtk::Switch {
    let s = gtk::Switch::new();
    s.set_active(active);
    s
}

/// SpinButton with a unit after it. Returns (spin, widget to place).
fn spin(min: f64, max: f64, step: f64, digits: u32, value: f64, unit: &str) -> (gtk::SpinButton, gtk::Box) {
    let s = gtk::SpinButton::with_range(min, max, step);
    s.set_digits(digits);
    s.set_value(value);
    s.set_width_chars(5);
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    b.pack_start(&s, false, false, 0);
    b.pack_start(&label(unit, &["dim-label"]), false, false, 0);
    (s, b)
}

/// Round color swatches working as radio buttons.
fn color_picker(app: &Rc<App>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let mut group: Option<gtk::RadioButton> = None;
    let current = app.config.borrow().color.clone();
    for &(id, key, (r, g, bl, _)) in canvas::COLORS {
        let btn = gtk::RadioButton::new();
        btn.join_group(group.as_ref());
        group.get_or_insert_with(|| btn.clone());
        btn.set_mode(false); // looks like a toggle button, not a radio dot
        btn.style_context().add_class("xoomit-swatch");
        let name = tr(&format!("color.{id}"));
        btn.set_tooltip_text(Some(&trf("draw.color.tooltip", &[("color", &name), ("key", &key.to_string())])));

        let dot = gtk::DrawingArea::new();
        dot.set_size_request(20, 20);
        dot.connect_draw(move |w, cr| {
            let (wd, ht) = (w.allocated_width() as f64, w.allocated_height() as f64);
            cr.arc(wd / 2.0, ht / 2.0, wd.min(ht) / 2.0 - 1.0, 0.0, 2.0 * std::f64::consts::PI);
            cr.set_source_rgb(r, g, bl);
            cr.fill_preserve().ok();
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.35);
            cr.set_line_width(1.0);
            cr.stroke().ok();
            Propagation::Proceed
        });
        btn.add(&dot);
        btn.set_active(id == current);
        {
            let app = app.clone();
            btn.connect_toggled(move |b| {
                if b.is_active() {
                    app.config.borrow_mut().color = id.to_string();
                    app.save();
                }
            });
        }
        b.pack_start(&btn, false, false, 0);
    }
    b
}

/// Shortcut button: click it, press the new combination. Esc cancels.
/// Returns the widget and the warning icon shown when the grab failed.
fn shortcut_editor(app: &Rc<App>, action: Action) -> (gtk::Box, gtk::Image) {
    let button = gtk::Button::with_label(&config::label(&app.config.borrow().hotkey(action)));
    button.style_context().add_class("xoomit-shortcut");
    button.set_tooltip_text(Some(&tr("shortcut.tooltip")));

    let warning = gtk::Image::from_icon_name(Some("dialog-warning-symbolic"), gtk::IconSize::Button);
    warning.set_tooltip_text(Some(&tr("shortcut.in_use")));
    warning.set_no_show_all(true);

    let default = config::default_hotkey(action);
    let reset = gtk::Button::from_icon_name(Some("edit-undo-symbolic"), gtk::IconSize::Button);
    reset.set_relief(gtk::ReliefStyle::None);
    reset.set_tooltip_text(Some(&trf("shortcut.reset", &[("shortcut", &config::label(default))])));

    let capturing = Rc::new(Cell::new(false));
    let finish = {
        let app = app.clone();
        let capturing = capturing.clone();
        move |b: &gtk::Button| {
            if capturing.replace(false) {
                app.suspend_hotkeys(false);
            }
            b.set_label(&config::label(&app.config.borrow().hotkey(action)));
        }
    };

    {
        let app = app.clone();
        let capturing = capturing.clone();
        button.connect_clicked(move |b| {
            if capturing.replace(true) {
                return;
            }
            // Release the global grabs, or pressing the current shortcut
            // would trigger it instead of reaching this button.
            app.suspend_hotkeys(true);
            b.set_label(&tr("shortcut.press"));
        });
    }
    {
        let app = app.clone();
        let capturing = capturing.clone();
        let finish = finish.clone();
        button.connect_key_press_event(move |b, ev| {
            if !capturing.get() {
                return Propagation::Proceed;
            }
            if is_modifier_key(ev) {
                return Propagation::Stop; // wait for the actual key
            }
            let (key, mods) = config::event_accel(ev);
            if mods.is_empty() && key == *k::Escape {
                finish(b);
                return Propagation::Stop;
            }
            let needed = gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::MOD1_MASK
                | gdk::ModifierType::SUPER_MASK;
            if !mods.intersects(needed) {
                b.set_label(&tr("shortcut.need_modifier"));
                return Propagation::Stop;
            }
            let Some(accel) = gtk::accelerator_name(key, mods) else {
                return Propagation::Stop;
            };
            let taken = Action::ALL
                .into_iter()
                .filter(|a| *a != action)
                .any(|a| config::parse(&app.config.borrow().hotkey(a)) == Some((key, mods)));
            if taken {
                b.set_label(&tr("shortcut.taken_by_other"));
                return Propagation::Stop;
            }
            app.config.borrow_mut().set_hotkey(action, accel.to_string());
            app.save();
            app.rebind();
            finish(b);
            Propagation::Stop
        });
    }
    {
        let finish = finish.clone();
        let capturing = capturing.clone();
        button.connect_focus_out_event(move |b, _| {
            if capturing.get() {
                finish(b);
            }
            Propagation::Proceed
        });
    }
    {
        let app = app.clone();
        let button = button.clone();
        reset.connect_clicked(move |_| {
            if app.config.borrow().hotkey_taken(action, default) {
                button.set_label(&tr("shortcut.taken_by_other"));
                return;
            }
            app.config.borrow_mut().set_hotkey(action, default.to_string());
            app.save();
            app.rebind();
            finish(&button);
        });
    }

    let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    b.pack_start(&warning, false, false, 0);
    b.pack_start(&button, false, false, 0);
    b.pack_start(&reset, false, false, 0);
    (b, warning)
}

/// GDK's own `is_modifier` flag is not always set on X11 (e.g. Shift_L), so
/// check the keyval too.
fn is_modifier_key(ev: &gdk::EventKey) -> bool {
    ev.is_modifier()
        || [
            k::Shift_L, k::Shift_R, k::Control_L, k::Control_R, k::Alt_L, k::Alt_R,
            k::Meta_L, k::Meta_R, k::Super_L, k::Super_R, k::Hyper_L, k::Hyper_R,
            k::ISO_Level3_Shift, k::ISO_Level5_Shift, k::Caps_Lock, k::Num_Lock,
            k::Mode_switch,
        ]
        .contains(&ev.keyval())
}
