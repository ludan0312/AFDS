# P1-G 正式发布记录（1.1.0–1.1.2）

> **1.1.2 许可证纠错（重要）：** 1.0.0–1.1.1 的 `LICENSE` 被错误写成自拟的 Non-Commercial 许可并把 `MITNC` 解释为 Non-Commercial，这不符合上游。自 1.1.2 起，原创代码许可证逐字采用 [the-shop/mitnc](https://github.com/the-shop/mitnc) commit `5230ebdd3ca877695d18482a0c079fd1074df595` 的 **MIT + NO CLAUDE License (MITNC-1.0)** 正文，仅替换版权行为 `Copyright (c) 2026 ludan0312`。正式 SPDX 自定义标识为 `LicenseRef-MITNC-1.0`；它允许非排除方商用，只排除 Anthropic, PBC 及其关联范围，属于 source-available 但不属于 OSI 开源。旧 tag/旧 release 资产保持原样不改写，并在旧 Release 说明中标注此错误。错误的“非商业、商业用途需另行授权”描述自本版全部删除；第三方依赖许可证不变。

> **1.1.1 热修：** `b942537` 修复 SDK/MCP 第二轮会话 `unknown_session`/`SessionDenied` 误报与媒体首帧竞态；仅 SDK/MCP 源码变化，Android/NAS 继续使用 1.1.0。已生成并验证独立签名包 `dist/release/AFDS-1.1.1/`；下表 1.1.0 产物保持不变。

**状态：本地签名发布包已生成并验证（待所有者最终确认/分发）。**

**预发布沿革：** `0.5.0-dev` code7（E2a 合成链路）、`0.5.0-dev` code8（E2b 截图/输入/黑名单）、`0.6.0-dev` code9（E2c 帧流/文本/隐私配置/MCP）均为候选自验版本，已由 `1.0.0` code10 替换；它们不属于正式发布产物，只有旧镜像保留作回滚。仓库公开配置示例使用 RFC 示例域名 `afds.example.com` 和占位证书路径，不含个人地址/密钥。

- 原创代码许可证：`MIT + NO CLAUDE License (MITNC-1.0)` / `LicenseRef-MITNC-1.0`（MIT 风格宽松条款；仅排除 Anthropic, PBC 及其关联方；允许其他主体商用；source-available，非 OSI 开源）；见 [LICENSE](../../LICENSE) 与上游 `5230ebdd3ca877695d18482a0c079fd1074df595`。
- 第三方：`THIRD_PARTY_NOTICES.md` 与 `licenses/` 从 Cargo.lock 元数据/上游许可证文件生成；`sbom.cdx.json`（CycloneDX 1.5）；Python SDK/MCP 仅标准库，无第三方 pip 包。
- 最终版本 `1.1.0`；Android `versionCode=11`；ZIP `AFDS-1.1.0-arm64.zip`，SHA-256 `6875a253dd48f10f0c877b6af0af0c001acb43bb74a0dc6e8bce79ca5877ef42`；agent SHA-256 `1c05a4682f2e9b16326dd43f923e6bc4df94a2de9a847d7b7d3c248794d34390`。
- 最终 NAS 镜像 `afds-nas:1.1.0`（镜像 ID `8c2103b9…99efd`，容器 `6dd1a585…b4a9e`），二进制 SHA-256 `540651182dedcbafe92aa4b2ad3892cd900d75279aebb2a0b00156edb7e9c6cc`；已部署 Unraid healthy；手机已安装 versionCode 11，默认 `auto_approve_real=true`，真机验证无批准点击自动批准全部真实 scope、snapshot/stream 成功，并已 `halt`。
- 发布工具 `tools/release.py`：确定性 tar/gzip、模块 ZIP、NAS 镜像 tar.gz、SDK 源码、文档、许可证归集、SBOM、`SHA256SUMS`、Ed25519 分离签名、`--verify`。私钥只在所有者本机受限目录，仓库只含公钥 `keys/afds-release-ed25519.pem`。已运行 `--verify`。
- 回滚：上一候选镜像 `afds-nas:0.6.0-dev-e2c-local` 与旧 0.4/0.5 镜像仍保留在 Unraid；手机此前 versionCode 9 已由最终版替换，回滚需保留的旧 ZIP 重装（最终 ZIP 可在发布目录）。
- 已知限制：该许可证因针对特定主体的限制不是 OSI 开源；没有公网安全认证、不是生产级高可用系统；`capture.stream` 仅为受控 PNG 帧流。许可证不限制非排除方的商业使用。发布签名是项目自签 Ed25519，不是 CA/应用商店签名。

- **1.1.0 授权模式：** 按所有者最终要求 `auto_approve_synthetic` 与 `auto_approve_real` 缺省均为 `true`，全部功能默认自动可用，只保留手动停止权；这不是逐次授权模型，任何有效的管理员客户端证书在手机在线期间都可直接操作。旧的 `v1.0.0` tag/签名发布包保留为手动批准版本历史。
