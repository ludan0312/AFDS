# P1-E2b 真实机采集与受限控制：进度（未验收）

**状态：实现/离线测试草稿；未部署、未安装、未真机验收、未完成 QQ 测试。** 所有者确认进入 E2b 后要求继续自动测试；随后明确要求“到安装前停一下，我现在要用手机”。开放实现期间所有者又要求把 `launch` 从白名单改为**页面内可手动设置的黑名单**，已按新要求离线修改并通过测试。当前手机已由 `halt` 停止 AFDS（无进程、`stopped`/`net-stopped`，NAS `phone-main: offline`），不得在所有者恢复手机窗口前安装/操作。此文件不是通过记录。

## 已实现但尚未上机/上 NAS

- [afds-protocol](../protocol-v1.md) v1 增加 `capture.snapshot`、`ui.action` 能力/scope（`capture.stream` 仍未实现）；`afds-nas` 的服务端 `session.request` 从仅允许合成改为要求目标设备实际声明所请求 scope。所有其它 TLS、pin、批准、会话、限流、二进制媒体队列边界沿用 P1-D。
- 手机 `network.rs`：
  - 自动批准只匹配**精确** `[synthetic.relay]`；真实 scope 始终是等待本人操作的 pending。
  - pending/approving/active/stopping 用 `:r` 后缀提示真实敏感会话（`net-pending:<auth>:r` 等），WebUI 显示真实采集/控制警告、二次确认；`auto_approve_synthetic` 不影响真实 scope。
  - 真实会话经已批准 `/v1/media` 发二进制 JSON 命令：`snapshot`（仅 `capture.snapshot`；系统 `screencap -p`，PNG 分块 base64，16 MiB 上限）、`tap`/`swipe`/`key`(back/home)/`launch`（仅 `ui.action`；坐标/时长有限验证，`launch` 拒绝 root-owned `blocked_packages` 黑名单内的包，其它合法包名按黑名单语义允许，调用系统 `/system/bin/input`、`monkey`）。`capture.stream`、文本输入、任意 shell、任意路径、长按/多指、任意应用数据均未实现。
  - 合成 scope 仍是原样字节 echo，不解析客户端媒体为命令；混合 synthetic+真实 scope 会被手机拒绝。重连、心跳、主动停止、自动合成模式保持 E2a 语义。
- SDK `0.2.0-dev`（源码，无 pip/wheel）新增 `request_real_session()`、`open_real_media()`、`RealMediaChannel`（snapshot 分块重组+PNG 校验，tap/swipe/key/launch 串行 id 响应；不自动重试）。旧的 `request_session()` 仍只接受合成 scope，E1 API/测试保持兼容。
- 配置新增 `blocked_packages` 黑名单（默认空，最多 64 个）；AFDS WebUI 增加“应用黑名单”文本框、刷新/保存按钮，逐行输入包名，前端格式检查、`blocklist-get`/`blocklist-set <base64 JSON>` root-only CLI；手机端重读并校验配置后原子写入 root-owned `0600` `config.json`，保留其它连接字段，对同一活动真实会话的下一次 `launch` 立即生效。黑名单只阻止 `launch`，不限制已显示应用的截图/点击，不代替逐次批准。个人配置不入仓库。
- 本地 Android 构建草稿 `dist/AFDS-0.5.0-dev-arm64.zip`（versionCode 8，未安装），本地容器镜像 `afds-nas:0.5.0-dev-e2b-local`（未上传/未部署）。**Unraid 仍运行 P1-D 0.4.0-dev；手机仍运行 P1-E2a 0.5.0-dev versionCode 7，服务 stopped。**

## 离线验证已完成

- 固定 Linux Rust 1.97.1 工具链 `cargo test -p afds-agent --features network --frozen`：7 项单元 + 7 项真实进程集成测试通过。新增真实 scope 集成测试覆盖：`auto_approve_synthetic=true` 时真实 `ui.action` 仍进入 `net-pending:<id>:r` 而不自动批准；本地 owner deny/allow；批准后真实媒体命令 JSON 被手机解析并回 `ok:false,error:forbidden`（缺 capture scope 的 snapshot、当时黑名单内的 launch）；同一活动会话中通过 CLI 更新黑名单后，下一次 `launch` 立即被新名单拒绝；owner stop。另测 `blocklist-set` 非法 base64/非法包名拒绝、去重排序、`0600` 权限与其它配置字段保留、重启/新进程仍可读取持久化黑名单。
- `cargo test -p afds-protocol -p afds-nas --frozen`：协议 10、NAS 单元 4+2+2、集成 5 项均通过（既有合成/撤销/过期路径不回归）。新增 scope 的 server capability 校验通过相关回归。
- `python tools/verify.py` 退出 0：格式、默认 Clippy、workspace tests、Python 21 项、配置 probe/Android probe 通过；之后新增 SDK 真实会话参数校验一项，单独运行 Python 共 **22 项通过**。
- `python tools/module.py` 退出 0：Android `network` Clippy/构建通过，旧 musl 无网络模拟、Node WebUI/pad/network UI（含黑名单页面编码/去重/非法输入、真实 `:r` 提示）、既有控制/生命周期模拟均通过；最终草稿 ZIP 1,494,967 字节、SHA-256 `0ef1f3a04c998eeb75cf98ab11d79dfcd66f20d65ffd2cf38a2d4eb769966d5d`（versionCode 8，未安装），agent 二进制 SHA-256 `d3f9d5a67aea67e49e498f9a20789f28acf7faa848cddc7f0114929f14e37b8a`。
- `cargo-audit 0.23.0`（最终 E2b lock hash `e36ad3a9…5a337b`）退出 0，1689 公告/120 依赖；新增直接依赖 base64 0.23.1 已是 P1-D 锁定版本，无新外部版本。
- 本地构建新 NAS 镜像成功（二进制 SHA-256 `94239cb9…b8eac`），但**未上传 Unraid、未替换容器、未开新服务**。

## 待所有者恢复手机窗口后

1. 将运行中 NAS 容器替换为支持真实 scope 的新源码镜像（保留现有证书/策略/端口与回滚镜像），做健康与旧合成回归。
2. 安装 versionCode 8 模块（先校验 ZIP/手机摘要、保留现有已确认 versionCode 7 与回滚）；手机旧配置缺少 `blocked_packages` 时按默认空（不阻止 launch）读取，部署时可初始化为空并在 WebUI 检查手动编辑/保存/重启持久化；重启并确认自动合成仍 online。
3. 用 SDK `request_real_session` 请求 `capture.snapshot+ui.action`；手机端自动测试可通过本地 owner approve（不绕过产品接口；真实 scope 不得配置自动批准）。
4. 仅通过远端 `/v1/media` JSON 命令：`snapshot` 看屏、`launch` 打开 QQ、`tap/swipe/key` 导航到 QQ 空间并读取最新可见动态；真实屏幕/帖子内容只在批准内存返回给所有者，不写仓库/日志/第三方。不得用 ADB 直接操作 QQ 代测。
5. 测试中所有 scope/会话/手动停止、超时/错误/不重试/脱敏、source artifact 实际安装与 Unraid 兼容性齐全后，另写正式 E2b 验收与所有者确认；在那之前继续标记未通过。
