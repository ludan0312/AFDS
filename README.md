# AFDS · 让你授权的 AI 安全地看屏幕、动手机

多用户、多设备授权策略 v2 已上线。[Codex、桌面和服务器 DeepSeek Harness](docs/acceptance/client-switch-handoff-2026-12-29.md) 使用独立配置。切网提速留待下一版本。

> [v1.1.3-dev.2 预发布](https://github.com/ludan0312/AFDS/releases/tag/v1.1.3-dev.2) 包含手机模块 1.1.3-dev.1、NAS 中继镜像 1.1.3-dev.2 和签名校验清单。见[重启回归](docs/acceptance/P0-reconnect.md)、[P0 验收](docs/acceptance/P0-1.1.3.md) 和 [P0-1C 验收](docs/acceptance/P0-1C.md)。

**Autopilot Flight Director System** 是一套“手机远程助手”：

- 手机通过私有 CA/mTLS 主动连接你自己的 NAS，不开放手机监听端口。
- 首次登记并完成证书认证后，AI 可以截屏、取一段有界帧流、点按、滑动、返回/主页、输入文本、打开指定应用。
- NAS 只做加密转发，不解码、不记录屏幕内容；AI 通过 Python SDK 或 MCP 使用这些能力。
- **认证后默认全自动，所有者随时可以停止。** `auto_approve_synthetic` 与 `auto_approve_real` 缺省均为 `true`：手机在线时，任何持有有效管理员客户端证书的请求都可直接开启真实截图/帧流/输入会话，无需逐次点击批准；点击页面停止按钮、断开或 `halt` 立即终止，且不会自动恢复。如显式把对应字段设为 `false` 可恢复手动批准。

![AFDS 工作方式](docs/images/overview.svg)

> 当前最新发布：**1.1.2 许可证纠错版**（MIT + NO CLAUDE）；Android `1.1.2` / versionCode 12，NAS `afds-nas:1.1.2`。功能与 1.1.0/1.1.1 相同：默认全部功能自动批准，只保留手动停止权。详见 [CHANGELOG](CHANGELOG.md) 和 [P1-G 发布记录](docs/acceptance/P1-G.md)。

## 你能用它做什么

- 让 AI 打开手机上的 QQ、设置等应用，按你的目标读屏、点按、滚动、搜索、填写非敏感文本。
- 通过 MCP 把手机操作能力提供给支持 MCP 的通用 AI 客户端；AI 每一步都只能使用你已批准的当前会话。
- 在 WebUI 中设置：
  - **应用黑名单**：禁止真实 `launch` 打开指定包名
  - **截图隐私名单**：某应用在前台时拒绝 snapshot / stream
  - **是否允许真实文本输入**

## 快速开始 · 1.1.3-dev

| 组件 | 当前实现 | 部署状态 |
|---|---|---|
| NAS 中继 | TCP 49157，TLS 1.3 双向认证，叶证书 pin，单设备互斥 | 线上使用静态 v2 策略，按客户端分配设备 |
| 独立签发服务 | 示例 TCP 49158，配对、审批、签发、领取、续期、吊销 | [本地 Docker 两轮通过](docs/acceptance/P0-1C.md)，未上线 |
| SukiSU ARM64 | WebUI 注册、本机生成私钥、自动连接和续期、可随时停止 | 旧证书截图和 Home 通过，原连接释放后自动重连通过，新登记和续期待真机验证 |
| AI 端 | Python SDK、stdio MCP、Skill，独立身份与自动恢复 | 本地模拟通过 |

### 1. 管理员初始化服务

准备服务器证书、客户端根 CA 公钥和独立中间签发证书。根私钥只留在离线环境。按[证书管理与 Docker 部署](docs/enrollment.md)启动两个容器，分别为手机、Codex、DSH 和脚本生成独立配对包。不要向 AI 对话粘贴配对包或私钥。

### 2. 手机和 AI 分别申请一次

手机安装本地测试模块后，在 SukiSU → AFDS → 服务器与证书，粘贴设备配对包并申请。旧版已配置手机先看[迁移注意事项](docs/enrollment.md#迁移与回滚)。AI 端示例在仓库根目录运行，首次生成密钥需 OpenSSL CLI。

```powershell
$env:PYTHONPATH = (Resolve-Path sdk/python).Path
$profileDir = Join-Path $env:LOCALAPPDATA 'AFDS/clients/admin-codex'
python -m afds_sdk enroll --identity admin-codex --profile $profileDir
```

管理员比对各端 CSR 指纹后各批准一次。手机页面和 AI 命令会轮询并安装证书。日常使用无需再传配对包。

### 3. 让 AI 自动操作

```powershell
$env:AFDS_MCP_CONFIG = Join-Path $profileDir 'mcp.json'
python -m afds_sdk.mcp
```

这是 stdio 服务，通常由 AI 客户端启动。可直接复制[创建 MCP 指令](skills/README.md#创建-mcp)和[创建 Skill 指令](skills/README.md#创建-skill)，或使用[现成技能](skills/afds/SKILL.md)。各客户端使用自己的配置。认证后，用户交代任务即可，默认由手机自动批准会话。AI 读取画面、执行一个动作、验证效果并继续，不在中途要求批准 AFDS 会话或回复重试。

MCP 自动处理暂时离线和会话到期。恢复后先观察新截图，不重复发送结果未知的输入。显式停止、撤销、隐私限制和已关闭的自动选项始终有效。MCP 负责会话管理，具体任务由接入的 AI 执行。直接使用[底层 SDK](sdk/python/README.md)时由脚本管理会话。

## 真实会话如何工作

1. AI 调用 `afds_real_session_start(device_id="phone-main")`
2. 手机收到请求后**默认自动批准**，立即生效（不再要求逐次点击）
3. AI 只能在该会话里请求 `snapshot`、`stream`、点击/滑动/按键/文本/打开应用
4. 你可以随时在页面点“停止本次真实控制会话”，或点“立即停止”终止整个服务；之后不自动重连
5. 1.1.x 默认全部可用；只有显式配置某个自动字段为 `false` 才回到逐次手动批准

真实权限有独立的 scope：`capture.snapshot`（单张截图）、`capture.stream`（有界 PNG 帧流）、`ui.action`（点击、滑动、返回/主页/回车、文本输入、打开应用）。`capture.stream` 是受控的 PNG 帧流，不是 H264 视频，也没有音频。

## 隐私与安全

- **页面内开关：** 应用黑名单、截图隐私名单、文本输入开关都在手机 WebUI 的“隐私配置”里手工修改，立即生效。
- **不落盘：** NAS/手机不将真实屏幕内容写入日志或磁盘；媒体只在经过 mTLS 的当前会话内存中传输。AI 客户端的对话/上下文由你使用的客户端负责，不要将敏感内容提交到不受信任的模型。
- **不暴露密钥：** 仓库只含示例占位符和**公开的发布验签公钥**，不含真实服务器地址、私钥、证书、部署配置或 QQ 内容。真实签名私钥在本机受限目录，不在仓库。
- **最小权限：** 应用黑名单仅拦截 `launch`，不能阻止已在前台应用的截图/点击；文本输入不是密码框识别；root/ADB 能绕过手机策略。
- **停止方式：** 页面红色“立即停止”或 `afds-agent halt`；停止本次会话会同时断开手机网络连接。

详见 [SECURITY.md](SECURITY.md)、[手机配置](docs/phone-network.md) 和 [P1-F 验收](docs/acceptance/P1-F.md)。

## 常见状态

| 状态 | 含义 |
|---|---|
| `net-online` | NAS 已连接 |
| `net-pending:<id>:r` | 真实请求正在处理，关闭自动批准时需本人批准 |
| `net-active:<id>:r` | 真实会话进行中 |
| `net-reconnecting:*` | 按配置重试连接（不恢复旧会话） |
| `net-stopped` | 已主动断开，不会自动重连 |

## 已知问题与稳定性提示（2026-12-29 连续操作测试）

以下只记录系统层问题，不记录测试内容/题目。完整接手排查范围见 [Codex 交接文档](docs/handoff-codex.md)。

- **开发版身份隔离**　DSH、Codex、本地脚本分别使用独立证书和配置。参见[迁移与回滚](docs/mcp.md#独立身份迁移)。旧环境不会自动迁移。
- **自动恢复**　MCP 遇到短暂离线会退避重试。明确停止后结束自动恢复。手机的会话停止按钮同时断开网络，需主动重新连接。
- **重启和切网后的在线状态有延迟。** 首次解锁前通过 Wi-Fi 自动上线约 39 秒。关闭 Wi-Fi 后切到纯 5G 用时 64.2 秒，重新开启 Wi-Fi 后切回用时 94.2 秒。均为单次观察值，见[回归记录](docs/acceptance/P0-reconnect.md)。
- **并发规则**　每个身份一条控制连接。不同身份可同时在线，同一手机仅有一个待批准或活动会话，争用返回 device_busy。
- **120 秒硬期限**　下一次工具调用时需要换会话会先截图，返回 reassess。原动作不重放。直连分类、IPv4 选项与 LAN 切换见[手机配置](docs/phone-network.md#直连排障)。
- **动作 `ok: true` 不等于界面已响应：** 它只表示命令已交给系统输入层；被最近任务/弹窗遮挡时点击可能无效。每次动作后必须重新 `afds_snapshot` 确认，不能只看返回值。
- **系统最近任务/焦点抢占：** 测试中一次新会话后出现最近任务界面拦截点击；按 `back` 后原页面和选择仍在。具体触发源尚未确认。出现遮挡时先返回、重新截图再做一个动作。
- **公式小字易受预览缩放影响：** 手机原始截图为 `1200×2608`，部分客户端的图片预览会缩放（测试中显示为 `876×1904`），上标/下标/正负号需要放大或分段核对。不要根据模糊预览盲点。

## 下载、许可与文档

- **正式发布包**：`dist/release/AFDS-1.1.2/`。历史版本 1.0.0–1.1.1 的许可证文本有误；本地产物不入 Git，由 `tools/release.py` 生成，含 SHA-256 与 Ed25519 签名。
- **许可证**：[MIT + NO CLAUDE License (MITNC-1.0)](LICENSE)，SPDX 自定义标识 `LicenseRef-MITNC-1.0`，上游 [the-shop/mitnc](https://github.com/the-shop/mitnc) commit `5230ebdd`。它是 MIT 风格宽松条款，**只排除 Anthropic, PBC 及其关联方、代其行事者和其爬虫/训练/评估等自动化系统**；其他个人或公司可商用。因针对特定主体的限制，属于 source-available，不是 OSI 开源或 FSF 自由软件；不是 Non-Commercial。第三方依赖仍按各自上游许可证。
- **第三方依赖声明**：发布包内 `THIRD_PARTY_NOTICES.md`、`licenses/`、`sbom.cdx.json`
- **MCP**：[docs/mcp.md](docs/mcp.md)
- **协议**：[docs/protocol-v1.md](docs/protocol-v1.md)
- **AI Skill**：[skills/afds/SKILL.md](skills/afds/SKILL.md) 与 [技能提示词](skills/README.md)
- **开发与验证**：[docs/development.md](docs/development.md)
- **版本记录**：[CHANGELOG.md](CHANGELOG.md)
- **Codex 接手文档（代理直连问题与稳定性问题）**：[docs/handoff-codex.md](docs/handoff-codex.md)
- **验收记录**：[P1-D](docs/acceptance/P1-D.md)、[P1-E1](docs/acceptance/P1-E1.md)、[P1-E2a](docs/acceptance/P1-E2a.md)、[P1-E2b](docs/acceptance/P1-E2b.md)、[P1-E2c](docs/acceptance/P1-E2c.md)、[P1-F](docs/acceptance/P1-F.md)、[P1-G](docs/acceptance/P1-G.md)

---

**首次登记一次，认证后自动执行，手机端随时停止。**
