# HyperZip Documentation / 文档

Documentation is available in two languages, each split into a **user guide** and a **developer guide**.
文档提供两种语言，每种语言下分为 **用户指南** 与 **开发者指南**。

## English

- [English documentation index](./en-us/README.md)
  - [`en-us/user-guide/`](./en-us/user-guide/) — formats, security & privacy, CLI reference, themes
  - [`en-us/developer-guide/`](./en-us/developer-guide/) — architecture, build & release, UI translation

## 简体中文

- [简体中文文档索引](./zh-cn/README.md)
  - [`zh-cn/user-guide/`](./zh-cn/user-guide/) — 格式支持、安全与隐私、命令行手册、主题系统
  - [`zh-cn/developer-guide/`](./zh-cn/developer-guide/) — 系统架构、构建与发布、界面翻译

## Directory Layout / 目录结构

```text
docs/
├── README.md               # this index / 本索引
├── en-us/
│   ├── README.md           # English index
│   ├── user-guide/         # end-user documentation
│   └── developer-guide/    # contributor documentation
└── zh-cn/
    ├── README.md           # 简体中文索引
    ├── user-guide/         # 面向使用者的文档
    └── developer-guide/    # 面向贡献者的文档
```

> Maintenance rule / 维护约定: `en-us/` and `zh-cn/` must stay in one-to-one sync — a document added or renamed on one side must be mirrored on the other, with the same file name and section order.
> `en-us/` 与 `zh-cn/` 必须一一对应：一侧新增、重命名或删除文档时，另一侧需同步调整，保持文件名与章节顺序一致。
