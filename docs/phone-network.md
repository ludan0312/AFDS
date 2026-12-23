# P1-E2a 手机网络配置

> **1.1.0 当前默认：** `auto_approve_synthetic=true`、`auto_approve_real=true`（字段缺省即 `true`）。合成与真实 snapshot/stream/ui.action 请求在手机在线时自动批准，**只保留手动停止**；下面关于 false/逐次确认的说明是显式关闭自动或历史版本行为。仓库示例已改为 true。`auto_approve_real=false` 可恢复真实 scope 的逐次批准。

手机端网络设置全部来自设备私有目录 `/data/adb/afds/network/config.json`（root:root 0700 目录、0600 文件，不在仓库/ZIP/共享存储）。仓库只提供占位示例 [phone-network.example.json](../deploy/phone-network.example.json)，**不要把真实域名、IP、证书或私钥提交进仓库**。修改配置后，重启对应服务（`afds-agent halt` 后启动或重启手机）；UI 不提供任意文件路径编辑器。

## 字段

| 字段 | 默认值 | 说明 |
|---|---|---|
| `schema_version` | 必填 | 必须为 `1` |
| `identity` | 必填 | 手机在 NAS 策略中的身份，小写/数字/连字符；示例 `phone-main` |
| `host` | 必填 | NAS 域名或 IPv4，用于 DNS/TCP；仅 ASCII 主机名字符，不含 IPv6/路径 |
| `server_name` | 必填 | TLS SNI 与证书主机名，必须匹配服务器证书 SAN；通常与 `host` 相同。证书写 IP SAN 时这里可填 IPv4 |
| `port` | 必填 | 1..65535；需与 NAS/端口转发一致 |
| `server_ca` | `server-ca.pem` | 私有服务器 CA PEM 路径；相对名只在 network 目录内、绝对路径允许，仍强制 root:root 0600 普通文件 |
| `client_certificate` | `device-chain.pem` | 客户端/手机叶子证书 PEM 路径（规则同上；证书必须由 NAS 信任且 pin 在策略中） |
| `client_private_key` | `device-key.pem` | 对应私钥路径（规则同上；从不打印、不放入日志） |
| `auto_connect` | `false` | `true`：`service.sh` 启动 `afds-agent serve` 后无需 WebUI 就主动连接；`false`：手动点“连接 NAS”。手动模式仍要求 WebUI 可见心跳，约 4 秒无心跳会断开 |
| `auto_approve_synthetic` | `false` | `true`：仅对收到且 scope 精确为 `synthetic.relay` 的合法请求自动发批准，无需逐次点击；`false`：待批准必须本人在 WebUI 二次确认。与自动连接可独立配置 |
| `heartbeat_interval_ms` | `15000` | 控制连接 WebSocket Ping 间隔，100..300000 ms；下一周期前没收到 Pong 视为断线（所以最坏约两倍间隔检测到） |
| `blocked_packages` | `[]` | `ui.action` 的 `launch` 应用包名**黑名单**，最多 64 个；不在表中的合法包名允许打开。可在 AFDS WebUI“应用黑名单”中逐行手动编辑并保存（原子重写 root-owned `0600` 配置，对新 `launch` 立即生效）。个人配置不入仓库。 |
| `privacy.private_packages` | `[]` | 屏幕隐私包名名单（最多 64 个）。前台包在该名单时 `snapshot`/`capture.stream` 返回 `privacy_blocked` 而不读取画面；若名单非空且无法确定前台包，返回 `privacy_unavailable`（失败关闭）。可在 WebUI“隐私配置”逐行编辑。它不阻止已获取历史数据或输入，不是密码框识别。 |
| `privacy.allow_text_input` | `true` | 是否允许真实 `ui.action` 的 `text` 命令；`false` 时返回 `forbidden`。WebUI“隐私配置”复选框手动设置，对下一次 text 立即生效。 |
| `reconnect.enabled` | `false` | 非主动断开后是否按策略重连 |
| `reconnect.initial_delay_ms` | `1000` | 首次重连延迟，50..300000 ms；之后指数加倍 |
| `reconnect.max_delay_ms` | `30000` | 重连延迟上限，必须 ≥ initial 且 ≤300000 ms |
| `reconnect.max_attempts` | `0` | 连续失败最多再尝试多少次；`0` 不限。任一连接成功即清零 |

严格 JSON，未知字段、重复字段、非整数/布尔混淆、非法端口、不安全证书文件权限/所有者/符号链接都会拒绝加载；加载失败时 `net-status` 不会进入在线，自动模式也不会带着错误配置重试。

## 两种授权模式

- **安全默认（本仓库示例）**：两个布尔值均 `false`。每次需本人点“连接 NAS”；每个 `synthetic.relay` 请求需本人二次点击，可拒绝；页面隐藏约 4 秒断开；不自动重连。
- **本机所有者最终指定的自动模式**：`auto_connect: true` + `auto_approve_synthetic: true`。开机自动连接；任何被 NAS 允许的客户端（当前仅有真实配置的 `admin-laptop`）在手机在线期间可发起 `synthetic.relay` 回显，不再逐次询问；直到本人点“停止本次合成会话”/“断开 NAS”/“立即停止”或模块操作按钮，或关闭服务。**这是仅针对合成回显的长期授权，会降低逐次确认的隐私强度；绝不扩展到真实截屏、录屏或输入。** 本版本没有实现这些真实 scope。手动停止不会自动重启；下次开机/手动启动空闲服务才重新联网。
- 可单独设 `auto_connect:true, auto_approve_synthetic:false`：开机自动在线，但每个请求仍需 WebUI 前台本人二次确认；或 `auto_connect:false, auto_approve_synthetic:true`：手动联网后自动批准合成回显。混淆或非合成请求不会被设备自动批准，服务端 v1 也不发送它们。

## 真实采集与受限控制 scope

手机设备声明/提供 `capture.snapshot` 与 `ui.action` 两个独立真实 scope；`capture.stream` 未实现。客户端可通过 SDK `request_real_session(...)` 请求二者组合。**`auto_approve_synthetic` 只对精确 `synthetic.relay` 生效；真实 scope 永远进入 `net-pending:<id>:r` 由本人二次确认批准，不能配置为自动批准。** 真实批准后状态带 `:r`；允许的操作只有截图、tap/swipe、back/home 导航键和 `launch`。`blocked_packages` 是 `launch` 黑名单，默认空；在 WebUI“应用黑名单”文本框中每行输入一个包名并点“保存黑名单”，页面会校验格式、通过本地 root CLI 原子保存，当前活动真实会话的下一个 `launch` 即生效（也可刷新读取）。黑名单内的包、错误 scope 的 snapshot 等回 `forbidden`；未列入黑名单的任意合法应用都可 `launch`。命令帧格式见 [协议 v1 的 P1-E2b 扩展](protocol-v1.md#p1-e2b-真机采集与受限控制扩展)。

把某个应用加入 `blocked_packages` 只会禁止它被 `launch`；不会限制屏幕已显示的该应用被点击/截图，也不能替代对真实会话的逐次批准。请勿把重要/敏感应用到没有明确授权的客户端；该名单不会让 `service.sh` 或自动模式自行操作应用。真实截图/输入画面可能含敏感内容，手机不写日志/磁盘副本，只经已认证的加密会话发给批准客户端；客户端也必须只在批准的本地范围内使用、不要提交或上传。详细边界/未实现项见协议文档。

## 重连语义

重连会丢弃旧控制连接、待批准和活动会话（NAS 也按断线/截止撤销），新建 TLS 1.3 mTLS + `hello` + `device.ready`。**不恢复旧 session、不重放旧 approve、不累积旧授权**；新请求在新控制连接上重新根据 `auto_approve_synthetic` 处理。`net-stop`/`halt` 是主动停止，不会触发重连；`max_attempts` 耗尽后停在 `net-error`，可手动重新开始或重启。重连期间状态为 `net-reconnecting:<attempt>:<delay_ms>`。

本地页面的可见性心跳周期仍是 1 秒、超时约 4 秒（本地安全策略，不是 NAS 网络参数）；自动模式下不依赖它保持连接，页面隐藏不会摘掉自动连接，除非页面正在执行需要停止的本地操作。真正的强制手动关闭是 WebUI 的“立即停止”按钮或模块操作按钮（写入 `halt`），两者停止整个 `afds-agent serve` 并断开网络。
