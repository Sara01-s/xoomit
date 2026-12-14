# Translations

Every language is one plain text file in this folder, named with its language
code: `en.txt`, `es.txt`, `pt_BR.txt`, `de.txt`...

```
# comment
key = text shown in the interface
```

- `en.txt` is the reference: it has every key. Copy it to start a new language.
- Translate only the right side of `=`. Keep the `{placeholders}` as they are.
- `language.name` is the name of the language in that language ("Deutsch",
  "Français"), shown in the language selector.
- A missing key falls back to English, so a partial translation still works.
- Do not use em dashes or middle dots; the interface avoids them.

## Try it without compiling

Copy your file to `~/.local/share/xoomit/locales/` (for example
`~/.local/share/xoomit/locales/de.txt`), restart xoomit and pick the language
in Preferences > General > Language. Files there override the built-in ones,
so you can also fix an existing translation that way.

## Add it to xoomit

1. Put the file in this folder.
2. Add one line to `BUILTIN` in `src/i18n.rs`:
   `("de", include_str!("../locales/de.txt")),`
3. Run `cargo build`, check every tab, and open a pull request.
