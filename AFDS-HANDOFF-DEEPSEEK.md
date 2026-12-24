# AFDS 工程交接给 DeepSeek（大肥鱼）

> **后续状态说明：** 本文件是接收时的 P1-C 交接快照（基准 `b24a314`）。所有者批准后，接收方已完成 P1-C 提示文案修正、P1-D 本机合成底座（已确认）、P1-E1 本地合成 Python SDK 闭环（已确认），并按后续授权把 P1-D 镜像部署到所有者的 Unraid、配置真实私有 CA/`phone-main` 证书和主机入口。P1-E2a 已把 Android 模块升到 0.5.0-dev（versionCode 7）：手机主动经 mTLS/TLS 1.3 WSS 连接 NAS，只做 `synthetic.relay` 合成回显。默认配置手动连接并逐次批准；**所有者最终明确要求部署启用自动模式：开机自动连接、自动批准合成回显，本人手动停止立即停网且不自动重连**。服务器地址/端口/SNI、CA/证书/私钥路径、WSS 心跳、重连策略全部在 `docs/phone-network.md` 描述的私有配置中，不在仓库写个人值。真机自验完成、验收记录见 [P1-E2a](docs/acceptance/P1-E2a.md)（待所有者最终确认）。当前入口见 [README](README.md)、[P1-D 本地底座](docs/nas.md)、[P1-D 验收记录](docs/acceptance/P1-D.md)、[P1-E1 验收记录](docs/acceptance/P1-E1.md)、[P1-E2a 记录](docs/acceptance/P1-E2a.md) 和 [手机网络配置](docs/phone-network.md)。随后所有者确认并完成 P1-E2b 真机自验：Unraid 已切换 `afds-nas:0.5.0-dev-e2b-local`，手机安装 0.5.0-dev versionCode 8；真实 scope `capture.snapshot`/`ui.action` 永不自动批准，首次通过该接口打开 QQ 并查看最新说说，页面可手动维护应用黑名单 `blocked_packages`，测试后手机服务已手动停止。记录见 [P1-E2b](docs/acceptance/P1-E2b.md)。`capture.stream`、音频、文本输入、MCP、通用 AI 远程操作、P1-F/G 公网安全验收仍未完成。下文“尚无 Dockerfile/NAS 服务”“未获批进入 P1-D”等描述保留为交接当时事实，不再是当前状态。

2026-12-23 · Autopilot Flight Director System · 0.3.0-dev · P1-C 完成后交接

## 先看这里

AFDS 让设备所有者在手机上明确授权屏幕协助、随时停止。最终由手机和 AI 客户端分别主动连接自有 NAS。目前只做到了手机端本地验证。**尚不能把手机交给 AI 远程操作。**

- 本地仓库目录为 Windows 工作区下的 AFDS，分支 main，无远端。受测实现 5db089bca9760edb8dbb4bf40d4cbdf90d3944a8，验收记录 b76b2b0。后续交接提交只更新文档。若拿到源码 ZIP，它是文件快照，不含 Git 历史。
- 最后一次真机检查时，SukiSU 已安装 0.3.0-dev，服务为 stopped，未见常驻进程，runtime 仅有 agent.lock，SELinux Enforcing。此状态来自 P1-C 收尾，交接时没有重新连接手机。已安装模块下次随系统启动可回到 idle。
- P1-A、P1-B 已由所有者验收。P1-C 自有界面实效和中断测试已通过并汇报，尚待所有者正式确认。**没有获批进入 P1-D。NAS 实际网络联调继续延期。**
- 交接请求只授权编写交接材料。此前对特定安装包、重启、采集、控制、禁用和卸载的单次授权已使用完毕。不要据此操作手机、NAS 或路由器。用户当前指令优先于历史文档和本文建议。
- 接手第一步只读核对版本和文档，列出差异并向用户汇报。没有新授权时不开始下一工位。不要为接收项目重复安装、采集、输入或重跑整套 P0。

## 阅读顺序与代码入口

|要解决的问题|先读这些文件|
|---|---|
|设计、信任边界、许可|[D01–D08](docs/decisions/P1.md)、[安全约束](SECURITY.md)、[依赖登记](docs/dependencies.md)|
|哪些结果能算通过|[P1-0](docs/acceptance/P1-0.md)、[P1-A](docs/acceptance/P1-A.md)、[P1-B](docs/acceptance/P1-B.md)、[P1-C](docs/acceptance/P1-C.md)|
|服务、私有 Socket、互斥与撤销|[local.rs](crates/afds-agent/src/local.rs)、[模块脚本](android-module/)、[P1-A 历史说明](docs/module.md)|
|截图、视频、解码|[采集约定](docs/media.md)、[media.rs](crates/afds-agent/src/media.rs)、[接收器](tools/media_check.py)|
|有限输入与实际回执|[控制约定](docs/control.md)、[ui.rs](crates/afds-agent/src/ui.rs)、[测试页](android-module/webroot/pad.js)|
|构建与配置|[README](README.md)、[模块打包](tools/module.py)、[基础配置](protocol/schemas/bootstrap.json)|

原始 AFDS-HANDOFF.md 与 AFDS-BLUEPRINT.md 由所有者在本机 Downloads 私有保留，原件摘要见 P1-0 记录。原交接文档只到 P0。蓝图中的候选项要对照已批准的 D01–D08，阶段进度以对应验收记录为准。历史模块说明中的版本号不能用来选择当前安装包。

## 已完成的工程与证据

|阶段|证据及适用范围|
|---|---|
|P0 继承|目标机可用系统截图与 H.264 FIFO。旧记录还包括 RAW、MP4、截图与原生录屏共存、HTTPS 出站。没有证明双路连续录屏、WSS 或 NAS 可达。|
|P1-0|单仓库、Rust 工作区、Windows 主机检查和 Android ARM64 探针。TOML 校验仅覆盖 schema_version 与 port，无完整生产配置。|
|P1-A|真机三次启用重启均空闲，十轮脚本启停、三轮独立按钮停止及一次重复停止、禁用与卸载通过。后来 P1-B 重新安装，P1-C 在其上升级。|
|P1-B|本人批准的单张预检和 30/30 PNG，1200×2608。三段 60 秒 600×1304 H.264，严格解码共 21602 帧。首个解码输出 218.2–272.6 ms。另测中途停止并释放 FIFO。数据来自 P1-B 竖屏测试页，未在 P1-C 重做真机采集。|
|P1-C|本人批准后，中央点击、右滑、左右方向键各 20 次。页面实际事件、用户核对和服务累计回执吻合，最终 idle-60。另一次本人停止，最后观察到累计 7 步，随后 10.10 秒无服务和 Socket。越界、过期、重放、前台变化等拒绝用 Linux 替身验证。|

当前手机包位于原仓库 dist/AFDS-0.3.0-dev-arm64.zip，262508 字节，SHA-256 为 `1d79b09c1cc87a0d2378fe55f604831d411d91241f2f0f8e8b990ecba2af30de`。dist 不进 Git，源码交接 ZIP 也不是刷机包。其他环境重建后先核验来源和差异，不要沿用旧包授权。

### 现有能力的边界

- 手机模块 ID 为 afds，系统显示名固定 Autopilot Flight Director System。WebUI 管理前台授权，action.sh 提供独立停止。服务启动默认空闲。演练、采集、控制互斥，退出或心跳失效时停止相关会话。不要把本地心跳视为用户身份认证。
- 截图固定使用 screencap -p。screenrecord 输出到 runtime/video.fifo，600×1304、目标 4 Mbps、60 秒上限。AFB1 是本地测试分帧格式，块边界不保证是帧边界。无网络认证、源端逐帧时间戳或重订阅协议。ADB 仅作开发测试桥接。
- 输入只在 AFDS 自有前台测试页执行固定 60 步，不能任意选应用、坐标、按键或脚本。待批准 45 秒，总授权 120 秒，单步 2 秒内发出，执行确认限 3 秒，逐步更新随机标识。实际界面回执与命令退出状态均须通过。当前授权不能直接用于未来的远程控制。
- 真机环境为 Android 17 / SDK 37、ARM64、SukiSU Ultra 4.3.0（41100）、主用户、单默认屏、竖屏。不得硬编码 PID、ADB transport ID、设备序列号或物理显示 ID。窗口检查依赖 ROM 的 dumpsys 输出。前台检查与实际事件分发仍有时间差，已发出的事件无法撤回。

## 已批准且应保留的架构

1. 手机和 NAS 用 Rust，客户端 SDK 用 Python，MCP 可选。托管在独立 SukiSU 模块内，不依赖额外 APK 或 ADB 作为正式运行组件。
2. Unraid NAS 用非特权 Docker 服务，默认 docker run，TCP 49157 可配。先限可信局域网或已认证私网，不做默认公网转发。手机无入站监听。控制 JSON 与二进制媒体分两条 WSS 连接，同端口、绑定同一认证身份和会话。
3. 信任自有 NAS，可在内存接触明文。两段 TLS 1.3，私有 CA、双向认证、带外核对指纹，禁用 0-RTT。要求轮换、撤销、去重、防重放、超时和连接失效处理。密码库需审查后引入。随机源使用系统 CSPRNG，已有 RandomProvider，禁止自研密码算法或降级。
4. 截图、视频及输入分别授权，一个控制会话，手机持有最终决定和停止权。断线、过期、撤销或重启不自动恢复控制。非幂等动作超时不得自动重试。不得将本地 Root CLI、Unix Socket 或任意文件接口直接透传给客户端。
5. 私有根 /data/adb/afds，root:root，目录及私有可执行文件 0700，数据、FIFO 和 Socket 0600，umask 077。不写共享存储，不持久化媒体或操作正文。默认不上传第三方、无遥测，云端 AI 接收画面需另行明确授权。手机诊断默认仅内存，NAS 最少状态日志最多 7 天，包含容器日志。
6. 保持 SELinux Enforcing，不注入第三方应用、不侵入沙箱、不改系统 CA 或其他应用权限。不规避检测、受保护内容或考试限制，正式考试期间停止采集控制。不宣称能隔离其他完整 Root 或内核。
7. 原创代码最终核验采用上游 the-shop/mitnc（commit 5230ebdd）的 **MIT + NO CLAUDE License (MITNC-1.0)**，SPDX 自定义标识 `LicenseRef-MITNC-1.0`；1.1.2 起纠正了早期的 Non-Commercial 误述（详见 README 与 LICENSE）。它是 source-available，非 OSI 开源；第三方依赖沿用上游许可。禁止提交密钥、个人配置和运行数据。

## 复验与已知失败路径

原开发机使用 Windows PowerShell、Git、Rust/Cargo 1.97.1 MSVC、Python 3.13、Node 24、NDK r27c 27.2.12479018、Rust Android ARM64 及 Linux musl 目标。测试还使用 WSL Ubuntu 和本机 FFmpeg。若无需复验，优先阅读已有记录。

```powershell
git status -sb
git log -5 --oneline
python tools/verify.py
python tools/module.py
```

前两条用于 Git 工作副本。源码快照没有 .git，部分测试依赖 git check-ignore，应在副本中建立独立 Git 环境再测。后两条均会写本机构建产物。module.py 会以 WSL Root 执行临时目录测试并生成 ZIP，只对可信代码执行。以上命令不连接手机。真机工具的运行条件、风险和命令见各专项说明。

- 直接读取 screenrecord stdout 会混入厂商文本。保留 FIFO。帮助中缺少 H.264 参数不等于 ROM 拒绝该参数。
- Windows 下曾在 ZIP 的首个 0x1A 处截断为 111 字节。后来用 Base64 传输，核验手机端权限、长度和 SHA-256 后才安装。不要凭退出码推断完整性。
- 本工具链 Android 的 File::try_lock 不受支持，当前使用受限 flock FFI。新版 Android CLI 使用 android sdk install ndk/27.2.12479018。
- ADB 长循环曾不返回汇总，后续采用有界主机短查询。输出换行可能为 CRCRLF。重启后必须重新识别唯一设备。SukiSU 卸载先生成 remove 标记，可能要另一次获批重启才清除。
- 离开 WebUI 会主动停止，独立按钮验收时需排除该干扰。P1-A 首次打开时服务已停止的原因仍未确定。P1-A 旧安装暂存副本及 P0 遗留清理均未纳入此次交接，未经授权不删除。
- 约 119.6 帧/秒是本机测试流解码吞吐，可能有重复画面。未证实源端无丢帧、硬件编码器具体类型、真机录制中旋转、双路录屏、长期功耗与公网性能。

## 下一工位建议，尚未授权

若所有者批准 P1-D，先检查 Docker Engine。初次接收时 Docker CLI 已有，desktop-linux 引擎连接失败，此后未复验。先用本机回环和合成身份，不连接真实 NAS。

1. 核对 Cargo 工作区。当前只有 afds-core、afds-agent 和 afds-probe，尚无 NAS 服务、Dockerfile、网络协议库、Python SDK 或 MCP 适配器。Tokio、Axum、rustls 是候选依赖，尚未纳入锁文件。先做来源、版本与许可证审查。
2. 先定版本化契约及威胁模型。逻辑接口为 device.status、session.request、session.stop、capture.snapshot、capture.stream、ui.action。不要把当前演练协议或本地一次性标识直接升级为远程凭证。
3. 最小交付为可重复构建的版本化非 Root 镜像、健康检查、docker run 示例、身份配对、证书验证、错误身份拒绝、撤销与轮换、重启失效和日志脱敏测试。禁止 privileged、Docker socket 或宿主根目录挂载。
4. P1-E1 预留本地模拟 SDK 闭环及至少 100 次重连、100 次重放或过期操作，旧授权恢复和误执行均应为零。E2 真实 Unraid 联调单独延期。P1-F 隐私可靠性与 P1-G 发布收口仍待执行。

## 协作约定

用户希望单主任务推进，已授权的重复工作尽量自动完成，不逐项打扰。对未批准的重大架构变化、新阶段、设备安装、重启、真实采集和控制，先明确范围并征得确认。真实授权按钮由所有者本人操作。每次设备操作前核对目标，异常立即停并报告。每工位保留实现、测试、自审、可复验记录和失败路径。明确区分历史证据、本地模拟、真机及未验证事项。不要将交接视为向任何第三方上传仓库或设备数据的授权。
