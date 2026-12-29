# 手机网络配置

开发版支持[手机端证书申请和自动续期](enrollment.md)。在线配对完成后自动生成以下配置，默认自动连接、批准及恢复。外部证书沿用原配置。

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
| `auto_approve_real` | `true` | 真实采集和输入的自动批准开关 |
| `auto_approve_synthetic` | `true` | `true`：仅对收到且 scope 精确为 `synthetic.relay` 的合法请求自动发批准，无需逐次点击；`false`：待批准必须本人在 WebUI 二次确认。与自动连接可独立配置 |
| `heartbeat_interval_ms` | `15000` | 控制连接 WebSocket Ping 间隔，100..300000 ms；下一周期前没收到 Pong 视为断线（所以最坏约两倍间隔检测到） |
| `blocked_packages` | `[]` | `ui.action` 的 `launch` 应用包名**黑名单**，最多 64 个；不在表中的合法包名允许打开。可在 AFDS WebUI“应用黑名单”中逐行手动编辑并保存（原子重写 root-owned `0600` 配置，对新 `launch` 立即生效）。个人配置不入仓库。 |
| `privacy.private_packages` | `[]` | 屏幕隐私包名名单（最多 64 个）。前台包在该名单时 `snapshot`/`capture.stream` 返回 `privacy_blocked` 而不读取画面；若名单非空且无法确定前台包，返回 `privacy_unavailable`（失败关闭）。可在 WebUI“隐私配置”逐行编辑。它不阻止已获取历史数据或输入，不是密码框识别。 |
| `privacy.allow_text_input` | `true` | 是否允许真实 `ui.action` 的 `text` 命令；`false` 时返回 `forbidden`。WebUI“隐私配置”复选框手动设置，对下一次 text 立即生效。 |
| `reconnect.enabled` | `false` | 非主动断开后是否按策略重连 |
| `reconnect.initial_delay_ms` | `1000` | 首次重连延迟，50..300000 ms；之后指数加倍 |
| `reconnect.max_delay_ms` | `30000` | 重连延迟上限，必须 ≥ initial 且 ≤300000 ms |
| `reconnect.max_attempts` | `0` | 连续失败最多再尝试多少次；`0` 不限。任一连接成功即清零 |

严格 JSON，未知字段、重复字段、非整数/布尔混淆、非法端口、不安全证书文件权限/所有者/符号链接都会拒绝加载；加载失败时 `net-status` 不会进入在线，自动模式也不会带着错误配置重试。

## 直连排障

开发版示例启用自动连接、两类自动批准和重连，连续失败最多重试 8 次。未修改的旧配置继续按上表解释，缺失 auto_connect 或 reconnect.enabled 时仍按 false 处理。只给可信客户端登记 pin。自动批准允许其在无需逐次确认的情况下读取屏幕并操作设备。设置对应自动批准字段为 false 可退出。隐私名单和应用启动黑名单仍独立生效，启动黑名单无法屏蔽已打开应用的画面。

手机使用直接 TCP 和 TLS 1.3 双向认证，不读取 HTTP 代理配置。可在 JSON 顶层选填以下字段，示例名称需在本地解析。

```json
{
  "ipv4_only": false,
  "lan_endpoint": {"host": "nas.home.arpa", "port": 49157}
}
```

1. 关闭代理后分别用 Wi-Fi 和移动数据观察 WebUI。DNS 失败先查解析、私有 DNS 或代理残留的虚拟地址。每个入口 DNS 最长等 4 秒，交替试 IPv4 和 IPv6，各最多两个地址，每次 TCP 约 2 秒。可单独测试 ipv4_only 为 true 的结果。
2. TCP 拒绝先查监听与转发，超时查路由、防火墙、运营商可达性。仅内网访问公网入口失败时核对 NAT 回环或内网 DNS。只有 DNS/TCP 失败才尝试一次已配置的备用地址。备用连接空闲时显示 LAN，媒体沿用本次控制连接的入口，下一轮连接重新优先主地址。
3. 两条路径均保留原 server_name、Host 和证书要求。名称或证书校验错误、明确身份拒绝会终止本轮重连。检查 SAN、CA、设备时间和身份登记。服务端在升级前断开时只能看到 TLS 或 WebSocket 阶段失败，需对照 NAS 的脱敏状态日志。不要关闭校验。
4. 连接后核对 online 和四项能力。断线后新建 TLS 和会话，旧请求失效。重连状态为 `net-reconnecting:<次数>:<毫秒>:<原因>`，终止为 `net-error:<原因>`。主动 net-stop-session 同时断开网络，net-stop 退出连接，halt 结束服务。重新连接须主动启动，开机行为依配置执行。
