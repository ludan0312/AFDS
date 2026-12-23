# P1-E2a 手机端出站合成接入自验记录 · 2026-12-23

**结论：LOCAL + REAL-PHONE / SYNTHETIC SELF-TEST PASS（实现方自验完成，待所有者最终确认）。** Android 模块 `0.5.0-dev`（versionCode 7）通过可配置的私有 CA、TLS 1.3 mTLS、私有 `phone-main` 身份和可配置的出站 WSS 连接所有者 Unraid 上已部署的 P1-D `afds-nas` `0.4.0-dev`。**只开放 `synthetic.relay` 的二进制测试回显；未实现真实截屏、视频、输入或 MCP，不能据此把手机交给 AI 远程操作。** 已部署 NAS 镜像没有因本阶段重建；当前源码工作区版本升为 `0.5.0-dev`。

## 交付物与最终配置

- 手机 Rust 实现：[crates/afds-agent/src/network.rs](../../crates/afds-agent/src/network.rs)。Android 构建启用 `afds-agent` 的 `network` 特性；旧的 `x86_64-unknown-linux-musl` P1-A/B/C 模拟与默认 host 构建不启用网络特性。
- 产物：`dist/AFDS-0.5.0-dev-arm64.zip`，1,408,883 字节，SHA-256 `335a37f5c8db776e3f365954864862538e6e18780cd9fa6048171dfb3e672a40`；ZIP 内 `bin/afds-agent` 3,682,136 字节，SHA-256 `74bb30c7df983e09abdcfd29fd7b09481b1b4bd0f6b30395cfdd8d1c4cc8118c`；`webroot/app.js` SHA-256 `4c40a7399416a02aec9cc0ab68a9148a35bf730cc7bdca02b5d168e15961b2ea`。手机最终已安装此 ZIP，实际文件哈希与包核对一致。
- 配置字段和范围见 [手机网络配置](../../docs/phone-network.md)，仓库无个人端点的示例是 [phone-network.example.json](../../deploy/phone-network.example.json)。配置在手机 `/data/adb/afds/network/config.json`（目录 root:root 0700、文件 0600，配置引用的 CA/证书/私钥也须 root:root 0600 普通文件），不在仓库、ZIP、日志或共享存储。严格 JSON 拒绝未知字段、错误类型、非法主机/端口/心跳/退避；路径只允许单个本地文件名或绝对路径，经符号链接/权限/所有者检查。
- 最终手机私有配置（个人 host/SNI/端口值与密钥内容不写入仓库）：`host`/`server_name` 指向所有者的真实 NAS，`port=49157`；`identity=phone-main`；`server_ca=server-ca.pem`、`client_certificate=device-chain.pem`、`client_private_key=device-key.pem`；**`auto_connect=true`、`auto_approve_synthetic=true`**；`heartbeat_interval_ms=15000`；`reconnect={enabled:true, initial_delay_ms:1000, max_delay_ms:30000, max_attempts:0}`。这些值与仓库内默认示例不同，是所有者明确指定的最终部署选择。
- **授权模型变化：** 仓库默认示例仍为 `auto_connect=false`、`auto_approve_synthetic=false`（手动连接、每个合成请求本人在场二次确认、可拒绝、无自动重连）。所有者先授权并自验了该手动模式，随后明确要求最终版改为**开机自动连接、自动批准所有 `synthetic.relay` 回显请求，只留本人手动停止**。该长期授权仅适用于合成回显；本版本不提供真实采集/输入 scope，自动批准也不会扩展到它们。它主动降低了逐请求确认的隐私强度，所有者已在知情下选择。
- 所有出站连接是手机发起的 TLS 1.3 mTLS/WSS；手机不监听 TCP。客户端证书只来自配置路径，rustls 默认 CA/主机名校验，无 `unverified` 或 TLS 1.2 降级。每次连接均重新加载配置/证书及权限检查。私钥不打印、不进入 git/ZIP；记录中不含真实域名、IP、凭据或私钥。
- **心跳：** `heartbeat_interval_ms` 是控制连接 WebSocket Ping 周期（100..300000ms，默认 15000）。下一次 tick 前未收到 Pong 即认为连接失效（最坏约两倍间隔检测）；Rust 在连接期间发 Ping、服务端已有 Pong 处理。手动模式的 WebUI 可见性 1 秒心跳/约 4 秒超时仍是固定的本地安全策略，不是此网络配置项。自动模式不依赖页面心跳。
- **重连：** 仅 `reconnect.enabled=true` 且非主动停止时，指数退避 `initial_delay_ms` 起每次加倍并封顶 `max_delay_ms`（50..300000ms）；`max_attempts=0` 为不限，任一连接成功即清零连续失败计数。重连只创建全新的 TLS/hello/device.ready 控制连接，丢弃旧待批准/活动会话和媒体；不重放旧 approve、不恢复旧 session，由 NAS 按断线撤销。`net-stop-session` 只停当前会话；`net-stop` 断开并停止重试；`halt`（红色“立即停止”与模块操作按钮）结束整个 `afds-agent serve`。主动停止均不触发重连，手动重启服务或下次开机才重新联网。

## 审计与回归测试

最终待提交工作区（2026-12-23）实测：

- `python tools/verify.py` 退出 0：`cargo fmt --check`、默认特性 Clippy、workspace Rust 测试（协议库 5 项含新增 denied/expired 回归、NAS 8 项、core 2 项等；Windows 默认构建不启用 `network`，所以该特性测试在 Linux 套件中执行）、21 项 Python 测试、配置样例验证、probe 与 Android `afds-probe` 交叉构建全通过。
- Linux 固定 Rust 容器中 `cargo test --frozen -p afds-agent --features network` 通过 **6 项单元 + 5 项真实进程集成测试**（运行约 45.9 秒）。集成测试把真实 `afds-nas` 服务运行在本进程任务中、把真实 `afds-agent --features network` 二进制作为子进程，另用真实 rustls/tungstenite 管理员客户端：
  - `tls_policy_rejections_are_measured_on_the_live_test_server`：仅 TLS 1.3；无客户端证书、错私有 CA、错主机名、CA 正确但未在叶子 pin 策略的证书、仅 TLS 1.2 五种负向均失败。
  - `real_network_loop_owner_flows_and_heartbeat_expiry`：拒绝、拒绝前无自动批准、待批准时第二请求被设备自动拒绝且不替换第一请求、批准后两帧逐字节回显、owner 停止关闭媒体并得 `stop_requested`、心跳缺失后由 Rust 端在约 4 秒主动断网且 NAS 变离线。
  - `real_pending_expiry_clears_and_late_allow_is_refused`：真实等待约 45 秒待批准过期、迟到的 allow 被拒且链路维持在线。
  - `auto_mode_connects_at_boot_auto_approves_and_stops_only_on_halt`：不提供 WebUI 心跳、不调用连接/批准命令，自动上线；连续两次自动批准并回显；手动停会话后保持在线；`stop` 可见性命令在自动空闲链路不摘网；`halt` 结束进程且 NAS 离线。
  - `auto_mode_reconnects_after_drop_without_resuming_old_session`：以可控本地 TCP 代理承载控制+媒体，强制断开所有活动连接后状态为 `net-reconnecting:*`，代理恢复后按退避自动回到在线；旧 session 不能取媒体，新请求自动批准回显成功。
- 集成测试配置特意使用**自定义 CA/证书/私钥文件名**（`custom-root-ca.pem`、`custom-client-cert.pem`、`custom-client-key.pem`）、`heartbeat_interval_ms=500` 与 `reconnect.initial_delay_ms=100/max_delay_ms=500`，因此路径、Ping/Pong、退避确实走配置而不是默认常量。单元测试覆盖状态文本长度、命令幂等/重复拒绝、backoff 上限、路径限制、配置/主机名校验。
- `python tools/module.py` 退出 0：Android `--features network -Dwarnings` Clippy、Android release 与 musl 无网络模拟 release 构建、ELF 只依赖 `libc.so`/`libdl.so` 且无 `AFDS_TEST_ROOT`、Node `webui.cjs`/`pad.cjs`/`networkui.cjs`（两连击、`isTrusted`、在途隐藏、旧状态轮询回调不覆盖命令、拒绝/停止渲染）和 WSL 既有 P1-A/B/C 60 步控制/超时/重放/崩溃/生命周期模拟全通过；ZIP 两次生成 SHA-256 一致。**这些 Linux network 集成测试是本次用 Docker Rust 工具链手工运行的；`tools/verify.py` 与 `tools/module.py` 尚未接入该特性测试，属于已知回归门禁缺口。**
- `cargo-audit 0.23.0` 在固定 Linux 工具链对最终 `Cargo.lock`（SHA-256 `e73215f779db4e89cab7d53b5158855afc2e303c8d70440bb3dc9df0c8dde853`）退出 0、零漏洞/零警告（1689 条公告、120 个依赖）；没有新增或升级外部 crate 版本。

## 真机安装与最终自动模式实测

现场与 P1-B/P1-C 同一台已 Root、SELinux Enforcing、Android 17 / SDK 37 / arm64-v8a 的 Redmi 手机（SukiSU Ultra 4.3.0 / KernelSU），真实部署 NAS 为所有者自有 Unraid 上的 P1-D 0.4.0-dev 容器及所有者配置的公网入口。设备序列号、主机地址、域名与真实密钥不写入仓库。

- 升级后模块为 `0.5.0-dev` versionCode 7。安装通过 `ksud module install`，运行时 9 个文件（不含仅供安装器的 `customize.sh`）与最终 ZIP 的 SHA-256 逐一相等；真实重启后启动标识变化、`sys.boot_completed=1`、SELinux Enforcing、`service.sh` 启动单个空闲 agent；最终私有配置及其相对证书路径保留。所有临时 ZIP/身份副本被清理，手机最终只保留 `/data/adb/afds/network` 中的正式材料。测试结束服务已按最终期望恢复为自动在线。
- **开机自动联网（无需解锁/UI/点击）：** 最终版安装重启后，手机停在锁屏，未打开 WebUI、未输入命令连接。ADB 查看为 `idle`、`net-reconnecting:5:16000`；随后自动转为 `net-online`，NAS `device.status` 为 `phone-main online=true capabilities=[synthetic.relay]`。这同时证明开机自启、实际重试退避及网络未就绪后的自动重连；初始网络未就绪时连续失败按策略退到 16 秒延迟，没有误报在线。
- **自动批准 + 回显（无任何人工点击）：** 在手机仍锁屏时，客户端用 `admin-laptop` 发起一次 `session.request`（最终 ZIP 的授权 ID `d338ef48…`，请求 ID 和签名身份为真实部署值）。客户端在无 `net-allow`/WebUI 操作下收到 `session.approved`，手机进入 `net-active`；发送 288 字节合成载荷（含 `0x00/0xff` 与 `0..255`）收到逐字节相等回显；客户端关闭媒体后手机回 `net-online`、NAS 仍显示在线。此前在手动模式候选版上真机完成过两连击批准/拒绝/停止；最终自动版的手动模式逻辑由上述 Linux 真实进程测试覆盖，不再强制在本机逐次点击。
- **本人手动关闭：** 手机解锁后打开 WebUI（此时已自动在线），由所有者本人点击红色“立即停止”。随后 ADB 显示无 `afds-agent` 进程，`status` 仅返回无 socket 的 `stopped`、`net-status=net-stopped`；NAS 连续多次 `device.status` 均为 `phone-main false`，未出现自动重连。此后最终产物只清理了测试代码中的个人字面量，运行时逻辑、`app.js` 与 `action.sh` 均未变；最终 ZIP 上再次用同一 `halt` 入口经 root CLI 实测：进程退出、NAS 离线且不重连。随后 `service.sh` 重启，自动模式回到 `idle`/`net-online`、NAS 在线——主动关闭不会被重连策略拉起，只有新的启动/开机才恢复。
- 配置驱动的字段均经上述真机重启与测试实际生效；个人 server/SNI 值仅存在于设备私有配置与本机受限材料目录，不在源码/文档/ZIP。

## 独立审查、发现与残余

实现方自审之外，独立只读审查者先检查手动模式实现并发现 4 个中危；修复后复审确认**无新的高/中危，4 项中危关闭/基本关闭**。随后所有者要求自动模式与全部配置化，新增的自动/心跳/重连/路径配置由实现方继续自审与真实进程测试覆盖。

- **协议过期帧误判（真机联调发现）：** `ServerMessage` untagged wire 中 `session.denied` 与 `session.expired` 字段相同，首分支贪婪匹配后误报 malformed 使手机断链。现已合并为同一 wire 分支并用 `SessionOutcomeKind` 精确映射，加入回归；初始手机重测真实 45.015 秒客户端过期、45.235 秒手机清理通过。最终代码保留修复（部署 NAS 无需重建，它一直正确发帧）。
- **可恢复错误不再断链：** `Expired`/`UnknownAuthorization`/`ConnectionLimit`/`DeviceUnavailable`/`TooManyPending` 清 pending 并在无 active 时幂等回 Online，不因过期竞态或容量错误拆掉整条链路。
- **误触与回执：** 手动批准需 `isTrusted` + 5 秒内二次点击；允许/拒绝/停止提交后立即隐藏决定按钮并先把状态切到 approving/online/stopping；本地命令先验证当前状态再入队，重复 allow/deny 或无 active 的 stop-session 返回 denied，不再以 accepted 掩盖被忽略的命令。真机复审时还发现后台 `net-status` 轮询的 `netBusy` 可能吞掉用户点击，已让显式命令抢占在途 status 轮询并用序号丢弃旧回调；Node mock 与最终真机自动测试通过。
- **页面隐藏强制断网：** 手动模式 Rust agent 自己有 4 秒可见心跳超时，页面/桥接消失会 drop 网络控制器；自动模式不依赖该心跳。真机初始手动版有显示状态与实际 attach 的时序差异，已将 `net-active` 发布改到设备媒体连接成功/回显任务启动之后。
- **自动模式/配置化新增风险控制：** 仓库默认仍是安全手动模式；只有私有配置同时打开 `auto_connect` 与 `auto_approve_synthetic` 才是最终长期授权。设备仍强制 scope 精确等于 `synthetic.relay`、认证身份由 NAS 证书 pin 判定，单请求/单会话边界保持。主动 `halt`/`net-stop` 不走重连，心跳失效后按退避重连不会带回旧会话。
- **已保留的低危残余（不阻止所有者确认）：** 本地乐观显示更新与 worker 写共享状态存在窄竞态，极少数过期/停止竞态可能让 UI 暂留 approving/stopping，但不会产生未授权回显，`net-stop` 可恢复；`SessionApproved` 的 device/scope 字段未在设备端再次显式校验，只依赖已认证 NAS 与当前唯一合成 scope；TLS 负向集成测试针对测试客户端↔真实 NAS，手机 `load_tls/connect_ws` 的错误 CA/主机名注入未有专门故障注入，靠静态审查+真实成功 mTLS+自动配置路径测试；客户端未显式清空 TLS 票据缓存（NAS 已禁发票据）；私钥未内存零化，卸载保留身份目录需手动清理；停止命令在媒体连接阶段可能排队；无应用层长时保活/多客户端并发/长期网络抖动测试；Linux network 测试尚未进自动门禁。

## 明确未覆盖

- **没有真实远程截屏、录屏、输入、AI/MCP 或远程 Shell 的网络实现或授权**；手机本地 P1-B/P1-C 的行为仍由既有模拟回归与真机空闲页面核对，未在本阶段再次调用真实采集。自动批准只发生在 `synthetic.relay` 回显，不能外推到未来的真实控制 scope。
- 未做多设备/多客户端并发、多请求队列、慢网丢包/高延迟、长时间断网重连风暴、电量/长期运行或公网抗扫描/DoS/漏洞评估。所有者自行配置了公网入口，本次只从其主机经域名验证 mTLS 与合成会话，不能称 P1-F/G 公网安全验收。
- 没有验证不同 Android/ABI/低版本、正式签名发布或桌面通用客户端。测试没有改路由器或系统安全策略；卸载未在最终版真机执行，最终配置与证书仍保留在手机，退役须手动删除。
- 该自验不是所有者最终验收；确认前不宣称 P1-E2a 已验收，不开始 E2b 真实采集/控制或 P1-F/G。
