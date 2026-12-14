# xoomit

On-screen zoom and annotation tool for X11 (and XWayland), inspired by ZoomIt.
Written in Rust with GTK 3.

> **AI:X**: this project was made with AI assistance. See <https://0rwx.com/>.

- **Zoom** (Ctrl+1): magnifies the monitor under the pointer; the view follows
  the mouse, the wheel zooms in and out, a click freezes it to draw on it.
- **Draw** (Ctrl+2): freezes the screen and draws on it (pen, line, rectangle,
  ellipse, eraser, text, undo/redo, white/black board).
- **Record** (Ctrl+5 for the monitor under the pointer, Ctrl+Shift+5 for an
  area picked with the mouse; the same shortcut stops): a yellow frame shows
  what is being recorded and is never in the video. Zoom and drawings are
  recorded too. When it stops, a save dialog asks for the name and folder
  (Videos by default) and the format: MP4, WebM, MKV or GIF. Optional
  microphone, resolution scale (100% to 25%) and frame rate.
- Lives in the **system tray**, can **start with the system**, and has a
  preferences window with one tab per action.
- Interface in **English** (default) and **Spanish**; more languages are plain
  text files, see [locales/README.md](locales/README.md).

## Build

Arch: `sudo pacman -S rustup gtk3 ffmpeg && rustup default stable`

ffmpeg is only needed to record the screen (it runs as a separate program).

Install (puts `xoomit` in `~/.cargo/bin`, which should be on your PATH):

    cargo install --path . --locked

Then run `xoomit` (opens the preferences) or `xoomit --hidden` (starts in the
background, tray only). To update, run the same `cargo install` again.

To launch it from an app launcher (rofi `-show drun`, etc.), run
`./install-launcher.sh`: it installs the desktop entry and icons for your user.

For development:

    cargo run            # opens the preferences
    cargo run -- --hidden  # starts in the background (tray only)

Needs an X11 session. No compositor required. Running xoomit while it is
already running opens the preferences of the running copy.

## Preferences

Shortcuts (click and press the new combination), starting zoom, animation,
starting color, pen width, eraser size, text font, microphone, resolution
scale, frame rate and folder for recordings, start with the system, tray
icon, language and window theme (Arc-Dark by default, Arc-Light, or the system theme).
Saved in `~/.config/xoomit/config.ini`.

Start with the system writes `~/.config/autostart/xoomit.desktop`. On i3,
which does not run those files unless you use `dex`, it also adds a marked
`exec` line to the i3 config, and removes it when turned off. Both point to
the installed binary when there is one (`~/.cargo/bin/xoomit`), and xoomit
corrects them at every start if the binary moved.

## Keys

| Key | Action |
|---|---|
| Ctrl+1 (global) | Enter / leave zoom mode |
| Mouse wheel / ↑ ↓ (zoom) | Zoom in / out (0.25x to 16x; below 1x the screenshot shrinks onto the theme background) |
| m / v (zoom) | Mirror left to right / upside down |
| w / k (zoom) | Whole screen white / black, to draw on (same key again: the zoomed view; right click: live zoom) |
| Left click (zoom) | Freeze the zoomed view and draw on it |
| F (zoom) | Flashlight (held, or toggled on/off: see Zoom settings): everything but a circle around the pointer goes dark (after tsoding's [boomer](https://github.com/tsoding/boomer)) |
| F + mouse wheel (zoom) | Flashlight size |
| Esc / right click (zoom) | Leave zoom mode |
| Right click (drawing on a zoom) | Back to live zoom (drawing is discarded) |
| Ctrl+2 (global) | Enter / leave draw mode (takes a screenshot) |
| Esc / right click | Leave draw mode (drawing is discarded) |
| Left drag | Pen |
| Shift + drag | Line |
| Ctrl+Shift + drag | Arrow (the head is at the start point) |
| Ctrl+Shift + right-drag | Arrow whose head follows the pointer |
| Ctrl + drag | Rectangle |
| Tab (held) + drag | Ellipse |
| r g b o y p | Color |
| Mouse wheel | Pen / shape width, or eraser radius (shown by the circle at the pointer) |
| Ctrl+R / Ctrl+Shift+R (draw) | Turn the view with the mouse (Ctrl+R again or a click fixes it) / back to upright |
| Ctrl+Z / Ctrl+Y | Undo / redo |
| e | Eraser on / off (picking a color also leaves it) |
| Delete | Erase everything |
| t | Type text at the pointer (current color). Enter = new line, Backspace, wheel = font size, Esc or click = done |
| Ctrl+T | Same, right-aligned: the pointer is where every line ends |
| w / k | Whiteboard / blackboard (press again for the screenshot) |
| Ctrl+5 (global) | Record the monitor under the pointer / stop and save |
| Ctrl+Shift+5 (global) | Pick an area and record it / stop and save |
| Drag (picking an area) | Choose the area; a click picks the whole monitor |
| Esc / right click (picking an area) | Cancel |

## Recording

ffmpeg records H.264 (and AAC from the default microphone, if enabled) to a
temporary file in `~/.cache/xoomit/`. Settings tuned for screens (CRF 28, a
keyframe every 10 seconds) keep files small: a still screen costs a few KB per
second. Saving as MP4 or MKV copies the streams, so it is instant; WebM (VP9 +
Opus) and GIF (12 fps, optimized palette) are converted, with a progress
window. The yellow frame is drawn just outside the recorded area, so a full
screen recording is 4 pixels smaller on each side than the monitor.

## Layout

- `src/main.rs`: single-instance GTK application, shared `App` state, tray menu
- `src/settings.rs`: preferences window
- `src/config.rs`: settings file and hotkey parsing
- `src/i18n.rs` + `locales/`: translations
- `src/tray.rs`: tray icon (GtkStatusIcon / XEmbed, through gtk-sys)
- `src/autostart.rs`: start with the system
- `src/icon.rs`: the icon, drawn with cairo
- `src/hotkeys.rs`: XGrabKey on a background thread, rebindable at runtime
- `src/overlay.rs`: screenshot, zoom, input grab and drawing modes
- `src/recorder.rs`: screen recording with ffmpeg, frame, save dialog, export
- `src/region.rs`: area picker for recordings
- `src/canvas.rs`: vector stroke model and Cairo rendering
