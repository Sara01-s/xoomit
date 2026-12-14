<div align="center">
  <a href="https://www.youtube.com/watch?v=VBC0UVMmgaU">
    <img src="https://img.youtube.com/vi/VBC0UVMmgaU/maxresdefault.jpg" width="640">
  </a>
  <br>
  ▶️ Click the image to watch a demo
</div>

On-screen zoom and annotation tool for X11 (and XWayland), in Rust with GTK 3.
Based on [ZoomIt](https://learn.microsoft.com/en-us/sysinternals/downloads/zoomit)
by Microsoft Sysinternals; independent, not affiliated.

- **Zoom** (Ctrl+1): magnify the monitor under the pointer; click to freeze and draw.
- **Live zoom** (Ctrl+4): magnify while everything keeps working.
- **Draw** (Ctrl+2): pen, shapes, arrows, text, eraser, whiteboard.
- **Record** (Ctrl+5 monitor, Ctrl+Shift+5 area): MP4, WebM, MKV or GIF, via ffmpeg.

Tray icon, autostart, preferences window (shortcuts, colors, language, theme;
saved in `~/.config/xoomit/config.ini`). English and Spanish; more languages are
text files, see [locales/README.md](locales/README.md).

## Build

Arch: `sudo pacman -S rustup gtk3 ffmpeg && rustup default stable`
(ffmpeg is only needed to record).

    cargo install --path . --locked

Run `xoomit` (preferences) or `xoomit --hidden` (tray only). For an app
launcher entry, run `./install-launcher.sh`. Needs X11; no compositor required.

## Keys

Draw: drag = pen, Shift = line, Ctrl = rectangle, Tab = ellipse,
Ctrl+Shift = arrow, `r g b o y p` = color, `e` eraser, `t` text, wheel = size,
Ctrl+Z / Ctrl+Y = undo / redo, Delete = clear, `w` / `k` = white / black board.
Zoom: wheel = level, `f` = flashlight, `m` / `v` = mirror. Esc or right click leaves.
Live zoom: Ctrl+wheel or Ctrl+↑ ↓ = level, `f` = flashlight, Esc leaves.

> **AI:X**: this project was made with AI assistance. See <https://0rwx.com/>.
