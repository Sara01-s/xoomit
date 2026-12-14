// xoomit - On-screen zoom and annotation tool for X11
// Copyright (C) 2026 Sara01-s
//
// This program is free software; you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation; either version 2 of the License, or
// (at your option) any later version.

//! Interface translations. Each language is a plain `key = text` file in
//! `locales/` (see locales/README.md). The built-in ones are compiled in;
//! files in ~/.local/share/xoomit/locales/ are loaded at runtime, so a
//! translation can be tried without compiling. English is the fallback for
//! any missing key.

use std::cell::RefCell;
use std::collections::HashMap;

use gtk::glib;

/// Built-in languages: (code, file). To add one, see locales/README.md.
const BUILTIN: &[(&str, &str)] = &[
    ("en", include_str!("../locales/en.txt")),
    ("es", include_str!("../locales/es.txt")),
];

/// Value of the language setting that follows the desktop's language.
pub const SYSTEM: &str = "system";
pub const DEFAULT: &str = "en";

type Strings = HashMap<String, String>;

struct Catalog {
    current: Strings,
    english: Strings,
}

thread_local! {
    static CATALOG: RefCell<Catalog> = RefCell::new(Catalog {
        current: parse(BUILTIN[0].1),
        english: parse(BUILTIN[0].1),
    });
}

fn parse(text: &str) -> Strings {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().replace("\\n", "\n")))
        .collect()
}

fn user_dir() -> std::path::PathBuf {
    glib::user_data_dir().join("xoomit").join("locales")
}

/// Every language: built-in plus the user's own files (which win).
fn all() -> Vec<(String, Strings)> {
    let mut langs: Vec<(String, Strings)> =
        BUILTIN.iter().map(|(code, text)| (code.to_string(), parse(text))).collect();
    if let Ok(dir) = std::fs::read_dir(user_dir()) {
        for entry in dir.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("txt") {
                continue;
            }
            let (Some(code), Ok(text)) = (
                path.file_stem().and_then(|s| s.to_str()).map(str::to_string),
                std::fs::read_to_string(&path),
            ) else {
                continue;
            };
            let strings = parse(&text);
            match langs.iter_mut().find(|(c, _)| *c == code) {
                Some(existing) => existing.1.extend(strings),
                None => langs.push((code, strings)),
            }
        }
    }
    langs
}

/// (code, native name) of every available language, for the selector.
pub fn available() -> Vec<(String, String)> {
    all()
        .into_iter()
        .map(|(code, s)| {
            let name = s.get("language.name").cloned().unwrap_or_else(|| code.clone());
            (code, name)
        })
        .collect()
}

/// `pref` is a language code or `SYSTEM`.
pub fn set_language(pref: &str) {
    let langs = all();
    let find = |code: &str| langs.iter().find(|(c, _)| c == code).map(|(_, s)| s.clone());

    let chosen = if pref == SYSTEM {
        // "es_CL.UTF-8" -> try "es_CL", then "es".
        glib::language_names().iter().find_map(|name| {
            let name = name.split(['.', '@']).next().unwrap_or("");
            find(name).or_else(|| find(name.split('_').next().unwrap_or("")))
        })
    } else {
        find(pref)
    };
    let english = find("en").unwrap_or_default();
    CATALOG.with(|c| {
        *c.borrow_mut() = Catalog { current: chosen.unwrap_or_else(|| english.clone()), english };
    });
}

/// Translated text for `key` (English if missing, the key itself as a last resort).
pub fn tr(key: &str) -> String {
    CATALOG.with(|c| {
        let c = c.borrow();
        c.current.get(key).or_else(|| c.english.get(key)).cloned().unwrap_or_else(|| key.to_string())
    })
}

/// `tr` with `{name}` placeholders filled in.
pub fn trf(key: &str, args: &[(&str, &str)]) -> String {
    args.iter()
        .fold(tr(key), |s, (name, value)| s.replace(&format!("{{{name}}}"), value))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every built-in language must only use keys that exist in English
    /// (catches typos), and the interface rule: no em dashes, no middle dots.
    #[test]
    fn locales_are_consistent() {
        let english = parse(BUILTIN[0].1);
        for (code, text) in BUILTIN {
            for (key, value) in parse(text) {
                assert!(english.contains_key(&key), "{code}: unknown key {key}");
                assert!(!value.contains('\u{2014}') && !value.contains('\u{b7}'), "{code}: {key} uses a forbidden character");
            }
        }
    }
}
