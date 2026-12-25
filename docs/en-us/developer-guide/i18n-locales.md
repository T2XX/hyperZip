# UI Translation Guide (Built-in Languages)

**HyperZip ships with Simplified Chinese, English, and Japanese built in.** Switch languages directly in **Settings → General → Interface language** — there are no external locale packs to import and no user locale files loaded at runtime.

---

## 1. Built-in Languages & Source Files

UI strings live in `crates/hyperzip-gui/src/ui/i18n.rs` and per-language files under `ui/i18n/`:

- `Language`: the supported language codes (`zh-cn`, `en-us`, `ja-jp`), defined in `hyperzip_core::config`
- `Msg`: one enum variant per translatable string in `i18n.rs`
- `tr(lang, msg)`: dispatches in `i18n.rs` to `tr()` in `i18n/zh_cn.rs`, `i18n/en_us.rs`, or `i18n/ja_jp.rs`

---

## 2. Editing or Adding Translations

1. Add a new `Msg` variant in `i18n.rs` for every new UI string.
2. Add the matching branch to `tr()` in `i18n/zh_cn.rs`, `i18n/en_us.rs`, and `i18n/ja_jp.rs` — never leave a language without a value.
3. Keep placeholders and formatting markers verbatim (see §4).
4. To add another language: extend the `Language` enum in `hyperzip_core::config`, add a locale module and dispatch arm in `i18n.rs`, and add the option to the interface-language selector in `ui/dialogs/settings/general.rs`.

---

## 3. Dictionary Rules

| Rule | Requirement |
| :--- | :--- |
| Source | Compile-time Rust match arms; no JSON files or runtime loading |
| Completeness | Every `Msg` variant must be handled for every `Language` (exhaustive `match`) |
| Fallback | New `Language` variants must still return a value for every `Msg` |
| Encoding | UTF-8 source, no runtime encoding detection |

---

## 4. Translation Notes

1. **Preserve placeholders** verbatim (e.g. `{path}`, `{count}`, `{err}`, `{size}`, `{shown}`, `{total}`, `{name}`, `{file}`, `{msg}`, `{bytes}`). Adjust word order if needed, but never translate the names inside the braces.
2. **Preserve number formatting** — sizes and percentages are formatted by the caller and passed in as strings.
3. **Verify the build** after editing:
   ```powershell
   cargo check -p hyperzip-gui
   ```
