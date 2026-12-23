# AFDS 1.0.0

发布日期：2026-12-23（所有者自验版）。

## 新增

- 真实屏幕单帧 `capture.snapshot`、受控 PNG 帧流 `capture.stream`、点击/滑动/返回/主页/回车、文本输入、白名单旁路之外的应用黑名单 `launch`。
- 所有真实 scope 必须本人在手机逐次批准；`auto_approve_synthetic` 只自动批准精确 `synthetic.relay`。
- WebUI 手动编辑应用黑名单、截图隐私名单、文本输入开关；root-only CLI 原子保存 `0600` 配置。
- Python SDK 真实会话与零依赖 stdio MCP 适配器（snapshot/stream/act/end，不自动重试）。
- 可复现签名发布工具：第三方许可证归集、CycloneDX SBOM、SHA-256 清单、Ed25519 分离签名。

## 安全与边界

- 仅 TLS 1.3 私有 CA mTLS 出站 WSS；无手机入站监听；NAS 只转发二进制，不解析真实媒体命令。
- 私钥、个人域名/IP、QQ 内容、运行截图不入库；测试后手机默认自动合成模式但服务停止。
- `capture.stream` 是有界 PNG 连拍帧流，不是 H264/音频；非 ASCII `input text` 受 Android 限制；`private_packages` 不是密码框识别；不能防御 root/ADB 或已获授权的恶意客户端。
- 未完成公网渗透/DoS/长期可靠性验收，未声称 OSI 开源；许可证为 `LicenseRef-MITNC-1.0`。
