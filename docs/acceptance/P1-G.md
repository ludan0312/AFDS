# P1-G 正式发布收口 · 1.0.0

**状态：本地签名发布包已生成并验证（待所有者最终确认/分发）。**

**预发布沿革：** `0.5.0-dev` code7（E2a 合成链路）、`0.5.0-dev` code8（E2b 截图/输入/黑名单）、`0.6.0-dev` code9（E2c 帧流/文本/隐私配置/MCP）均为候选自验版本，已由 `1.0.0` code10 替换；它们不属于正式发布产物，只有旧镜像保留作回滚。仓库公开配置示例使用 RFC 示例域名 `afds.example.com` 和占位证书路径，不含个人地址/密钥。

- 原创代码许可证：`LicenseRef-MITNC-1.0`（非商业源码许可，非 OSI 开源）；见 [LICENSE](../../LICENSE)。
- 第三方：`THIRD_PARTY_NOTICES.md` 与 `licenses/` 从 Cargo.lock 元数据/上游许可证文件生成；`sbom.cdx.json`（CycloneDX 1.5）；Python SDK/MCP 仅标准库，无第三方 pip 包。
- 最终版本 `1.0.0`；Android `versionCode=10`；ZIP `AFDS-1.0.0-arm64.zip`，SHA-256 `2dc2fe1b6306be3697a2507c2ea1a503cd0f9e227bfa7ed21de3ad1c14827b43`；agent SHA-256 `e34e72cf62b5032271cfc8f103dbfcbbe40952b4804483cc4ffba63917598890`。
- 最终 NAS 镜像 `afds-nas:1.0.0`，二进制 SHA-256 `62a53abcd97b5a0f47e2640529671a47cb218434800705bdaa6c3abc45f4e649`；已部署 Unraid healthy；手机已安装 versionCode 10 并真机完成自动上线、真实会话 snapshot 烟雾测试；测试后已 `halt`。
- 发布工具 `tools/release.py`：确定性 tar/gzip、模块 ZIP、NAS 镜像 tar.gz、SDK 源码、文档、许可证归集、SBOM、`SHA256SUMS`、Ed25519 分离签名、`--verify`。私钥只在所有者本机受限目录，仓库只含公钥 `keys/afds-release-ed25519.pem`。已运行 `--verify`。
- 回滚：上一候选镜像 `afds-nas:0.6.0-dev-e2c-local` 与旧 0.4/0.5 镜像仍保留在 Unraid；手机此前 versionCode 9 已由最终版替换，回滚需保留的旧 ZIP 重装（最终 ZIP 可在发布目录）。
- 已知限制：没有 OSI 认可、没有公网安全认证、不是生产级高可用系统；所有真实采集/控制必须 owner 逐次批准，`capture.stream` 仅为受控 PNG 帧流；许可证商业用途需另行书面授权。发布签名是项目自签 Ed25519，不是 CA/应用商店签名。
