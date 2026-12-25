# 界面翻译指南（内置多语言）

**HyperZip 内置简体中文、English、日本語三种界面语言**，在 **设置 → 常规 → 界面语言** 中直接切换即可，无需导入外部语言包，也不会在运行时加载用户语言文件。

---

## 1. 内置语言与源文件

界面文案按语言拆分在 `crates/hyperzip-gui/src/ui/i18n.rs` 与 `ui/i18n/` 目录：

- `Language`：支持的语言代码（`zh-cn`、`en-us`、`ja-jp`），定义在 `hyperzip_core::config`
- `Msg`：`i18n.rs` 中每条可翻译文案对应的枚举变体
- `tr(lang, msg)`：在 `i18n.rs` 中分发到 `i18n/zh_cn.rs`、`i18n/en_us.rs`、`i18n/ja_jp.rs` 各自的 `tr()` 匹配分支

---

## 2. 修改或新增翻译

1. 在 `i18n.rs` 中为每条新增文案添加一个 `Msg` 枚举变体。
2. 在 `i18n/zh_cn.rs`、`i18n/en_us.rs`、`i18n/ja_jp.rs` 的 `tr()` 匹配分支中同步补齐，不允许某个语言缺值。
3. 原样保留占位符与格式标记（见第 4 节）。
4. 如需新增内置界面语言：扩展 `hyperzip_core::config` 中的 `Language` 枚举、新建词典模块并在 `i18n.rs` 的 `tr()` 中分发，同时在 `ui/dialogs/settings/general.rs` 的界面语言选择器中加入该选项。

---

## 3. 词典规则

| 规则 | 要求 |
| :--- | :--- |
| 数据来源 | 编译期 Rust 匹配分支，无 JSON 文件、无运行时加载 |
| 完整性 | 每个 `Msg` 变体都必须在每个 `Language` 下被处理（`match` 穷尽） |
| 回退机制 | 新增 `Language` 变体后，仍需为每个 `Msg` 返回文案 |
| 编码 | 源文件统一 UTF-8，运行时不做编码探测 |

---

## 4. 翻译注意事项

1. **保留占位符变量**：形如 `{path}`、`{count}`、`{err}`、`{size}`、`{shown}`、`{total}`、`{name}`、`{file}`、`{msg}`、`{bytes}` 的占位符由调用方动态替换，翻译时可调整语序，但不要翻译花括号内的变量名。
2. **保留数字格式**：容量、百分比等格式化结果由调用方生成后以字符串传入。
3. **修改后校验编译**：
   ```powershell
   cargo check -p hyperzip-gui
   ```
