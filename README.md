<div align="center">
<img src="assets/demo.gif" width="640">
</div>

On-screen zoom and annotation tool for X11 (and XWayland), in Rust with GTK 3.
Based on [ZoomIt](https://learn.microsoft.com/en-us/sysinternals/downloads/zoomit)
by Microsoft Sysinternals; independent, not affiliated.

Also the flashlight feature is based on [boomer](https://github.com/tsoding/boomer).

- **Zoom** (Ctrl+1): magnify the monitor under the pointer; click to freeze and draw.
- **Live zoom** (Ctrl+4): magnify while everything keeps working.
- **Draw** (Ctrl+2): pen, shapes, arrows, text, eraser, whiteboard.
- **Record** (Ctrl+5 monitor, Ctrl+Shift+5 area): MP4, WebM, MKV or GIF, via ffmpeg.

Tray icon, autostart, preferences window (shortcuts, colors, language, theme;
saved in `~/.config/xoomit/config.ini`). English and Spanish; more languages are
text files, see [locales/README.md](locales/README.md).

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
| Ctrl+Shift+drag | Arrow |
| `r` `g` `b` `o` `y` `p` | Colors |
| `e` | Eraser |
| `t` | Text |
| Wheel | Brush size |
| Ctrl+Z / Ctrl+Y | Undo / redo |
| Delete | Clear |
| `w` / `k` | White / black board |

### Zoom (frozen)

| Keys | Action |
| --- | --- |
| Wheel | Zoom level |
| `f` | Flashlight |
| `m` / `v` | Mirror |
| Esc / right click | Exit |

### Live zoom

| Keys | Action |
| --- | --- |
| Ctrl+Wheel, Ctrl+↑ ↓ | Zoom level |
| `f` | Flashlight |
| Esc | Exit |

> **AI:X**: this project was made with AI assistance. See <https://0rwx.com/>.
