# UI Translation Guide (Built-in Languages)

**HyperZip ships with Simplified Chinese, English, and Japanese built in.** Switch languages directly in **Settings → General → Interface language** — there are no external locale packs to import and no user locale files loaded at runtime.

---

## 1. Built-in Languages & Source Files

All UI strings live in `crates/hyperzip-gui/src/ui/i18n.rs`:

- `Language`: the supported language codes (`zh-cn`, `en-us`, `ja-jp`), defined in `hyperzip_core::config`
- `Msg`: one enum variant per translatable string
- `tr(lang, msg)`: dispatches to `tr_zh_cn` / `tr_en_us` / `tr_ja_jp` match arms

---

## 2. Editing or Adding Translations

1. Add a new `Msg` variant for every new UI string.
2. Add the matching branch in each of the three language match arms (`tr_zh_cn`, `tr_en_us`, `tr_ja_jp`) — never leave a language without a value.
3. Keep placeholders and formatting markers verbatim (see §4).
4. To add another language: extend the `Language` enum in `hyperzip_core::config`, add a translated match arm for every `Msg`, and add the option to the interface-language selector in `ui/dialogs.rs`.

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
