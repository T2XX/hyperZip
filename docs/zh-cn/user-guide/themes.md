# 主题系统与外观指南

本文档说明 **HyperZip** 的外观体系：9 套预设强调色种子、Windows 原生窗口材质、背景染色与各项外观微调参数。

> 所有样式均由 egui 在 `crates/hyperzip-gui/src/ui/theme.rs` 中原生实现，不存在 CSS Tokens、注入式样式表或 `.hztheme` 主题包。

---

## 1. 外观配置结构

HyperZip 的外观设置保存在共享的 `hyperzip.json` 中：

| 字段 | 取值范围 | 默认值 | 说明 |
| :--- | :--- | :--- | :--- |
| `theme_preset` | 9 套预设之一 | `win11-mica` | 当前内置预设（仅提供强调色种子） |
| `theme_accent` | `#rrggbb` 或空 | 空 | 强调色覆盖值；留空则跟随预设 |
| `theme_sync_system_accent` | `true` / `false` | `true` | `theme_accent` 为空时跟随 Windows 系统强调色 |
| `theme_material` | `""` / `mica` / `mica-alt` / `acrylic` / `none` | `""` | 窗口背景材质（`""` 表示默认 Mica） |
| `theme_tint` | `default` / `accent` / `deep-blue` / `frost` / `warm-paper` | `default` | 背景染色系 |
| `theme_radius` | `0` – `24` px | `12` | 卡片 / 控件圆角 |
| `theme_opacity` | `0.25` – `1.0` | `0.78` | 半透明窗口背景不透明度 |
| `theme_row_height` | `22` – `44` px | `30` | 归档列表行高 |
| `ui_font_size` | `11.0` – `18.0` px | `13.5` | 界面基础字号 |
| `ui_scale` | `0.75` – `1.75`（7 档） | `1.0` | 整体界面缩放（快捷键 `Ctrl +/-/0`） |
| `color_mode` | `auto` / `light` / `dark` | `auto` | 深浅色外观偏好 |

> 旧版 `theme` 字段（`system` / `dark` / `light`）仍会被读取，并与 `color_mode` 保持同步。

强调色由 `hyperzip_core::theme::generate_m3_scheme` 的 Material Design 3 色板生成：单一 `#RRGGBB` 种子派生全部强调色、表面层级与语义色，深浅色模式保持一致。

---

## 2. 预设强调色种子（共 9 套）

| ID | 强调色种子 | 说明 |
| :--- | :--- | :--- |
| `win11-mica` | 无（跟随系统 / M3 默认） | 默认预设，贴合 Windows 11 系统强调色 |
| `translucent-glass` | 无（跟随系统 / M3 默认） | 历史兼容 ID；通透观感由窗口材质与透明度控制 |
| `mica-alt` | 无（跟随系统 / M3 默认） | 历史兼容 ID；建议搭配 `theme_material = "mica-alt"` |
| `nord-frost` | `#88c0d0` | 低饱和冷灰蓝配色，柔和护眼 |
| `catppuccin-mocha` | `#cba6f7` | 深邃炭蓝底色配柔和薰衣草紫强调色 |
| `ocean-breeze` | `#0ea5e9` | 深浅自适应的清透青蓝主题 |
| `warm-paper` | `#c26d3a` | 温润暖白与陶土橙强调色 |
| `compact-geek` | 无（跟随系统 / M3 默认） | 历史兼容 ID；高信息密度由行高、字号与圆角参数控制 |
| `soft-frost` | 无（跟随系统 / M3 默认） | 历史兼容 ID；柔和观感由主题色与不透明度控制 |

预设只定义强调色种子，窗口材质与背景染色需单独选择。当前 GUI 未提供预设切换器，`theme_preset` 主要用于兼容旧配置中的强调色种子；实际外观由强调色、材质、染色与微调参数共同决定。

---

## 3. Windows 原生窗口材质

窗口材质通过 `window-vibrancy` 在 `crates/hyperzip-gui/src/ui/theme.rs` 中应用，并同步通过 DWM 开启 Windows 11 原生圆角（`DWMWA_WINDOW_CORNER_PREFERENCE = DWMWCP_ROUND`）：

| 材质值 | 底层 API | 视觉表现 |
| :--- | :--- | :--- |
| `mica` | `apply_mica` | 采样桌面壁纸的柔和云母底色，不实时透出下方窗口 |
| `mica-alt` | `apply_tabbed` | 更沉稳的双层云母底色（Tabbed 材质） |
| `acrylic` | `apply_acrylic` | 实时透出下方桌面与其他窗口 |
| `none` | 无 | 纯色背景，不启用 DWM 模糊 |

---

## 4. 语义色板

所有控件从 `ui/theme.rs` 中的 `Palette` 取色，该结构由当前 M3 色板派生：

| 字段 | 说明 |
| :--- | :--- |
| `bg` / `surface` / `raised` / `overlay` | 窗口底色、面板表面、抬升卡片与浮层 |
| `input_bg` / `btn_bg` / `faint` / `border` / `border_strong` | 控件表面与分割线 |
| `wash` / `wash_strong` / `selection` | 悬停、按下与选中态遮罩 |
| `text` / `text_muted` / `text_subtle` | 主文本、次级文本与弱化文本 |
| `accent` / `accent_hover` / `accent_active` / `accent_soft` / `on_accent` | 强调色各状态及其前景色 |
| `danger` / `ok` / `warn` / `folder` | 语义状态色 |
| `radius` / `radius_lg` / `radius_sm` / `radius_xs` | 由圆角设置派生的各级圆角 |
