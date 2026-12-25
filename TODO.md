# TODO

HyperZip 后续计划实现与完善的功能清单。相关格式现状与设计背景见 [`docs/zh-cn/user-guide/formats.md`](./docs/zh-cn/user-guide/formats.md)。

## 格式解析深度补齐

- [ ] **`.dmg` / `.vhd` / `.vhdx` 真实内容直读**：当前仅浏览基础容器/分区表和原始提取，补齐 DMG 压缩块（`zlib` / `bzip2` / `lzfse`）按分区解压，以及 VHD / VHDX 内文件系统（NTFS / exFAT / FAT32）只读浏览与提取。
- [ ] **Inno Setup 与 MSI 进阶支持**：补齐 Inno Setup 密码包解压与外部 `.bin` 分卷拼卷，以及 MSI 的 `.msp` / `.mst` 补丁变换与 Feature 过滤。
- [ ] **真实大样本回归测试集**：补充 Win10/11 `install.esd`、大 ISO（UDF 2.50 / 2.60）、多卷固实加密 RAR5 的自动化回归样本。
