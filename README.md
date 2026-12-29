# AFDS · 让你授权的 AI 安全地看屏幕、动手机

**Autopilot Flight Director System** 是一套“手机远程助手”：

- 手机通过私有 CA/mTLS 主动连接你自己的 NAS，不开放手机监听端口。
- 经过你本人在手机上逐次批准后，AI 可以截屏、取一段有界帧流、点按、滑动、返回/主页、输入文本、打开指定应用。
- NAS 只做加密转发，不解码、不记录屏幕内容；AI 通过 Python SDK 或 MCP 使用这些能力。
- **1.1.0 起默认全部功能自动批准，只保留你的手动停止权。** `auto_approve_synthetic` 与 `auto_approve_real` 缺省均为 `true`：手机在线时，任何持有有效管理员客户端证书的请求都可直接开启真实截图/帧流/输入会话，无需逐次点击批准；点击页面停止按钮、断开或 `halt` 立即终止，且不会自动恢复。如显式把对应字段设为 `false` 可恢复手动批准。

![AFDS 工作方式](docs/images/overview.svg)

> 当前最新发布：**1.1.2 许可证纠错版**（MIT + NO CLAUDE）；Android `1.1.2` / versionCode 12，NAS `afds-nas:1.1.2`。功能与 1.1.0/1.1.1 相同：默认全部功能自动批准，只保留手动停止权。详见 [CHANGELOG](CHANGELOG.md) 和 [P1-G 发布记录](docs/acceptance/P1-G.md)。

## 你能用它做什么

- 让 AI 打开手机上的 QQ、设置等应用，按你的目标读屏、点按、滚动、搜索、填写非敏感文本。
- 通过 MCP 把手机操作能力提供给支持 MCP 的通用 AI 客户端；AI 每一步都只能使用你已批准的当前会话。
- 在 WebUI 中设置：
  - **应用黑名单**：禁止真实 `launch` 打开指定包名
  - **截图隐私名单**：某应用在前台时拒绝 snapshot / stream
  - **是否允许真实文本输入**

## 你需要准备的

1. 一台已 Root、支持 KernelSU / 同类模块管理器 WebUI 的 Android 手机
2. 一台运行 Docker 的 NAS / Linux 主机（示例部署在 Unraid）
3. 私有 CA、NAS 服务器证书、手机客户端证书和 AI 客户端证书
4. 一个支持 MCP 的 AI 客户端（或者直接使用 Python SDK）

> 证书、私钥和真实服务器地址是**每套部署私有**的，不在 GitHub 仓库里。仓库里的 `afds.example.com`、`/path/to/...` 都是占位符。

## 快速开始

### 1. 启动 NAS

从签名发布包中取出 `AFDS-1.1.2-nas-image.tar.gz`，导入后启动（按你的路径替换挂载目录）：

```bash
gzip -dc AFDS-1.1.2-nas-image.tar.gz | docker load
docker run -d --name afds-nas --restart unless-stopped \
  --user 65532:65532 --read-only --cap-drop ALL --security-opt no-new-privileges:true \
  --tmpfs /tmp:rw,noexec,nosuid,nodev,size=16m,mode=1777 \
  --memory 128m --cpus 0.5 --pids-limit 64 \
  -v /your/afds/config:/etc/afds:ro \
  -v /your/afds/logs:/var/log/afds \
  -p 49157:49157 afds-nas:1.1.2
```

`config` 目录需要放 NAS 的服务证书、私钥和身份策略。配置字段与最小示例见 [NAS 文档](docs/nas.md)。

### 2. 安装手机模块

1. 在模块管理器里安装 `AFDS-1.1.2-arm64.zip`，重启手机。
2. 把手机证书（CA、客户端证书、私钥）和 `config.json` 放入手机 `/data/adb/afds/network/`，保持 `root:root`，目录 `0700`、文件 `0600`。
3. 打开模块 WebUI，可在页面里查看连接状态、批准真实请求、设置应用黑名单和隐私配置。

最小配置示例（所有地址/证书都是占位符）：

```json
{
  "schema_version": 1,
  "identity": "phone-main",
  "host": "afds.example.com",
  "port": 49157,
  "server_name": "afds.example.com",
  "server_ca": "server-ca.pem",
  "client_certificate": "device-chain.pem",
  "client_private_key": "device-key.pem",
  "auto_connect": true,
  "auto_approve_synthetic": true,
  "auto_approve_real": true,
  "heartbeat_interval_ms": 15000,
  "blocked_packages": [],
  "privacy": { "private_packages": [], "allow_text_input": true },
  "reconnect": { "enabled": true, "initial_delay_ms": 1000, "max_delay_ms": 30000, "max_attempts": 0 }
}
```

完整字段（心跳、退避、自动合成批准、`blocked_packages`、`privacy`）见 [手机网络配置](docs/phone-network.md)。

### 3. 让通用 AI 使用手机（MCP）

复制 [MCP 配置示例](deploy/mcp-config.example.json) 到本机受限文件（不要提交到 GitHub），填好你的服务器地址和证书路径，然后：

```bash
AFDS_MCP_CONFIG=/your/mcp-config.json \
PYTHONPATH=sdk/python \
python -m afds_sdk.mcp
```

支持 MCP 的客户端会看到：`afds_device_status`、`afds_real_session_start/end`、`afds_snapshot`、`afds_stream`、`afds_act`。**1.1.x 默认自动批准真实会话，无需在手机确认；仅保留你的手动停止权。**

不知道怎么让 AI 用？把 [AFDS Skill](skills/afds/SKILL.md) 放进 AI 的技能目录，或把 [创建技能提示词](skills/README.md) 交给它。

### 4. 用 Python SDK

```python
from afds_sdk import NasClient

client = NasClient("afds.example.com", 49157,
                   cafile="server-ca.pem", certfile="admin.crt", keyfile="admin.key")
with client:
    pending = client.request_real_session("phone-main")
    session = pending.wait(timeout=50)       # 现在去手机 WebUI 点击批准
    with client.open_real_media(session) as remote:
        image = remote.snapshot()            # 当前屏幕 PNG
        remote.tap(600, 1300)                # 按屏幕像素坐标点击
        frames = remote.stream(frames=3, interval_ms=300)
    client.stop_session(session)
```

SDK 详细说明见 [Python SDK README](sdk/python/README.md)。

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
- **停止方式：** 页面红色“立即停止”或 `afds-agent halt`；也可以仅停止当前会话。

详见 [SECURITY.md](SECURITY.md)、[手机配置](docs/phone-network.md) 和 [P1-F 验收](docs/acceptance/P1-F.md)。

## 常见状态

| 状态 | 含义 |
|---|---|
| `net-online` | NAS 已连接 |
| `net-pending:<id>:r` | 有真实请求等待本人在手机上批准 |
| `net-active:<id>:r` | 真实会话进行中 |
| `net-reconnecting:*` | 按配置重试连接（不恢复旧会话） |
| `net-stopped` | 已主动断开，不会自动重连 |

## 已知问题与稳定性提示（2026-12-29 连续操作测试）

以下只记录系统层问题，不记录测试内容/题目。完整接手排查范围见 [Codex 交接文档](docs/handoff-codex.md)。

- **多客户端认证隔离（待修复，所有者要求）：** 当前 DSH、Codex、临时脚本共用 `admin-laptop` 一套客户端身份/证书，一个身份只允许一条 control 连接，因此并发会出现 `identity_already_connected`。要求改为每个用户/客户端独立证书身份、独立 pin/撤销；不能继续共享认证。修复验收见交接文档 1A。
- **全自动、不要人工授权/重试（待修复，所有者要求）：** 手机端已默认自动批准所有 scope，但当前会话 120 秒硬到期、重连初期暂不可用、动作结果不确定时，AI 仍会停下要求“重试/确认”。要求全流程自动恢复并自动新建已批准的会话，不需要用户逐次授权或回复“重试”；**只保留所有者的手动停止权**。自动恢复前先截图，不自动重放结果不确定的点击/提交/删除。修复验收见交接文档 1B。
- **必须经由代理/特定网络路径才能连上 NAS（未解决，优先）：** 2026-12-29 测试中，手机关闭代理直连时显示“NAS 连接中断”；同一时间 Unraid 的 `afds-nas` 容器 `healthy`、`RestartCount=0`，代理网络下对公网入口的 TLS 1.3 握手成功。根因尚未确认，可能是手机所在直连网络的 DNS/路由、ISP 端口可达性、NAT 回环或 IPv6 问题，不是已证实的 TLS/证书错误。不要靠关闭证书校验绕过。
- **同一客户端证书只允许一条控制连接（临时限制，见上方待修复项）：** `admin-laptop` 同时被 DSH 与 Codex 的 AFDS MCP 使用时会出现 `identity_already_connected`。修复前临时只保留一个 AFDS MCP 客户端，或为不同客户端配置独立证书。重连初期还可能出现短暂的 `ConnectionClosed: not connected`、`online: false / capabilities: []`，应等待 `afds_device_status` 恢复 online 后再 start。
- **真实会话硬 TTL 约 120 秒（当前限制，待自动续接修复）：** 服务端不会因持续操作而延长；到期后 WebSocket 关闭，SDK 可能表现为 `ConnectionClosed: peer sent WebSocket close`。2026-12-29 服务端日志显示两会话从 `session_approved` 到 `session_stopped` 各恰好 120 秒。当前会话不续期；修复目标是自动新建已批准的新会话且不询问用户，但不要自动重放结果不确定的点击/提交/删除，恢复后先重新截图确认。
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

**一句话：** 手机留在你手里，批准权也在你手里；AFDS 只是把你主动授予的一次能力，通过你拥有的 NAS 安全地交给 AI 使用。
