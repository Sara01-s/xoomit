// xoomit - On-screen zoom and annotation tool for X11
// Copyright (C) 2026 Sara01-s
//
// This program is free software; you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation; either version 2 of the License, or
// (at your option) any later version.

//! "Start with the system": an XDG autostart entry
//! (~/.config/autostart/xoomit.desktop), which GNOME, KDE, XFCE, Cinnamon,
//! MATE, LXQt... all run.
//!
//! i3 does not run XDG autostart entries by itself (only through `dex`), so
//! on i3 without dex we also add a marked `exec` line to the i3 config and
//! remove it again when the option is turned off.

use std::path::PathBuf;

use gtk::glib;

const I3_MARKER: &str = "# xoomit: start with the system (managed by xoomit, toggled from its settings)";

fn desktop_file() -> PathBuf {
    glib::user_config_dir().join("autostart").join("xoomit.desktop")
}

/// Binary the autostart entries run. Prefers the installed copy
/// (`cargo install` puts it in ~/.cargo/bin) over the one running now, so
/// autostart keeps working after `cargo clean` or moving the source tree.
fn exe() -> String {
    let cargo_bin = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| glib::home_dir().join(".cargo"))
        .join("bin");
    let path_dirs = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .unwrap_or_default();
    path_dirs
        .into_iter()
        .chain(std::iter::once(cargo_bin))
        .map(|d| d.join("xoomit"))
        .find(|f| f.is_file())
        .or_else(|| std::env::current_exe().ok())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "xoomit".into())
}

/// Collapses line breaks so a value can never start a new key.
fn one_line(s: &str) -> String {
    s.chars().map(|c| if c == '\n' || c == '\r' { ' ' } else { c }).collect()
}

/// Quotes a program path for an `Exec=` line (XDG Desktop Entry spec).
fn exec_quote(path: &str) -> String {
    let mut out = String::from("\"");
    for c in one_line(path).chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn desktop_entry(comment: &str, exe: &str) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=xoomit\n\
         Comment={}\n\
         Exec={} --hidden\n\
         Icon=zoom-in\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n",
        one_line(comment),
        exec_quote(exe)
    )
}

/// The i3 `exec` line. i3 reads a double-quoted string as the whole command,
/// so the command goes inside one pair of quotes (escaping `\` and `"` for i3)
/// and the program path is single-quoted for the shell that runs it.
fn i3_exec_line(path: &str) -> String {
    let shell = format!("'{}' --hidden", one_line(path).replace('\'', "'\\''"));
    let i3 = shell.replace('\\', "\\\\").replace('"', "\\\"");
    format!("exec --no-startup-id \"{i3}\"")
}

/// Called at startup: if autostart is on, rewrite its entries in case the
/// binary moved (e.g. it was just installed with `cargo install`).
pub fn refresh() {
    if is_enabled() {
        if let Err(e) = set_enabled(true) {
            eprintln!("xoomit: could not update the autostart entry: {e}");
        }
    }
}

pub fn is_enabled() -> bool {
    desktop_file().exists()
}

pub fn set_enabled(on: bool) -> std::io::Result<()> {
    let path = desktop_file();
    if on {
        std::fs::create_dir_all(path.parent().unwrap())?;
        let entry = desktop_entry(&crate::i18n::tr("autostart.comment"), &exe());
        if std::fs::read_to_string(&path).ok().as_deref() != Some(entry.as_str()) {
            std::fs::write(&path, entry)?;
        }
    } else if path.exists() {
        std::fs::remove_file(&path)?;
    }
    if let Some(cfg) = i3_config_needing_exec() {
        set_i3_exec(&cfg, on)?;
    }
    Ok(())
}

/// The i3 config file, if we run under i3 and it does not use dex (which
/// would already start the XDG entry).
fn i3_config_needing_exec() -> Option<PathBuf> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    if !desktop.to_lowercase().contains("i3") && std::env::var_os("I3SOCK").is_none() {
        return None;
    }
    let home = glib::home_dir();
    let path = [glib::user_config_dir().join("i3").join("config"), home.join(".i3").join("config")]
        .into_iter()
        .find(|p| p.exists())?;
    let text = std::fs::read_to_string(&path).ok()?;
    let uses_dex = text
        .lines()
        .any(|l| !l.trim_start().starts_with('#') && l.contains("dex") && l.contains("autostart"));
    (!uses_dex).then_some(path)
}

/// Adds or removes our marker line and the `exec` line right after it.
fn set_i3_exec(path: &PathBuf, on: bool) -> std::io::Result<()> {
    let text = std::fs::read_to_string(path)?;
    let mut lines: Vec<&str> = Vec::new();
    let mut skip_next = false;
    for l in text.lines() {
        if skip_next {
            skip_next = false;
            // Only drop the line if it really is our exec; never user lines.
            if l.starts_with("exec ") && l.contains("--hidden") {
                continue;
            }
        }
        if l == I3_MARKER {
            skip_next = true;
            continue;
        }
        lines.push(l);
    }
    let exec = i3_exec_line(&exe());
    if on {
        lines.push(I3_MARKER);
        lines.push(&exec);
    }
    let mut out = lines.join("\n");
    out.push('\n');
    if out != text {
        std::fs::write(path, out)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i3_exec_line_is_added_once_and_removed_cleanly() {
        let dir = std::env::temp_dir().join(format!("xoomit-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config");
        let original = "set $mod Mod4\nbar {\n    tray_output primary\n}\n";
        std::fs::write(&path, original).unwrap();

        set_i3_exec(&path, true).unwrap();
        set_i3_exec(&path, true).unwrap(); // idempotent
        let on = std::fs::read_to_string(&path).unwrap();
        assert_eq!(on.matches(I3_MARKER).count(), 1);
        assert!(on.contains("exec --no-startup-id \"'") && on.contains("' --hidden\"\n"));
        assert!(on.starts_with(original));

        set_i3_exec(&path, false).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn desktop_entry_cannot_gain_extra_keys() {
        let e = desktop_entry("hi\nExec=/bin/evil\r\nX=1", "/we ird\"$x%f`\nExec=/bin/evil2/xoomit");
        let keys: Vec<&str> = e.lines().collect();
        assert_eq!(keys.iter().filter(|l| l.starts_with("Exec=")).count(), 1);
        assert_eq!(keys.iter().filter(|l| l.starts_with("X=")).count(), 0);
        assert!(e.contains(r#"Exec="/we ird\"\$x%%f\` Exec=/bin/evil2/xoomit" --hidden"#), "{e}");
    }

    #[test]
    fn i3_removal_keeps_user_lines_after_the_marker() {
        let dir = std::env::temp_dir().join(format!("xoomit-test-keep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config");
        std::fs::write(&path, format!("a\n{I3_MARKER}\nbindsym important\nb\n")).unwrap();
        set_i3_exec(&path, false).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a\nbindsym important\nb\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn i3_exec_line_stays_on_one_line() {
        assert!(!exec_quote("/a\nexec evil").contains('\n'));
    }
}
