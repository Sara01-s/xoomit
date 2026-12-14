<div align="center">
<img src="assets/demo.gif" width="640">
</div>

**xoomit is a ZoomIt alternative for Linux**: an on-screen zoom, live zoom,
screen annotation (pen, shapes, arrows, text) and screen recorder tool for
presentations, classes and demos. It runs on X11 (and XWayland), written in Rust
with GTK 3, and works with any window manager, no compositor required.
Based on [ZoomIt](https://learn.microsoft.com/en-us/sysinternals/downloads/zoomit)
by Microsoft Sysinternals; independent, not affiliated.

Also the flashlight feature is based on [boomer](https://github.com/tsoding/boomer).

- **Zoom** (Ctrl+1): magnify the monitor under the pointer; click to freeze and draw.
- **Live zoom** (Ctrl+4): magnify while everything keeps working.
- **Draw** (Ctrl+2): pen, shapes, arrows, text, eraser, whiteboard, rotate the view (Ctrl+R).
- **Record** (Ctrl+5 monitor, Ctrl+Shift+5 area): MP4, WebM, MKV or GIF, via ffmpeg;
  optional microphone and copy to clipboard.

Tray icon, autostart, preferences window (shortcuts, colors, language, theme;
saved in `~/.config/xoomit/config.ini`). English and Spanish; more languages are
text files, see [locales/README.md](locales/README.md).

## Why xoomit

- You want [ZoomIt](https://learn.microsoft.com/en-us/sysinternals/downloads/zoomit) on Linux: same workflow (zoom, draw, text, record), global shortcuts that work in any app.
- Unlike [boomer](https://github.com/tsoding/boomer) it also draws, types text, rotates the view and records the screen.
- Unlike Gromit-MPX it zooms, has a live zoom that keeps the screen usable, and records.

## Install

Install GTK 3 first:

| Distro | Command |
| --- | --- |
| Arch | `sudo pacman -S gtk3` |
| Debian / Ubuntu | `sudo apt install libgtk-3-dev` |
| Fedora | `sudo dnf install gtk3-devel` |

Then, from crates.io (compiles on your machine; needs [Rust](https://rustup.rs)):

```bash
cargo install xoomit --locked
```

From source:

```bash
git clone https://github.com/Sara01-s/xoomit
cd xoomit
cargo install --path . --locked
```

ffmpeg is only needed for recording.

Run `xoomit` (preferences) or `xoomit --hidden` (tray only). Needs X11; no
compositor required. For an app launcher entry, run `./install-launcher.sh`.

## Keys

| Keys | Action |
| --- | --- |
| Ctrl+1 | Zoom: magnify the monitor under the pointer, click to freeze and draw |
| Ctrl+2 | Draw |
| Ctrl+4 | Live zoom |
| Ctrl+5 | Record monitor |
| Ctrl+Shift+5 | Record area |

### Draw

| Keys | Action |
| --- | --- |
| Drag | Pen |
| Shift+drag | Line |
| Ctrl+drag | Rectangle |
| Tab+drag | Ellipse |
| Ctrl+Shift+drag | Arrow (head where you start) |
| Ctrl+Shift+right drag | Freehand line ending in an arrow head |
| `r` `g` `b` `o` `y` `p` | Colors |
| `e` | Eraser |
| `t` / Ctrl+T | Text / right-aligned text (the pointer is where lines end) |
| Wheel | Brush size |
| Ctrl+R | Rotate the view with the mouse; press again or click to fix it |
| Ctrl+Shift+R | Back to upright |
| Ctrl+Z / Ctrl+Y | Undo / redo |
| Delete | Clear |
| `w` / `k` | White / black board |
| Right click | Back to zoom, if you came from it |
| Esc | Leave |

While typing text: Enter new line, Backspace delete, wheel font size, Esc or click to finish.

### Zoom (frozen)

| Keys | Action |
| --- | --- |
| Wheel, ↑ ↓ | Zoom level |
| Move the mouse | Move the view |
| `f` | Flashlight (F+wheel: its size) |
| `m` / `v` | Mirror left-right / upside down |
| `w` / `k` | White / black board, to draw on |
| Esc / right click | Exit |

### Live zoom

| Keys | Action |
| --- | --- |
| Ctrl+Wheel, Ctrl+↑ ↓ | Zoom level |
| `f` | Flashlight (F+wheel: its size) |
| Ctrl+1 | Freeze as a still zoom, same level |
| Ctrl+2 | Freeze and draw on it |
| Esc, Ctrl+4 | Exit |

### Record area

| Keys | Action |
| --- | --- |
| Drag | Choose the area |
| Click | Record the whole screen |
| Esc / right click | Cancel |

> **AI:X**: this project was made with AI assistance. See <https://0rwx.com/>.
