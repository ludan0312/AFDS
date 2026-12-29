# AFDS 交接文档 → Codex：修复“必须开代理才连得上”及稳定性问题

日期：2026-12-29。用户已将后续修复工作交给 Codex。**首要目标：让手机无需开启代理也能稳定连上 NAS。** 本文件只覆盖系统层问题，不包含任何考试/题目内容。

## 0. 当前仓库与运行状态

- 仓库：<https://github.com/ludan0312/AFDS>；`main` / tag `v1.1.2` 对应提交 `31952c6`（许可证纠错版，功能同 1.1.0/1.1.1）。
- 许可证：**MIT + NO CLAUDE License (MITNC-1.0)**，`LicenseRef-MITNC-1.0`，逐字取自 <https://github.com/the-shop/mitnc> commit `5230ebdd3ca877695d18482a0c079fd1074df595`，仅版权行替换为 `Copyright (c) 2026 ludan0312`。**不得再写成 Non-Commercial，也不得擅自改版权主体或加商业限制。**
- 运行中：Unraid 容器 `afds-nas` 为 `afds-nas:1.1.0`，2026-12-29 09:42 实测 `running/healthy/restarts=0`；手机模块 `1.1.0` / versionCode 11；SDK/MCP 源码 `1.1.2`。NAS 容器和手机均未替换为 1.1.2 构建（1.1.2 只重新打包并纠错）。
- 私密材料只在仓库外：本机 `%LOCALAPPDATA%\AFDS\deployment.json`、`%LOCALAPPDATA%\AFDS\pki\afds-p1e2-20261223\`（真实公网域名/IP、CA、客户端证书/私钥）及手机 `/data/adb/afds/network/`。**不得把它们写入仓库、日志或回复。** Unraid SSH 凭据由所有者提供/在原会话环境中，不在仓库；不要把密码写进本文或代码。
- 工作区提醒：接手时 `skills/afds/SKILL.md` 已有一份未提交修改（来自 Codex 更新）。不要回滚或覆盖它；提交前先 `git status`/`git diff` 确认。本次 README/交接文档提交不包含该文件。

## 1. P0：手机只有开着代理才能连上 NAS（未解决）

### 已观察现象

- 2026-12-29 早上手机显示 **“NAS 连接中断”**。当时手机没开代理。
- 同一时刻 Unraid 的 `afds-nas` 正常：`Up 5 days (healthy)`、`RestartCount=0`、`Restarting=false`；不是容器崩溃/重启。
- 从电脑（当时 FlClash 开启）对公网入口做 TLS 1.3 mTLS 握手成功；公网 DNS 经 DoH 查询为真实地址，而本机系统 DNS 被代理映射到 fake-IP（`198.18.x.x`）。所以电脑的 TLS 成功**不能**证明手机直连可用。
- NAS 日志 `status-2026-12-29.log`：早间只有管理 MCP 连接事件，手机没有成功连接；开启代理后手机上线，从本机时间约 **09:10:38** 起出现正常的 `session_pending → session_approved` 等事件。
- 关闭代理时手机上的具体错误仅见 WebUI “NAS 连接中断”（`net-error`/`net-reconnecting`/`net-*` 状态未抓取）；手机没有连接电脑 ADB，无法直接抓手机侧 TLS 错误。

### 目前只确认的事实 / 未确认的根因

已确认：

- NAS 容器存活、健康、无重启，端口接受公网 mTLS TLS1.3 连接（至少在代理出口路径上成功）。
- AFDS 网络代码是**直接 TCP/TLS 出站**（rustls，无环境变量代理支持）；手机开代理能连，多半是代理的 TUN/VPN 把流量带到了可达路由，而不是 AFDS 主动用了代理。
- 不涉及自动批准/证书变更：此阶段没有改手机网络配置、证书或容器。

根因未确认，可能是：

1. 手机直连的 Wi‑Fi/移动网络到公网入口的非标准端口（`49157`）被阻断/不可达，或该网络到家庭宽带的 NAT 回环/回访失败；
2. DNS 差异：IPv6 AAAA 优先但端口转发/服务器仅 IPv4，或 CNAME/TTL/缓存不一致；
3. Docker 只把 `49157` 发布到 Unraid 的一个 LAN 地址（当前 `192.168.31.177:49157`），路由器端口转发/防火墙只对部分来源生效；
4. 手机所连 Wi‑Fi 的 AP 隔离、代理关闭时的路由策略等。

**不要先假定是 AFDS 的 TLS/证书 bug，更不要通过关闭证书验证、允许 TLS1.2、无 SNI 或不校验证书来“修复”。**

### 建议的诊断顺序（先在无代理路径复现，再改代码）

1. **保留安全配置**，手机端分别测试：
   - 关闭代理 + 当前 Wi‑Fi；
   - 关闭代理 + 移动数据（关 Wi‑Fi）；
   - 开代理（对照，已知可连）。
2. 在手机直连网络上检查：
   - 公网域名解析的 A/AAAA（`nslookup`/`ping`/浏览器 DNS，注意手机是否有私有 DNS/VPN）；
   - 到端点 `49157` 的 TCP 可达性（若不能直接抓手机，可在同网络另一台设备或用手机终端工具；不要改路由器前先记录当前配置）。
3. 从**真正不使用代理的外部网络**（例如另一条宽带/手机热点）测试同一个公网入口的 TLS + mTLS；对比 `docker ps`/`ss`/NAS status 日志是否出现 `control_connected`。
4. 在 Unraid 上检查/记录：
   - `docker port afds-nas` / `docker inspect` 的端口绑定；
   - 路由器端口转发目标、协议、来源限制、NAT loopback 设置；
   - `nsenter -t <容器pid> -n ss -tnp '( sport = :49157 )'` 与 `/mnt/user/appdata/AFDS/logs/status-YYYY-MM-DD.log`，区分手机设备连接与管理客户端的连接；
   - 容器内外网卡/IPv6 配置；不要修改正在运行容器前先备份 metadata。
5. 给 AFDS 手机端补可诊断错误分类（DNS 解析失败 / TCP 超时 / TLS 证书 / hostname / 服务器拒绝 / 鉴权）并在 WebUI 显示简短可操作状态；现有 `net-error`/`net-reconnecting` 太模糊。不要记录真实地址/密钥到仓库。
6. 根据根因选择修复：
   - 若路由器回环/NAT：修路由器端口转发/回环，或给 AFDS 配置**本地 LAN 备用 endpoint**（仍用同一 mTLS 证书与 `server_name` 验证，和公网 endpoint 均可配置）；
   - 若 ISP/公网端口不可达：考虑 Tailscale/WireGuard 等私有隧道或换端口/ISP 允许的入口；不要把服务暴露成无认证 HTTP；
   - 若 IPv6/DNS：客户端/配置明确可控的 IPv4 或修复 DNS/AAAA；主机名验证仍必须匹配证书 SAN；
   - 不建议在 AFDS 中实现 HTTP 代理支持来依赖代理才能用；目标是直连可达/稳定回退。

### 验收标准（修复后）

- 手机关闭所有代理、在目标 Wi‑Fi 与移动数据上均可自动连接到已部署 NAS（`net-online`，NAS `device_status` 手机 `online=true` 且能力为 `synthetic.relay,capture.snapshot,capture.stream,ui.action`）。
- 重启手机后锁屏/无 WebUI 也能自动连接（SELinux Enforcing、服务启动）。
- 若同时支持 LAN 备用 endpoint：公网失败时能明确切换/告警，但绝不降级证书验证；不要循环刷日志/耗尽电量。
- 更新 README/手机配置文档，解释网络要求和排障步骤；记录哪些问题由网络/路由器解决、哪些是 AFDS 代码修复。

## 2. 稳定性/易用性问题（2026-12-29 连续操作测试；P1）

测试为用户在 DSH（AFDS 手机助手预设 + MCP）连续操作手机 20 题；此处只记系统行为，不记录题目答案。

### 2.1 `identity_already_connected` / `ConnectionClosed: not connected`

- 初始连接报 `identity_already_connected`：同一 `admin-laptop` 证书只允许一条 NAS 控制连接。2026-12-29 检测到 DSH 与 Codex 各有一个 `afds_sdk.mcp` 子进程（或重启时的旧连接未释放）可触发。现在 DSH MCP 仅一个子进程；如 Codex/DSH 同时使用，必须只保留一个或改用独立客户端证书。
- 服务恢复初期 `online:false, capabilities:[]`、随后 MCP 工具报 `ConnectionClosed: not connected`：手机/管理连接尚未就绪期间调用工具的正常表现。**agent 应先 `afds_device_status` 等待恢复，不应立即 start 或循环重试。**
- 检查 Codex 使用的 SDK/MCP 是否为最新 `1.1.2`（`sdk/python/afds_sdk/__init__.py`、`mcp.SERVER_VERSION`）；旧进程需重启以加载。`McpServer` 在 `afds_real_session_end` 后关闭空闲 client；同一进程下一次调用会重新 connect。
- 可选的进一步改进：为 DSH/Codex 提供独立客户端证书/pin，或让 MCP 顶层支持多会话；不要在未做限流情况下让 agent 自动狂重试。

### 2.2 约两分钟出现 `ConnectionClosed: peer sent WebSocket close`

- 测试中第 14、19 题附近各出现一次；重连后确认原操作未生效（翻页/选 B 未落地）。
- **证据：** 服务端当日本机时间：
  - `09:10:38 session_approved` → `09:12:38 session_stopped`（恰好 120 秒）
  - `09:13:06 session_approved` → `09:15:06 session_stopped`（恰好 120 秒）
  - `09:15:42 session_approved` → `09:16:04 session_stopped`（22 秒，正常结束）
  与 `SessionInfo.expires_in_ms=120000` 一致，**强烈指向真实会话硬 TTL 到期**，不是容器/网络随机中断。
- 现协议：`SESSION_SECONDS=120`，`PENDING_SECONDS=45`；会话不会因活动续期，无旧会话恢复/自动重放（协议与安全记录里明确禁止）。
- 待 Codex 修复/改进：
  - SDK/MCP 在媒体 close 时能向 agent 明确返回“会话到期/已停止”（而非含糊的 peer close）；
  - UI/MCP 显示会话剩余时间；可选 server 端 TTL 可配置、显式续期/重新申请（重新授权，不复用旧 session），或让 agent 在到期前完成小块步骤；
  - 绝不自动重试可能非幂等的 tap/提交；到期后必须重新截图确认状态，再决定。

### 2.3 `ok:true` 不代表界面已响应

- 一次 `tap` 返回 `ok:true`，随后快照仍在“最近任务”界面/题号未变，点击未推进；按 `back` 后重试才成功。
- 这是命令 ack 语义：`input` 已执行，不代表目标应用处理了点击。
- 改进：MCP/SDK 结果文字可改成 “acknowledged/dispatched”并附提示“重新 snapshot 验证”；技能必须保持“截图→一个动作→截图→再决定”，不自动重试写动作。可考虑可选的后置截图/变更检测，但不能默认把 ack 当成功。

### 2.4 新会话后“最近任务”界面抢占

- 测试中一次新会话建立后，系统最近任务界面覆盖答题页；按 `back` 恢复，原页面选择保留。具体由手势导航、系统焦点、前次按键还是其他 overlay 引起尚未确认。
- 交接排查：
  - 记录每次动作前后的前台 package/Activity（`dumpsys window` / `mWindows`），确认是 Launcher/Recents/SystemUI 还是 AFDS WebUI；不要只凭截图猜；
  - 检查 agent 是否调用过 `key home`、从屏幕底边起/止的 `swipe`（手势导航区会触发 Recent apps）；避免底部/边缘手势，回退可用 `key back`；
  - MCP/技能在检测到最近任务界面时可先 `back`→重新截图确认，而不是继续盲点；不要自动重放原操作。

### 2.5 公式小字与预览分辨率

- 原始截图 `1200×2608`；DSH/模型端预览被缩为 `876×1904`，小号上标/下标/正负号难辨。原始 PNG 由 `capture.snapshot` 已返回完整分辨率；问题在预览缩放/阅读体验，不是截图尺寸。
- 改进方向：MCP/客户端保留可放大原图；可选增加 `crop`/局部放大只读工具（仍受 capture.snapshot 权限/隐私名单约束），或在 AI 技能中提示对小公式先放大/分段确认。不要用低分辨率预览猜复杂公式。

### 2.6 测试题目内容歧义

- 用户明确说明：本次只看系统问题，不讨论题目答案。测试中出现的题干双错项/公式显示歧义属于题目素材本身，不是 AFDS 的待修缺陷，不纳入本次代码任务。

## 3. 现有技术基线（Codex 需要知道）

- 客户端网络服务：`crates/afds-agent/src/network.rs`。读取 `/data/adb/afds/network/config.json`（root 0700 目录、0600 文件；host/port/server_name/server_ca/client_certificate/client_private_key/auto_connect/auto_approve_synthetic/auto_approve_real/heartbeat_interval_ms/reconnect/blocked_packages/privacy）。rustls 仅 TLS1.3、私有 CA、主机名校验，无 `unverified`/TLS1.2。重连是新建 TLS/control/hello/device.ready，不恢复旧会话。
- 服务端协议：`crates/afds-protocol/src/lib.rs`、`crates/afds-nas/src/server.rs`。`PROTOCOL_VERSION=1`，`PENDING_SECONDS=45`，`SESSION_SECONDS=120`，每身份仅一条 control；`/v1/control` JSON text，`/v1/media` opaque binary 256KiB max。设备能力：`synthetic.relay,capture.snapshot,capture.stream,ui.action`。日志在 Unraid `/mnt/user/appdata/AFDS/logs/status-YYYY-MM-DD.log`（UTC时间；如 `01:10:38Z` 对应本机 `09:10:38`）。
- 手机真实媒体指令：snapshot/tap/swipe/key(back/home/enter)/text/launch/stream_start；默认自动批准全部 scope，仅手动停止；隐私名单/黑名单仍生效。
- SDK/MCP：`sdk/python/afds_sdk/client.py`、`mcp.py`。已修复 1.1.1 的 stale untagged `unknown_session`、结束顺序（先等 stopped 再关 media）与媒体首帧等待；不要回退这些修复。MCP 工具：`afds_device_status`、`afds_real_session_start/end`、`afds_snapshot`、`afds_stream`、`afds_act`。
- 构建/发布：`python -m unittest discover -s tests -q`（当前27项）、`python tools/verify.py`、`python tools/module.py`、`docker build --tag afds-nas:<ver> .`、`python tools/release.py --version <ver> --nas-image afds-nas:<ver>`；发布签名私钥只在 `%LOCALAPPDATA%\AFDS\release\`，不在仓库。
- 许可证已在 1.1.2 纠错：**MIT + NO CLAUDE (MITNC-1.0)**，`LicenseRef-MITNC-1.0`。不得重新引入“Non-Commercial/商业禁止”文字，不改版权行，不删除第三方 notices；新版本号继续打补丁，不重写旧 tag/旧签名资产，旧 release 说明警告保留。
- `README.md` 已增加“已知问题与稳定性提示（2026-12-29）”；`skills/afds/SKILL.md` 的工作区修改（若存在）属于 Codex 自己的更新，保留并检查。

## 4. 修复交付要求

1. 先记录复现：手机无代理 + Wi‑Fi/移动数据的结果、NAS side 日志/端口绑定、路由/DNS检查结果；区分网络/路由器根因与 AFDS 可修部分，不要跳过验证硬改安全设置。
2. 实现最小、可验证的修复（如 LAN endpoint fallback、错误分类、TTL提示/续期、单进程锁等），不做无关架构重构；不放开 TLS 校验、不写死真实地址、不自动重放不安全操作。
3. 测试必须含：
   - 关闭手机代理 → 自动连接、重启锁屏自动上线、真实 snapshot 可用；
   - 无代理路径断开/恢复、Wi‑Fi/移动网络切换；
   - 两分钟会话 TTL 边界、断连后确认不重复执行；
   - DSH 与 Codex 不要同时占 `admin-laptop`；保留旧 certificate pin/identity TTL 安全测试；
   - 运行现有 Python/Rust/Node 测试、构建、license/sbom/signature 验证。
4. 更新 README/相关文档/CHANGELOG，打独立补丁版本并签名发布；不要覆盖旧签名资产或重写旧 tag/release。推送/发布前仍请遵守所有者的发布确认要求（如适用）。
5. 不提交：真实域名/IP、客户端证书/私钥、服务器私钥、代理凭据、ADB 序列号、测试截图/题目内容；仅 `%LOCALAPPDATA%`/手机私有目录使用。

## 5. 建议阅读顺序

`README.md` → `SECURITY.md` → `docs/phone-network.md` → `docs/protocol-v1.md` → `docs/mcp.md` → `sdk/python/afds_sdk/client.py`/`mcp.py` → `crates/afds-agent/src/network.rs` → `crates/afds-nas/src/server.rs` → 本文。
