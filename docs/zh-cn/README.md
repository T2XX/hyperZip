# HyperZip 文档（简体中文）

[English](../en-us/README.md) | **简体中文** · [全部语言](../README.md)

## 用户指南

面向把 HyperZip 当作软件来使用的用户。

| 文档 | 适用对象 | 内容说明 |
| :--- | :--- | :--- |
| [**支持格式与智能策略**](./user-guide/formats.md) | 所有用户 | 30 种格式说明、Smart Engine 策略、编码识别、分卷、容错恢复与后续计划 |
| [**安全与隐私**](./user-guide/security-privacy.md) | 所有用户 / 安全敏感场景 | MotW 继承、RTLO/双重扩展名拦截、Defender/AMSI、隐私打包、Windows Hello 密码本与强密码生成 |
| [**`hzip` 命令行参考手册**](./user-guide/cli-guide.md) | 命令行用户 / 运维 | `hzip.exe` 全部子命令、常用参数、哈希/恢复/密码本及脚本用法 |
| [**性能对比实测**](./user-guide/benchmarks.md) | 所有用户 | 与 7-Zip 26.00、Bandizip 8.03、官方 zstd 1.5.7、pigz 2.8、WinRAR 7.30 在 `.zip`/`.7z`/`.tar.zst`/`.tar.gz` 上的实测对比 |
| [**主题系统与外观指南**](./user-guide/themes.md) | 所有用户 | 9 套预设强调色种子、Windows 原生窗口材质、背景染色与外观微调 |

## 开发者指南

面向参与构建、打包或二次开发的贡献者。

| 文档 | 适用对象 | 内容说明 |
| :--- | :--- | :--- |
| [**系统架构设计文档**](./developer-guide/architecture.md) | 开发者 / 贡献者 | 项目目录树、Workspace 分层、源码模块说明、无锁流水线、安全校验阈值与 Shell 合并原理 |
| [**构建与发布指南**](./developer-guide/building-and-release.md) | 开发者 / 维护者 | 本地构建、便携包打包、MSI/Winget 模板与 GitHub Actions 发布流水线 |
| [**界面翻译指南**](./developer-guide/i18n-locales.md) | 译者 / 社区贡献者 | 内置简体中文 / English / 日本語说明与翻译规范 |

仓库级规范与政策位于根目录：[CONTRIBUTING](../../CONTRIBUTING.zh-CN.md) · [SECURITY](../../SECURITY.zh-CN.md) · [CHANGELOG](../../CHANGELOG.md)。

> 维护约定：`zh-cn/` 与 `en-us/` 目录下的文档保持一一对应；CLI 参数、默认值或行为变化时，请同步更新两种语言的 `user-guide/cli-guide.md`；发布流水线变更需同步 `developer-guide/building-and-release.md`；示例命令以 Windows PowerShell 为准。
