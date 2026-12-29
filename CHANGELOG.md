# 1.1.3-dev.2 · 开发快照

- NAS 策略 v2 支持按客户端分配设备，列表和会话请求受限，热重载可单独撤权。三套独立身份已完成并发登录验收。
- 设备身份被旧连接占用时自动退避，中继探测并清理空闲失联连接。通过首次解锁前重连及 Wi-Fi、蜂窝切换实测。
- 本标签标记仓库快照。中继镜像为 1.1.3-dev.2，手机模块为 1.1.3-dev.1，Rust 和 Python 包仍为 1.1.3-dev。未发布签名安装包。

## 1.1.3-dev · P0

- 新增独立签发容器入口、手机 WebUI 与 AI CLI，支持首次审批、自动领取和续期、按登记吊销。更新认证后全自动执行的 MCP 与 Skill 创建指令。
- 增加独立客户端登记工具、身份核对和按设备互斥的 device_busy。
- MCP 有界恢复，切换会话后先返回截图，写操作不重放。手机停止会话同时断开网络。
- 手机增加直连错误分类、可选 IPv4 限制和 LAN 备用入口。旧配置兼容，部署前请阅读迁移说明。

# AFDS 1.1.2 — 许可证纠错版

发布日期：2026-12-24。功能与 1.1.0/1.1.1 相同，本版只纠正许可证及重新发行。

- **纠错说明：** 1.0.0–1.1.1 的 `LICENSE` 错误地自行写成 “AFDS Non-Commercial License 1.0”，把 “MITNC/NC” 误释为 Non-Commercial，并加入禁止商业使用限制；这不是项目所有者的真实授权意图。旧 tag、commit 与已发布签名资产保留不改写，旧 GitHub Release 说明已标注错误并指向本版。
- **正确许可证：** 逐字采用 [the-shop/mitnc](https://github.com/the-shop/mitnc) commit `5230ebdd3ca877695d18482a0c079fd1074df595` 的 **MIT + NO CLAUDE License (MITNC-1.0)** 正文，仅按上游说明把版权行替换为 `Copyright (c) 2026 ludan0312`。不是 Non-Commercial；允许非排除方商用，只排除 Anthropic, PBC 及其定义范围内的关联方、代其行事者和其爬虫/训练/评估等自动化系统。因针对性主体限制属于 source-available，不是 OSI 开源或 FSF 自由软件。SPDX 自定义标识仍为 `LicenseRef-MITNC-1.0`（与上游一致）。
- 元数据：`Cargo.toml` 按上游说明仅保留 `license-file = "LICENSE"`，删除 `license = ...`；Python SDK `__license__` 与 MCP serverVersion 更新；Android 模块 ZIP 现在包含 `LICENSE` 并升级到 1.1.2 / versionCode 12；NAS 镜像标签/版本为 1.1.2，并在镜像内 `/usr/share/doc/afds/LICENSE` 包含原文；SBOM 根组件/发布 manifest 增加正确的许可证与上游归属字段。第三方依赖、引用组件和其许可证没有重新授权。
- 发行：`AFDS-1.1.2-arm64.zip`、`afds-nas:1.1.2`、完整签名发布归档、SHA256SUMS、Ed25519 签名和 SBOM 重新生成；旧 1.1.0/1.1.1 资产不覆盖。

# AFDS 1.1.1 — SDK/MCP 热修

发布日期：2026-12-23。Android 与 NAS 仍为 1.1.0，无需重新安装手机模块或替换 NAS 镜像。

- 修复第二轮会话误报：SDK 不再把上一轮关闭媒体后迟到的、无 `request_id` 的 `unknown_session` 当作新 `session.request` 或待批准会话的回复；该错误曾导致第一轮真实会话其实已自动批准，却报告失败，模型重试第二次后被手机以 `SessionDenied` 拒绝。
- 修复结束顺序：MCP `afds_real_session_end` 先等待控制通道 `session.stopped` 确认，再关闭媒体；空闲时释放 `admin-laptop` 的单一 NAS 控制连接。
- MCP 开始真实会话时等待短时间让手机媒体连接就绪，避免立刻 snapshot 的首帧丢失/超时。
- 回归：同一个 MCP 进程连续两轮 `start → snapshot → end` 真机通过；Python 27 项通过；不再出现 `unknown_session` / `SessionDenied`。GitHub main 修复提交 `b942537`；本 1.1.1 热修发布归档包含修复后的 SDK/MCP 和未变更的 1.1.0 Android/NAS 二进制。
- 注意：同一 `admin-laptop` 证书只允许一条 NAS 控制连接；不要同时运行两个 AFDS MCP 客户端（本事件中检测到 DSH 与 Codex 各有一个 `afds_sdk.mcp` 子进程，可能触发 `identity_already_connected`）。

# AFDS 1.1.0

发布日期：2026-12-23。所有者最终指示：**全部功能默认自动授权，只保留手动停止权。**

- 新增 `auto_approve_real`，`auto_approve_synthetic` 与 `auto_approve_real` 缺省均为 `true`；真实 `capture.snapshot`、`capture.stream`、`ui.action` 与合成回显都在手机在线时自动批准，无需逐次点击；仓库示例同步改为默认开启。
- 保留手动停止：页面“停止本次真实控制会话”“断开 NAS”“立即停止”/模块操作按钮、root CLI `net-stop-session`/`net-stop`/`halt`；停止后不自动恢复，重新启动服务/开机才重新联网。
- 显式设对应字段 `false` 才回到逐次手动批准；黑名单/隐私名单/文本开关仍生效，但默认空名单不提供应用隔离。
- 安全影响：手机在线且 NAS 接受客户端证书时，授权客户端可无需再次确认采集屏幕/帧流并操作手机，等同长期完全授权。Android versionCode 11，ZIP SHA-256 `6875a253dd48f10f0c877b6af0af0c001acb43bb74a0dc6e8bce79ca5877ef42`；agent SHA-256 `1c05a4682f2e9b16326dd43f923e6bc4df94a2de9a847d7b7d3c248794d34390`。NAS 服务端线协议未变，仍为 1.0.0；手机模块已真机验证无点击自动批准真实会话并可手动停止，测试后服务已 `halt`。

# AFDS 1.0.0

发布日期：2026-12-23（所有者自验版）。

## 预发布沿革（非正式发布，仅供追溯）

- `0.5.0-dev`（Android versionCode 7）：P1-E2a 合成回显链路、私有 CA mTLS/WSS、自动合成模式、可配置心跳/重连；手机 code7 已替换。
- `0.5.0-dev`（Android versionCode 8）：P1-E2b 真实 `capture.snapshot`/`ui.action`、逐次 owner 批准、页面可编辑 `blocked_packages` 黑名单；已由 1.0.0 替换。
- `0.6.0-dev`（Android versionCode 9）：P1-E2c `capture.stream` PNG 帧流、`text`/`enter`、隐私配置页、MCP 适配器候选；已由 1.0.0 替换。
- 预发布版本及 `-dev` 镜像/候选 ZIP 不属于正式发布时间线；正式发布只有 `1.0.0`（versionCode 10）。旧镜像/部分旧 ZIP 仅保留作回滚，不随签名发布包分发。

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
