# 安全策略

<a href="./SECURITY.md">English</a> | <b>简体中文</b>

## 支持范围

HyperZip 以 Windows 便携二进制形式分发，安全修复只覆盖最新发布的小版本线。

| 版本 | 是否支持 |
| :--- | :--- |
| 2.0.x（最新发布版） | 支持 |
| 更早的版本 / 自行编译的二进制 | 不支持 |

## 报告安全漏洞

**请勿为安全问题提交公开 Issue。** 请通过 GitHub 私密漏洞报告渠道提交：

1. 打开 <https://github.com/ns2250225/hyperZip/security/advisories/new>。
2. 说明问题、受影响的组件（桌面端 / `hzip` 命令行 / Shell 扩展 / 具体格式解析器）以及 HyperZip 版本。
3. 如有 PoC 请一并附上 —— 解析与解压类问题通常只需一个最小归档样本。

如果无法使用 GitHub Security Advisories，请提交一个**不含利用细节**的公开 Issue，向维护者索取私密沟通渠道。

### 报告内容建议

- HyperZip 版本（见「关于」对话框或 `hzip --version`）与 Windows 版本
- 完整的复现步骤，包括 `hzip` 参数或界面操作路径
- 复现所需的构造归档 / 文件
- 实际影响：崩溃、越界访问、路径逃逸、内存暴涨、数据泄露等

## 漏洞范围

在范围内：

- 解压路径处理：Zip Slip、绝对路径、盘符前缀、NTFS ADS、符号链接逃逸、Windows 保留设备名
- 解压炸弹与资源耗尽防护（`ZipBombGuard`、条目数与体积上限）
- 任一格式后端的解析内存安全与 panic
- 文件名欺骗防御（RTLO / 双向反转字符、双重扩展名）
- 密码本处理（DPAPI 调用、内存擦除）与隐私模式打包
- Windows Hello 门禁、Defender / AMSI 集成、MotW 继承

不在范围内：

- 需要主机已被攻陷、管理员级攻击者或物理接触才能触发的问题
- 不受支持的 Windows 版本与非 `x86_64` 架构的构建
- HyperZip 内不存在可利用路径的第三方 crate 漏洞（请反馈给上游）
- 社会工程、针对 GitHub 基础设施的拒绝服务、以及其他工具链的加固缺失

## 披露约定

请给维护者留出合理的修复时间后再公开细节。被采纳的报告会在 [CHANGELOG.md](./CHANGELOG.md) 中致谢，除非你希望匿名。
