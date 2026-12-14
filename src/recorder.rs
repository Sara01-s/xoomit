// xoomit - On-screen zoom and annotation tool for X11
// Copyright (C) 2026 Sara01-s
//
// This program is free software; you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation; either version 2 of the License, or
// (at your option) any later version.

//! Screen recording: Ctrl+5 records the monitor under the pointer,
//! Ctrl+Shift+5 an area picked with the mouse; the same shortcut stops.
//!
//! ffmpeg does the work. While recording it writes H.264 (+ AAC from the
//! microphone, if enabled) to a temporary MKV, tuned for small files: screen
//! content barely changes, so a long keyframe interval and CRF 28 keep it at
//! tens of KB per second. A yellow frame shows what is being recorded; it
//! is drawn just outside the recorded area, so it never shows in the video.
//!
//! Stopping opens a save dialog. MP4 and MKV only copy the streams (instant),
//! WebM and GIF are converted, with a progress window.

use std::cell::{Cell, RefCell};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use gtk::gdk;
use gtk::gio;
use gtk::glib::{self, Propagation};
use gtk::prelude::*;

use crate::i18n::{tr, trf};
use crate::overlay::SharedConfig;

/// Width of the frame around the recorded area, in pixels.
pub const BORDER: i32 = 4;
pub const YELLOW: (f64, f64, f64) = (1.0, 0.82, 0.0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Mp4,
    WebM,
    Mkv,
    Gif,
}

impl Format {
    pub const ALL: [Format; 4] = [Format::Mp4, Format::WebM, Format::Mkv, Format::Gif];

    pub fn ext(self) -> &'static str {
        match self {
            Format::Mp4 => "mp4",
            Format::WebM => "webm",
            Format::Mkv => "mkv",
            Format::Gif => "gif",
        }
    }

    pub fn from_ext(ext: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|f| f.ext().eq_ignore_ascii_case(ext))
    }

    fn of_path(path: &Path) -> Option<Self> {
        Self::from_ext(path.extension()?.to_str()?)
    }

    /// Short name, as people usually write it.
    fn name(self) -> &'static str {
        match self {
            Format::Mp4 => "MP4",
            Format::WebM => "WebM",
            Format::Mkv => "MKV",
            Format::Gif => "GIF",
        }
    }

    fn label(self) -> String {
        tr(&format!("record.format.{}", self.ext()))
    }

    /// Streams copied as they are: no progress window needed.
    fn is_copy(self) -> bool {
        matches!(self, Format::Mp4 | Format::Mkv)
    }

    /// ffmpeg output options turning the temporary MKV into this format.
    fn args(self) -> &'static [&'static str] {
        match self {
            Format::Mp4 => &["-c", "copy", "-movflags", "+faststart"],
            Format::Mkv => &["-c", "copy"],
            Format::WebM => &[
                // "realtime": 7 to 8 times faster than "good", same size and quality here.
                "-c:v", "libvpx-vp9", "-crf", "38", "-b:v", "0", "-row-mt", "1", "-deadline", "realtime",
                "-cpu-used", "5", "-tune-content", "screen", "-c:a", "libopus", "-b:a", "48k",
            ],
            // 12 fps and a palette per changed area: small GIFs that stay sharp.
            Format::Gif => &[
                "-an",
                "-vf",
                "fps=12,split[a][b];[a]palettegen=stats_mode=diff[p];\
                 [b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle",
                "-loop",
                "0",
            ],
        }
    }
}

struct Session {
    child: Child,
    started: Instant,
    /// Yellow frame (outside edge) and the area inside it that is recorded.
    frame: gdk::Rectangle,
    capture: gdk::Rectangle,
    borders: Vec<gtk::Window>,
    log: Arc<Mutex<String>>,
    mic: bool,
    /// Encoding on the graphics card (if it fails at once, retry on the processor).
    gpu: bool,
    /// What was asked for, to start again.
    area: gdk::Rectangle,
}

/// Render node of a graphics card that can encode H.264 (VAAPI); probed once
/// in the background at startup.
static VAAPI_DEVICE: OnceLock<Option<String>> = OnceLock::new();
/// The graphics card failed to record: use the processor from now on.
static GPU_FAILED: AtomicBool = AtomicBool::new(false);

/// Finds a /dev/dri/renderD* that encodes H.264 with VAAPI (on laptops with
/// two cards usually only one of them can).
fn probe_vaapi() -> Option<String> {
    let mut nodes: Vec<_> = std::fs::read_dir("/dev/dri")
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("renderD")))
        .collect();
    nodes.sort();
    nodes.into_iter().map(|p| p.display().to_string()).find(|dev| {
        Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "quiet", "-init_hw_device"])
            .arg(format!("vaapi=va:{dev}"))
            .args(["-f", "lavfi", "-i", "color=black:s=256x256", "-frames:v", "1"])
            .args(["-vf", "format=nv12,hwupload", "-c:v", "h264_vaapi", "-f", "null", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

enum State {
    Idle,
    /// The area picker is open.
    Selecting,
    Recording(Session),
    /// Stopping, asking where to save, or saving.
    Saving,
}

pub struct Recorder {
    config: SharedConfig,
    gtk_app: gtk::Application,
    state: RefCell<State>,
    /// The save dialog or the progress window, to bring it back on the shortcut.
    window: RefCell<Option<gtk::Window>>,
    /// Called when recording starts or stops, and every second while it runs.
    on_change: RefCell<Option<Box<dyn Fn()>>>,
    /// Bumped on every start, so timers of an old recording stop by themselves.
    generation: Cell<u64>,
}

fn temp_file() -> PathBuf {
    glib::user_cache_dir().join("xoomit").join("recording.mkv")
}

impl Recorder {
    pub fn new(config: SharedConfig, gtk_app: &gtk::Application) -> Rc<Self> {
        std::thread::spawn(|| {
            VAAPI_DEVICE.get_or_init(probe_vaapi);
        });
        // Target of the "Open folder" button in the notification.
        let open = gio::SimpleAction::new("open-folder", Some(glib::VariantTy::STRING));
        open.connect_activate(|_, uri| {
            if let Some(uri) = uri.and_then(|u| u.str()) {
                if let Err(e) = gio::AppInfo::launch_default_for_uri(uri, gio::AppLaunchContext::NONE) {
                    eprintln!("xoomit: could not open {uri}: {e}");
                }
            }
        });
        gtk_app.add_action(&open);

        Rc::new(Self {
            config,
            gtk_app: gtk_app.clone(),
            state: RefCell::new(State::Idle),
            window: RefCell::new(None),
            on_change: RefCell::new(None),
            generation: Cell::new(0),
        })
    }

    pub fn set_on_change(&self, f: impl Fn() + 'static) {
        *self.on_change.borrow_mut() = Some(Box::new(f));
    }

    fn changed(&self) {
        if let Some(f) = self.on_change.borrow().as_ref() {
            f();
        }
    }

    pub fn is_recording(&self) -> bool {
        matches!(*self.state.borrow(), State::Recording(_))
    }

    pub fn elapsed(&self) -> Option<Duration> {
        match &*self.state.borrow() {
            State::Recording(s) => Some(s.started.elapsed()),
            _ => None,
        }
    }

    /// (frame, recorded area) while recording.
    pub fn frame(&self) -> Option<(gdk::Rectangle, gdk::Rectangle)> {
        match &*self.state.borrow() {
            State::Recording(s) => Some((s.frame, s.capture)),
            _ => None,
        }
    }

    /// Puts the yellow frame back on top (e.g. over the zoom overlay).
    pub fn raise_borders(&self) {
        if let State::Recording(s) = &*self.state.borrow() {
            for b in &s.borders {
                if let Some(gw) = b.window() {
                    gw.raise();
                }
            }
        }
    }

    /// The shortcut: start (whole monitor, or ask for an area) or stop.
    pub fn toggle(self: &Rc<Self>, area: bool) {
        let idle = match &*self.state.borrow() {
            State::Idle => true,
            State::Recording(_) => false,
            State::Selecting => return,
            State::Saving => {
                if let Some(w) = self.window.borrow().as_ref() {
                    w.present();
                }
                return;
            }
        };
        if !idle {
            self.stop();
            return;
        }
        if glib::find_program_in_path("ffmpeg").is_none() {
            error_dialog(&tr("record.error"), &tr("record.no_ffmpeg"));
            return;
        }
        if area {
            *self.state.borrow_mut() = State::Selecting;
            let me = self.clone();
            crate::region::select(move |picked| {
                *me.state.borrow_mut() = State::Idle;
                if let Some(r) = picked {
                    // Let the picker disappear from the screen first.
                    glib::timeout_add_local_once(Duration::from_millis(150), move || me.start(r));
                }
            });
        } else {
            let display = gdk::Display::default();
            let (x, y) = crate::overlay::pointer_position().unwrap_or((0.0, 0.0));
            let monitor = display
                .as_ref()
                .and_then(|d| d.monitor_at_point(x as i32, y as i32))
                .map(|m| m.geometry());
            if let Some(m) = monitor {
                self.start(m);
            }
        }
    }

    fn start(self: &Rc<Self>, area: gdk::Rectangle) {
        let Some((frame, capture)) = layout(area) else { return };
        let temp = temp_file();
        if let Some(dir) = temp.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        let (mic, scale, fps, want_gpu) = {
            let c = self.config.borrow();
            (c.record_mic, c.record_scale, c.record_fps, c.record_gpu)
        };
        // Still probing (first seconds after startup) counts as "no".
        let device = VAAPI_DEVICE.get().cloned().flatten();
        let device = device.filter(|_| want_gpu && !GPU_FAILED.load(Ordering::Relaxed));
        let gpu = device.is_some();
        // Even sizes: H.264 with 4:2:0 colour needs them.
        let even = |v: i32| ((v as f64 * scale / 2.0).floor() as i32 * 2).max(2);
        let (out_w, out_h) = (even(capture.width()), even(capture.height()));
        let display = gdk::Display::default().map(|d| d.name().to_string()).unwrap_or_else(|| ":0".into());

        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostats"]);
        if let Some(dev) = &device {
            cmd.args(["-init_hw_device", &format!("vaapi=va:{dev}"), "-filter_hw_device", "va"]);
        }
        cmd.args(["-f", "x11grab", "-framerate", &fps.to_string()]);
        cmd.args(["-video_size", &format!("{}x{}", capture.width(), capture.height())]);
        cmd.args(["-i", &format!("{display}+{},{}", capture.x(), capture.y())]);
        if mic {
            cmd.args(["-f", "pulse", "-i", "default"]);
        }
        if gpu {
            // Colour conversion, scaling and encoding on the graphics card: the
            // processor only copies the screen. QP 30 gives the same quality as
            // x264 below (with the colour range and matrix set so colours stay
            // right); files are about 1.5 times bigger.
            cmd.args([
                "-vf",
                &format!("hwupload,scale_vaapi=w={out_w}:h={out_h}:format=nv12:out_range=tv:out_color_matrix=bt709"),
            ]);
            cmd.args(["-c:v", "h264_vaapi", "-qp", "30"]);
        } else {
            cmd.args(["-vf", &format!("scale={out_w}:{out_h},format=yuv420p")]);
            cmd.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "28"]);
        }
        cmd.args(["-g", &(fps * 10).to_string()]);
        if mic {
            cmd.args(["-c:a", "aac", "-b:a", "64k", "-ac", "1"]);
        }
        cmd.arg("-y").arg(&temp);
        cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
        die_with_parent(&mut cmd);
        low_priority(&mut cmd);

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                error_dialog(&tr("record.error"), &e.to_string());
                return;
            }
        };
        let log = Arc::new(Mutex::new(String::new()));
        if let Some(mut err) = child.stderr.take() {
            let log = log.clone();
            std::thread::spawn(move || {
                let mut buf = String::new();
                err.read_to_string(&mut buf).ok();
                *log.lock().unwrap() = buf;
            });
        }

        let borders = show_borders(frame, capture);
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        *self.state.borrow_mut() = State::Recording(Session {
            child,
            started: Instant::now(),
            frame,
            capture,
            borders,
            log,
            mic,
            gpu,
            area,
        });
        self.changed();

        // Watch ffmpeg (it may fail, e.g. without a microphone) and tick the tray.
        let me = self.clone();
        glib::timeout_add_local(Duration::from_millis(500), move || {
            if me.generation.get() != generation {
                return glib::ControlFlow::Break;
            }
            let failed = match &mut *me.state.borrow_mut() {
                State::Recording(s) => match s.child.try_wait() {
                    Ok(None) => None,
                    _ => Some((s.log.clone(), s.mic, s.gpu, s.area, s.started.elapsed())),
                },
                _ => return glib::ControlFlow::Break,
            };
            // The graphics card refused right away: go on with the processor.
            if let Some((log, _, true, area, age)) = &failed {
                let text = log.lock().unwrap().to_lowercase();
                let gpu_error = ["vaapi", "hwupload", "hw device", "hardware"].iter().any(|k| text.contains(k));
                if *age < Duration::from_secs(3) && gpu_error {
                    eprintln!("xoomit: the graphics card could not record, using the processor: {}", tail(&text));
                    GPU_FAILED.store(true, Ordering::Relaxed);
                    let area = *area;
                    me.reset();
                    me.start(area);
                    return glib::ControlFlow::Break;
                }
            }
            if let Some((log, mic, ..)) = failed {
                // ffmpeg's stderr reader may still be finishing.
                glib::timeout_add_local_once(Duration::from_millis(200), move || {
                    let log = tail(&log.lock().unwrap());
                    // Input #1 is the microphone.
                    let text = if mic && (log.contains("in#1") || log.contains("pulse")) {
                        format!("{}\n\n{log}", tr("record.mic_error"))
                    } else {
                        log
                    };
                    error_dialog(&tr("record.error"), &text);
                });
                me.reset();
                return glib::ControlFlow::Break;
            }
            me.changed();
            glib::ControlFlow::Continue
        });
    }

    /// Called when the app quits: an ongoing recording must not leave ffmpeg behind.
    pub fn shutdown(&self) {
        if matches!(*self.state.borrow(), State::Recording(_)) {
            self.reset();
        }
    }

    /// Back to idle, dropping the recording.
    fn reset(&self) {
        let old = std::mem::replace(&mut *self.state.borrow_mut(), State::Idle);
        if let State::Recording(mut s) = old {
            s.child.kill().ok();
            s.child.wait().ok();
            destroy_all(&s.borders);
        }
        std::fs::remove_file(temp_file()).ok();
        self.window.borrow_mut().take();
        self.changed();
    }

    fn stop(self: &Rc<Self>) {
        let State::Recording(mut s) = std::mem::replace(&mut *self.state.borrow_mut(), State::Saving) else {
            return;
        };
        destroy_all(&s.borders);
        let duration = s.started.elapsed();
        self.changed();

        // "q" asks ffmpeg to finish the file properly.
        if let Some(mut stdin) = s.child.stdin.take() {
            stdin.write_all(b"q").ok();
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        let me = self.clone();
        glib::timeout_add_local(Duration::from_millis(50), move || {
            match s.child.try_wait() {
                Ok(None) if Instant::now() < deadline => return glib::ControlFlow::Continue,
                Ok(None) => {
                    s.child.kill().ok();
                    s.child.wait().ok();
                }
                _ => {}
            }
            let ok = std::fs::metadata(temp_file()).is_ok_and(|m| m.len() > 0);
            if ok {
                me.ask_where_to_save(duration);
            } else {
                error_dialog(&tr("record.error"), &tail(&s.log.lock().unwrap()));
                me.reset();
            }
            glib::ControlFlow::Break
        });
    }

    fn ask_where_to_save(self: &Rc<Self>, duration: Duration) {
        let dialog = gtk::FileChooserDialog::with_buttons(
            Some(&tr("record.save_title")),
            None::<&gtk::Window>,
            gtk::FileChooserAction::Save,
            &[(&tr("record.discard"), gtk::ResponseType::Cancel), (&tr("record.save"), gtk::ResponseType::Accept)],
        );
        dialog.set_default_response(gtk::ResponseType::Accept);
        dialog.set_do_overwrite_confirmation(true);
        dialog.set_keep_above(true);
        if let Some(pb) = crate::icon::pixbuf(64) {
            dialog.set_icon(Some(&pb));
        }

        let (folder, last) = {
            let c = self.config.borrow();
            (c.record_folder.clone(), Format::from_ext(&c.record_format).unwrap_or(Format::Mp4))
        };
        let folder = if folder.is_empty() { default_folder() } else { PathBuf::from(folder) };
        std::fs::create_dir_all(&folder).ok();
        dialog.set_current_folder(&folder);

        let mut filters = Vec::new();
        for f in Format::ALL {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some(&f.label()));
            filter.add_pattern(&format!("*.{}", f.ext()));
            filter.add_pattern(&format!("*.{}", f.ext().to_uppercase()));
            dialog.add_filter(filter.clone());
            filters.push((filter, f));
        }
        let name = trf("record.file_name", &[("date", &glib::DateTime::now_local()
            .and_then(|d| d.format("%Y-%m-%d %H.%M.%S"))
            .map(|s| s.to_string())
            .unwrap_or_default())]);
        dialog.set_current_name(&format!("{name}.{}", last.ext()));
        if let Some((filter, _)) = filters.iter().find(|(_, f)| *f == last) {
            dialog.set_filter(filter);
        }
        // Picking another type in the list changes the file's extension.
        let filters = Rc::new(filters);
        {
            let filters = filters.clone();
            dialog.connect_filter_notify(move |d| {
                let Some(format) = selected_format(d, &filters) else { return };
                let Some(current) = d.current_name() else { return };
                let stem = match current.rsplit_once('.') {
                    Some((stem, ext)) if Format::from_ext(ext).is_some() => stem.to_string(),
                    _ => current.to_string(),
                };
                d.set_current_name(&format!("{stem}.{}", format.ext()));
            });
        }

        let me = self.clone();
        dialog.connect_response(move |d, resp| {
            if resp != gtk::ResponseType::Accept {
                let me2 = me.clone();
                if confirm_discard(d) {
                    // SAFETY: we own the dialog.
                    unsafe { d.destroy() };
                    me2.reset();
                }
                return;
            }
            let Some(mut path) = d.filename() else { return };
            let format = match Format::of_path(&path) {
                Some(f) => f,
                None => {
                    let f = selected_format(d, &filters).unwrap_or(Format::Mp4);
                    let mut s = path.into_os_string();
                    s.push(format!(".{}", f.ext()));
                    path = PathBuf::from(s);
                    f
                }
            };
            {
                let mut c = me.config.borrow_mut();
                c.record_format = format.ext().into();
                if let Some(dir) = path.parent() {
                    c.record_folder = if dir == default_folder() { String::new() } else { dir.display().to_string() };
                }
                c.save();
            }
            // SAFETY: we own the dialog.
            unsafe { d.destroy() };
            me.export(path, format, duration);
        });
        // Esc / closing the window: same as Discard (with confirmation).
        dialog.connect_delete_event(|d, _| {
            d.response(gtk::ResponseType::Cancel);
            Propagation::Stop
        });

        dialog.show_all();
        dialog.present();
        *self.window.borrow_mut() = Some(dialog.upcast());
    }

    /// Converts / copies the temporary recording to `path`, in the background.
    fn export(self: &Rc<Self>, path: PathBuf, format: Format, duration: Duration) {
        let progress = Arc::new(AtomicU64::new(0));
        let cancelled = Arc::new(AtomicBool::new(false));
        let result: Arc<Mutex<Option<Result<(), String>>>> = Arc::new(Mutex::new(None));
        let child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));

        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-nostats", "-progress", "pipe:1", "-y", "-i"]);
        cmd.arg(temp_file()).args(format.args()).arg(&path);
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        low_priority(&mut cmd);
        die_with_parent(&mut cmd);
        {
            let (progress, result, child) = (progress.clone(), result.clone(), child.clone());
            std::thread::spawn(move || {
                let r = run_export(cmd, &progress, &child);
                *result.lock().unwrap() = Some(r);
            });
        }

        // Progress window, only if it takes a moment (WebM, GIF).
        let window: Rc<RefCell<Option<(gtk::Window, gtk::ProgressBar)>>> = Rc::new(RefCell::new(None));
        let started = Instant::now();
        let me = self.clone();
        let file = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        glib::timeout_add_local(Duration::from_millis(100), move || {
            let done = result.lock().unwrap().take();
            let Some(done) = done else {
                if window.borrow().is_none() && (!format.is_copy() || started.elapsed() > Duration::from_millis(500)) {
                    let w = progress_window(&file, format, {
                        let (cancelled, child) = (cancelled.clone(), child.clone());
                        move || {
                            cancelled.store(true, Ordering::SeqCst);
                            if let Some(c) = child.lock().unwrap().as_mut() {
                                c.kill().ok();
                            }
                        }
                    });
                    *me.window.borrow_mut() = Some(w.0.clone());
                    *window.borrow_mut() = Some(w);
                }
                if let Some((_, bar)) = window.borrow().as_ref() {
                    let secs = progress.load(Ordering::Relaxed) as f64 / 1e6;
                    bar.set_fraction((secs / duration.as_secs_f64().max(0.1)).clamp(0.0, 1.0));
                }
                return glib::ControlFlow::Continue;
            };
            if let Some((w, _)) = window.borrow_mut().take() {
                // SAFETY: we own the window.
                unsafe { w.destroy() };
            }
            match done {
                Ok(()) => {
                    me.reset();
                    if me.config.borrow().record_copy {
                        copy_to_clipboard(&path);
                    }
                    me.notify_saved(&path);
                }
                Err(e) => {
                    std::fs::remove_file(&path).ok();
                    if !cancelled.load(Ordering::SeqCst) {
                        error_dialog(&tr("record.save_error"), &tail(&e));
                    }
                    // The recording is still there: ask again.
                    me.ask_where_to_save(duration);
                }
            }
            glib::ControlFlow::Break
        });
    }

    fn notify_saved(&self, path: &Path) {
        let n = gio::Notification::new(&tr("record.saved"));
        n.set_body(Some(&path.display().to_string()));
        let folder = path.parent().unwrap_or(path);
        let uri = gio::File::for_path(folder).uri();
        n.set_default_action_and_target_value("app.open-folder", Some(&uri.to_variant()));
        n.add_button_with_target_value(&tr("record.open_folder"), "app.open-folder", Some(&uri.to_variant()));
        self.gtk_app.send_notification(Some("xoomit-saved"), &n);
    }
}

/// Puts the file on the clipboard the way file managers do, so it can be
/// pasted into a chat, a mail or a folder. xoomit keeps running (tray), so it
/// can keep serving the clipboard.
fn copy_to_clipboard(path: &Path) {
    let uri = gio::File::for_path(path).uri().to_string();
    let targets = [
        gtk::TargetEntry::new("text/uri-list", gtk::TargetFlags::empty(), 0),
        gtk::TargetEntry::new("x-special/gnome-copied-files", gtk::TargetFlags::empty(), 1),
        gtk::TargetEntry::new("text/plain", gtk::TargetFlags::empty(), 2),
    ];
    let clipboard = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
    clipboard.set_with_data(&targets, move |_, data, info| match info {
        0 => {
            data.set_uris(&[uri.as_str()]);
        }
        1 => data.set(&data.target(), 8, format!("copy\n{uri}").as_bytes()),
        _ => {
            data.set_text(&uri);
        }
    });
}

/// Runs ffmpeg with low CPU priority (nice 10): the desktop, the zoom and the
/// drawing always go first, ffmpeg gets what is left (plenty, on most machines).
fn low_priority(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: setpriority is async-signal-safe.
    unsafe {
        cmd.pre_exec(|| {
            libc::setpriority(libc::PRIO_PROCESS, 0, 10);
            Ok(())
        });
    }
}

/// Runs the export ffmpeg, reporting its position (µs) in `progress`.
/// Makes the kernel SIGTERM the child if xoomit dies for any reason (SIGKILL,
/// panic, crash), so a recording ffmpeg is never left running on its own.
fn die_with_parent(cmd: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: only async-signal-safe prctl/getppid are called between fork and exec.
    unsafe {
        let parent = libc::getpid();
        cmd.pre_exec(move || {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong);
            // The parent may have died before prctl took effect.
            if libc::getppid() != parent {
                libc::raise(libc::SIGTERM);
            }
            Ok(())
        });
    }
}

fn run_export(mut cmd: Command, progress: &AtomicU64, slot: &Mutex<Option<Child>>) -> Result<(), String> {
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let stdout = child.stdout.take();
    let mut stderr = child.stderr.take();
    *slot.lock().unwrap() = Some(child);

    let errors = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(e) = stderr.as_mut() {
            e.read_to_string(&mut s).ok();
        }
        s
    });
    if let Some(out) = stdout {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.trim().parse::<u64>().ok()) {
                progress.store(us, Ordering::Relaxed);
            }
        }
    }
    let status = slot.lock().unwrap().take().map(|mut c| c.wait());
    let errors = errors.join().unwrap_or_default();
    match status {
        Some(Ok(s)) if s.success() => Ok(()),
        _ => Err(errors.trim().to_string()),
    }
}

/// The user's Videos folder (~/Videos, ~/Vídeos...).
fn default_folder() -> PathBuf {
    glib::user_special_dir(glib::UserDirectory::Videos).unwrap_or_else(|| glib::home_dir().join("Videos"))
}

fn selected_format(d: &gtk::FileChooserDialog, filters: &[(gtk::FileFilter, Format)]) -> Option<Format> {
    let current = d.filter()?;
    filters.iter().find(|(f, _)| *f == current).map(|(_, fmt)| *fmt)
}

/// Where the frame and the recording go for the requested `area`: both stay
/// inside the area's monitor, and the frame lies around the recording,
/// never on it. Returns (frame, recorded area).
fn layout(area: gdk::Rectangle) -> Option<(gdk::Rectangle, gdk::Rectangle)> {
    let display = gdk::Display::default()?;
    let (cx, cy) = (area.x() + area.width() / 2, area.y() + area.height() / 2);
    let mon = display.monitor_at_point(cx, cy)?.geometry();
    let area = area.intersect(&mon)?;
    let grown = gdk::Rectangle::new(
        area.x() - BORDER,
        area.y() - BORDER,
        area.width() + 2 * BORDER,
        area.height() + 2 * BORDER,
    );
    let frame = grown.intersect(&mon)?;
    let capture = gdk::Rectangle::new(
        frame.x() + BORDER,
        frame.y() + BORDER,
        frame.width() - 2 * BORDER,
        frame.height() - 2 * BORDER,
    );
    (capture.width() >= 16 && capture.height() >= 16).then_some((frame, capture))
}

/// Four thin yellow windows around the recorded area. Clicks go through them.
fn show_borders(frame: gdk::Rectangle, capture: gdk::Rectangle) -> Vec<gtk::Window> {
    let (fx, fy, fw, fh) = (frame.x(), frame.y(), frame.width(), frame.height());
    let (cx, cy, cw, ch) = (capture.x(), capture.y(), capture.width(), capture.height());
    let strips = [
        (fx, fy, fw, cy - fy),                   // top
        (fx, cy + ch, fw, fy + fh - (cy + ch)),  // bottom
        (fx, cy, cx - fx, ch),                   // left
        (cx + cw, cy, fx + fw - (cx + cw), ch),  // right
    ];
    strips
        .into_iter()
        .filter(|&(_, _, w, h)| w > 0 && h > 0)
        .map(|(x, y, w, h)| {
            let win = gtk::Window::new(gtk::WindowType::Popup);
            win.set_title("xoomit recording frame");
            win.set_app_paintable(true);
            win.set_accept_focus(false);
            win.set_type_hint(gdk::WindowTypeHint::Notification);
            win.connect_draw(|_, cr| {
                let (r, g, b) = YELLOW;
                cr.set_source_rgb(r, g, b);
                cr.paint().ok();
                Propagation::Stop
            });
            win.connect_realize(|w| {
                // Empty input shape: the frame never takes a click.
                w.input_shape_combine_region(Some(&cairo::Region::create()));
            });
            win.move_(x, y);
            win.set_size_request(w, h);
            win.resize(w, h);
            win.show();
            win
        })
        .collect()
}

fn destroy_all(windows: &[gtk::Window]) {
    for w in windows {
        // SAFETY: these windows are only referenced from the session.
        unsafe { w.destroy() };
    }
}

fn progress_window(file: &str, format: Format, on_cancel: impl Fn() + 'static) -> (gtk::Window, gtk::ProgressBar) {
    let w = gtk::Window::new(gtk::WindowType::Toplevel);
    w.set_title(&tr("record.saving"));
    w.set_resizable(false);
    w.set_keep_above(true);
    w.set_position(gtk::WindowPosition::Center);
    if let Some(pb) = crate::icon::pixbuf(64) {
        w.set_icon(Some(&pb));
    }
    let b = gtk::Box::new(gtk::Orientation::Vertical, 10);
    b.set_border_width(18);
    let title = gtk::Label::new(None);
    title.set_markup(&format!("<b>{}</b>", glib::markup_escape_text(file)));
    title.set_xalign(0.0);
    let sub = gtk::Label::new(Some(&trf("record.saving.sub", &[("format", format.name())])));
    sub.set_xalign(0.0);
    sub.style_context().add_class("dim-label");
    let bar = gtk::ProgressBar::new();
    bar.set_size_request(380, -1);
    let cancel = gtk::Button::with_label(&tr("record.cancel"));
    cancel.set_halign(gtk::Align::End);
    let on_cancel = Rc::new(on_cancel);
    {
        let on_cancel = on_cancel.clone();
        cancel.connect_clicked(move |_| on_cancel());
    }
    w.connect_delete_event(move |_, _| {
        on_cancel();
        Propagation::Stop
    });
    b.pack_start(&title, false, false, 0);
    b.pack_start(&sub, false, false, 0);
    b.pack_start(&bar, false, false, 4);
    b.pack_start(&cancel, false, false, 0);
    w.add(&b);
    w.show_all();
    (w, bar)
}

/// "Discard this recording?" Returns true to discard.
fn confirm_discard(parent: &impl IsA<gtk::Window>) -> bool {
    let d = gtk::MessageDialog::new(
        Some(parent),
        gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
        gtk::MessageType::Question,
        gtk::ButtonsType::None,
        &tr("record.discard_confirm"),
    );
    d.set_secondary_text(Some(&tr("record.discard_confirm.sub")));
    d.add_button(&tr("record.keep"), gtk::ResponseType::Cancel);
    let discard = d.add_button(&tr("record.discard"), gtk::ResponseType::Accept);
    discard.style_context().add_class("destructive-action");
    d.set_default_response(gtk::ResponseType::Cancel);
    let answer = d.run();
    // SAFETY: we own the dialog.
    unsafe { d.destroy() };
    answer == gtk::ResponseType::Accept
}

/// ffmpeg can be chatty: the last lines say what went wrong.
fn tail(log: &str) -> String {
    let lines: Vec<&str> = log.trim().lines().collect();
    lines[lines.len().saturating_sub(6)..].join("\n")
}

fn error_dialog(title: &str, details: &str) {
    let d = gtk::MessageDialog::new(
        None::<&gtk::Window>,
        gtk::DialogFlags::empty(),
        gtk::MessageType::Error,
        gtk::ButtonsType::Close,
        title,
    );
    if !details.is_empty() {
        d.set_secondary_text(Some(details));
    }
    d.set_keep_above(true);
    d.connect_response(|d, _| unsafe { d.destroy() });
    d.show_all();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alive(pid: i32) -> bool {
        // Zombies count as dead: we only care that the process stopped running.
        std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .map(|s| !s.contains(") Z") && !s.contains(") X"))
            .unwrap_or(false)
    }

    #[test]
    fn child_dies_with_its_parent() {
        let mut fds = [0i32; 2];
        unsafe { assert_eq!(libc::pipe(fds.as_mut_ptr()), 0) };
        let intermediate = unsafe { libc::fork() };
        if intermediate == 0 {
            // Intermediate parent: spawn the long-lived child, report its pid, die.
            let mut cmd = Command::new("sleep");
            cmd.arg("60");
            die_with_parent(&mut cmd);
            let pid = cmd.spawn().map(|c| c.id() as i32).unwrap_or(-1);
            unsafe {
                libc::write(fds[1], &pid as *const i32 as *const libc::c_void, 4);
                libc::_exit(0);
            }
        }
        let mut pid = 0i32;
        unsafe {
            assert_eq!(libc::read(fds[0], &mut pid as *mut i32 as *mut libc::c_void, 4), 4);
            libc::waitpid(intermediate, std::ptr::null_mut(), 0);
        }
        assert!(pid > 0);
        let mut gone = false;
        for _ in 0..50 {
            if !alive(pid) {
                gone = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if !gone {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        assert!(gone, "child outlived its parent");
    }
}
