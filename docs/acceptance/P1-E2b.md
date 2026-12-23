# P1-E2b 真实机采集与受限控制自验记录 · 2026-12-23

**结论：LOCAL + REAL-PHONE / OWNER-APPROVED SELF-TEST PASS（实现方自验完成，待所有者最终确认）。** 所有者确认进入 E2b、授权自动测试并在手机可用后，已把支持真实 scope 的 NAS 镜像部署到 Unraid、把 Android versionCode 8 安装到手机，通过 AFDS 已认证媒体接口完成真实截图、打开 QQ、进入“我的空间 → 说说”读取最新说说、黑名单阻止 `launch` 和手动停止会话/服务。**没有用 ADB 代替远端接口去打开或操作 QQ；ADB 仅用于安装、本地 owner 批准/停止命令、权限检查及管理页测试。** 完整 QQ 文本/图片没有写入仓库、文档、日志或第三方；本地临时截图在查看后删除。

## 交付物、部署与最终状态

- 手机模块 `0.5.0-dev` versionCode 8；最终 ZIP `dist/AFDS-0.5.0-dev-arm64.zip`，1,494,967 字节，SHA-256 `0ef1f3a04c998eeb75cf98ab11d79dfcd66f20d65ffd2cf38a2d4eb769966d5d`；`bin/afds-agent` 3,946,728 字节，SHA-256 `d3f9d5a67aea67e49e498f9a20789f28acf7faa848cddc7f0114929f14e37b8a`；`webroot/app.js` SHA-256 `d44706a0db598757311be20a300595ba40f469ae0ccc6d67be0ea3006aa8b69b`；`webroot/index.html` `726bee45…b86405`；`webroot/style.css` `87826f62…ed2fbc`。安装前逐文件校验模块待安装目录与 ZIP 一致（9 个运行时文件）；真机最终模块三处摘要（agent/app/module.prop）与 ZIP 一致。
- 手机私有配置仍为 `/data/adb/afds/network/config.json`（root:root 0600，目录 0700，496 字节）：原有 host/port/SNI/证书路径、`auto_connect=true`、`auto_approve_synthetic=true`、心跳/退避值保留；新增 `blocked_packages: []`（黑名单默认空）。**真实 scope 永不自动批准**：即使 `auto_approve_synthetic=true`，每次真实请求仍先进入 `net-pending:<auth>:r`，只有逐次本地 owner 决定后才 `net-active:<sid>:r`。
- NAS 容器已从 `afds-nas:0.4.0-dev-reproducible` 切换到 `afds-nas:0.5.0-dev-e2b-local`（镜像 ID `sha256:8943301823789c85d5bcecd1961ff66e81260fb3154cd71aee7978555881bd02`），容器 ID `7c314ea3…`，健康状态 healthy；`afds-nas` 二进制 SHA-256 `94239cb915628dc32ddfb5775d150abafd0c1bfc05bc8f7c297352874c2b8eac`。容器保留原只读根、UID/GID 65532、cap-drop ALL、no-new-privileges、128 MiB/0.5 CPU/64 PID、`/tmp` tmpfs、日志/配置挂载、原绑定地址和端口、restart unless-stopped、健康检查和日志驱动 none。旧 0.4.0-dev 镜像保留用于回滚；新镜像的 OCI label 仍是旧 P1-D 文案，仅元数据未更新。
- 测试材料清理：手机安装暂存 ZIP 目录和 Unraid `/tmp` 传输归档已删除；本地 `%LOCALAPPDATA%\AFDS\e2b` 临时驱动和全部临时截图已删除。测试结束已从管理员页面/CLI 清空测试黑名单、返回桌面，并执行 `afds-agent halt`：手机 **无 afds-agent 进程、`stopped`/`net-stopped`**，NAS 最终看到 `phone-main online=false`。下次启动服务/开机才会重新连接。

## 实现范围（已部署自验 vs 未实现）

- 协议/服务端：新增 `capture.snapshot`、`ui.action` 能力与 scope；`session.request` 要求目标设备实际声明所请求 scope。NAS 仍只转发已批准会话的二进制媒体，不解码命令；TLS 1.3 mTLS/叶子 pin/会话/限流沿用 P1-D。`capture.stream` 未实现。
- 手机 `network.rs`：真实 scope 需本人逐次确认（pending/active/stopping 用 `:r` 提示）；真实媒体使用 JSON 命令 `snapshot`、`tap`、`swipe`、`key`(back/home)、`launch`。`snapshot` 仅 `capture.snapshot`，用 `/system/bin/screencap -p`，PNG 最高 16 MiB，经 0600 内存中 Base64 分块；`tap/swipe` 坐标 0..20000、时长 1..5000；`launch` 仅 `ui.action`，调用 `/system/bin/monkey` 打开手机上任意合法包名，**除非在 `blocked_packages` 黑名单内**。不提供文本输入、shell、任意路径、长按/多指、应用数据访问或视频流。
- **黑名单页面：** AFDS WebUI 新增“应用黑名单”文本区、刷新/保存按钮；逐行输入包名、最多 64 个、前端格式校验/去重。页面通过 root-only CLI `blocklist-get` / `blocklist-set <base64 JSON>` 读取/原子重写 root-owned `0600` 配置并保留其它字段；手机重读校验并对**当前活动真实会话的下一次 launch** 立即生效。黑名单是拒绝列表，不是隔离/白名单，也不限制对已显示应用的截图或点击。真机页面输入 `com.example.afdsuitest` 点“保存黑名单”，页面显示“已保存 1 个…”，随后 CLI 读到一致清单；测试后页面/CLI 均恢复 `[]`，配置仍 root 0600/496 字节。
- SDK `0.2.0-dev`（源码，无 pip/wheel）：新增 `request_real_session()`、`open_real_media()`、`RealMediaChannel`（snapshot 分块重组+PNG 校验，tap/swipe/key/launch 串行 id 响应，不自动重试）。旧 `request_session()` 仍只接受 `synthetic.relay`，E1 兼容测试仍通过。

## 真机实测证据

1. **安装与自动上线：** versionCode 8 安装后重启；锁屏/无 WebUI 时 `idle` + `net-reconnecting:4:8000` → `:5:16000` → `net-online`，随后 NAS `device_status` 返回 `phone-main online=True capabilities=('synthetic.relay','capture.snapshot','ui.action')`。SELinux Enforcing。
2. **每次真实会话都经过 owner 逐次批准：** 通过 SDK 发起 `request_real_session`，真机先显示 `net-pending:<32hex>:r`；测试驱动读取该 auth，再用手机本地 root owner CLI `net-allow-<auth>` 发出接受（不是客户端或服务端自动批准）。SDK `pending.wait` 收到 `session.approved`，scopes 为 `('capture.snapshot','ui.action')`；手机进入 `net-active:<64hex>:r`。后续多步每次新请求同样需批准。Node/UI mock 已覆盖真实请求的二次确认/警告；真机自动测试使用等价本地 CLI 决策，没有让用户接管逐次点击。
3. **真实截图：** 批准会话内 `RealMediaChannel.snapshot` 从手机取回合法 PNG（1200×2608）：首页截图 2,243,851 字节；多次后续截图 1,378,634 / 1,147,071 / 1,320,052 / 533,759 字节，PNG 签名/分块字节校验通过，由所有者本地查看。没有把任何图像写入仓库或保留在临时盘。
4. **经远端接口打开 QQ 与导航：** 仅用 `ui.action` 的 `launch("com.tencent.mobileqq")` 打开 QQ（截图显示 QQ 消息页）；仅用远端 `tap(1060,2500)` 点底部“动态”，截图显示“动态”页；`tap(500,562)` 点“空间动态”，截图显示 QQ 空间（我的空间头像/说说/日志/相册等与信息流）；`tap(122,735)` 点“说说”，截图显示个人说说列表。**ADB 未用于这些 QQ 点击/打开；ADB 只用于本地 owner 决定、截图后查看、管理员页测试与安装/清理。**
5. **最新说说：** “说说”页首条为当前账号本人发布，时间 **今天 07:40**，为一条带配图的说说；页面可见浏览 44、4 人点赞及评论。**具体正文、配图和互动者内容只在本次对话告知所有者，不写入仓库、日志或第三方。** 另见“动态”信息流首条为好友当日 13:11 的图文动态；未点击“5条新消息”。
6. **黑名单真机生效：** 页面保存 `com.example.afdsuitest` 后 CLI 一致；通过另一已批准真实会话把 `com.tencent.mobileqq` 写入黑名单，SDK `launch("com.tencent.mobileqq")` 收到 `ServerError: server rejected request: device:forbidden`，手机仍保持真实会话在线，未启动 QQ；随后清空黑名单并确认 `blocklist-get=[]`。
7. **手动停止：** 一次真实活动会话中，用手机本地 owner CLI `net-stop-session` 返回 `accepted`；手机回到 `net-online`，客户端控制通道收到 `session.stopped reason=stop_requested`。其余每步测试结束由客户端发 `stop_session`，手机均回到 `net-online`。最后本地 `halt` 成功，手机停止/离线且未自动重连；NAS 最终 `phone-main online=false`。此前 P1-E2a 已真机验证红色按钮/模块操作按钮的 `halt` 路径；本次未再次点击红按钮。
- 全程真正敏感内容只经 mTLS 会话返回客户端内存并写入所有者本机临时 PNG 供查看，查看后删除；NAS/手机没有媒体落盘或日志，仓库没有 QQ 文本/图片/个人 host/密钥。

## 自动化与离线回归

- 固定 Linux Rust 1.97.1：`cargo test -p afds-agent --features network --frozen` → **7 单元 + 7 真实进程集成测试通过**（约 45.8 s）。集成覆盖真实 scope 不自动批准、本地 owner deny/allow、真实媒体命令 scope 检查、黑名单热生效、黑名单 CLI base64/包名校验/去重/0600 原子持久化/字段保留、旧合成/心跳/超时/重连不回归。
- `cargo test -p afds-protocol -p afds-nas --frozen`：协议 10、NAS 及集成回归均通过；`python tools/module.py` 通过（Android `network` Clippy -Dwarnings、release、旧 musl 无网络模拟、Node WebUI/pad/network UI、既有控制/生命周期模拟）；`python tools/verify.py` 通过（默认 host/workspace、Python **22** 项、probe 等）；`cargo-audit 0.23.0` 退出 0（1689 公告/120 依赖、零告警），`Cargo.lock` SHA-256 `e36ad3a9…5a337b`。新直接依赖 base64 0.23.1 是既有锁定版本。
- 真机页面额外验证了 WebView→KSU root CLI→配置写入的完整链路（页面显示从 0 加载、保存后变 1）；本地 Node 测试覆盖真实 `:r` 提示、两步确认、旧轮询丢弃、黑名单编码/去重/非法输入。**真实 scope 的 WebUI 红按钮逐次确认路径未在真机自动测试中点击（由本地 CLI 走同一 owner 决策语义）；其 UI 仅 Node mock 覆盖。**

## 残余/明确未覆盖

- `capture.stream`、音频、文本输入、长按/多指、任意 shell/路径、应用数据枚举或文件读取未实现；`ui.action` 可按固定屏幕坐标操作任何前台页面，`launch` 黑名单不是应用隔离。真实截图/操作可能含敏感内容，批准会话应视为对当前屏幕的完全可见/可操作授权。
- 没有测试多设备/多客户端并发、慢网/高延迟、长时间重连、恶意客户端 DoS 或公网 P1-F/G 加固；所有者自行配置的公网入口不属于该安全验收。NAS 两段 TLS 在内存中可见明文媒体（D03）。
- 黑名单只拦截 `launch`，不拦截已在前台的应用，也不能防御拥有 root/本地 ADB 的主体；owner CLI 本身是 root 信任边界。页面 OCI label/顶部文案仍有旧 P1 阶段标记，仅为显示/元数据遗留，不影响本次功能/授权边界。
- 未对真实视频/流式截图、不同 Android/ABI、解除安装清理身份/配置做新验证；卸载保留 `/data/adb/afds/network`，退役需手动删除。
- 此记录为实现方自验，所有者仍可提出修改/最终确认；在确认前不宣称 P1-F/G 或 E2b 以外能力已验收。
