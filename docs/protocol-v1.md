# AFDS NAS 控制协议 v1（P1-D 本地合成范围）

`PROTOCOL_VERSION = 1`，版本 0.4.0-dev。该协议只用于本机回环的合成设备与合成客户端；真实手机、真实 NAS、真实采集与输入尚未接入。参考实现是 [afds-protocol](../crates/afds-protocol) 与 [afds-nas](../crates/afds-nas)。

## 传输与边界

- 一个可配置的 TCP 端口，默认 `49157`；本机仅发布到 `127.0.0.1`。客户端和合成设备都主动向 NAS 建连，没有手机入站监听。
- 只接受 TLS 1.3 双向认证。服务端不启用 TLS 1.2、0-RTT 或服务端会话票据，因此每条连接都是完整 mTLS 握手，撤销后的证书不能借旧票据恢复。
- 认证连接的身份与角色只由允许列表中的**叶子证书 SHA-256 指纹**决定。JSON 中的身份字段仅作业务字段，不能声明“我是设备”。
- `/v1/control` 是控制 WSS：仅使用 UTF-8 JSON 文本消息。`/v1/media?session=<64 lowercase hex>` 是独立媒体 WSS：只转发二进制消息。两者必须属于同一认证身份的同一会话；媒体连接本身不创建授权。
- 一个认证身份只允许一个 `/v1/control` 连接，重复连接在升级后收到 `identity_already_connected` 并被关闭。同名连接断开会清理其待批准请求与活动会话。
- 上限：控制文本 16 KiB，单个媒体消息/帧 256 KiB，控制连接 64、同时握手的连接 128、待批准 32、会话 64、每个控制连接待发队列 32 条、每个媒体连接队列 16 条、默认发送超时 1 秒、TLS/WS 握手超时 5 秒。没有无界媒体缓存。

## 严格解码与通用响应

JSON 对象必须包含整数 `v`（必须为 1）、字符串 `type` 和该类型的精确字段集合。实现不依赖 JSON 字段顺序；拒绝未知字段、重复键、错误类型、越界长度和不符合格式的标识符。未知的 `capture.*`、`ui.action` 等类型不是“未启用”，而是在 v1 解析失败并返回 `invalid_request` 后关闭连接。

服务端通用应答：

```json
{"type":"welcome","v":1,"protocol_version":1,"connection_id":"<32 hex>","identity":"client-sim-01","role":"client"}
{"type":"error","v":1,"code":"invalid_request","request_id":"optional-client-request-id"}
```

`error.request_id` 仅在能安全归属到客户端请求时出现。`error.code` 取值：

`unsupported_version`、`already_initialized`、`not_initialized`、`forbidden`、`invalid_request`、`unknown_device`、`device_unavailable`、`unknown_authorization`、`unknown_session`、`expired`、`identity_already_connected`、`connection_limit`、`too_many_pending`、`overflow`、`internal`。

版本/顺序/形状错误以及 `already_initialized` 会关闭连接；角色不对、未知设备、某 ID 已消费等业务错误通常返回通用 `error` 并保留连接。错误不回显输入正文、路径、证书、令牌或内部细节。

## 控制消息

所有客户端消息是下列六种之一。除 `hello` 外都只在 `welcome` 之后接受。

| `type` | 发送角色 | 必填字段 | 语义 |
|---|---|---|---|
| `hello` | device/client | `v=1` | 新控制连接的第一条消息；服务端回答 `welcome` |
| `device.ready` | device | `capabilities` | 合成设备上线并声明支持的能力，目前只会解码 `synthetic.relay` |
| `device.status` | client | `request_id` | 查询策略内设备的在线和已声明能力，不延长任何授权 |
| `session.request` | client | `request_id, device_id, scopes` | 请求一个本地批准；目前 `scopes` 只能是非空、不重复的 `["synthetic.relay"]` |
| `session.decide` | 被请求的 device | `authorization_id, decision` | `decision` 为 `approve` 或 `deny`；必须由被请求设备发出 |
| `session.stop` | 会话的 device 或 client | `session_id` | 任一方停止自己参与的会话 |

`request_id` 是客户端生成的 1–64 字节 ASCII 字母/数字/`-`/`_`，仅用于关联本连接的应答，不承担认证或防重放。`device_id` 为 1–64 字节小写字母/数字/连字符，必须以小写字母或数字开头。`authorization_id` 为 32 位小写十六进制，`session_id` 为 64 位小写十六进制，均由服务端用 OS CSPRNG 生成（分别 16 与 32 字节随机）。

服务端消息：

| `type` | 额外字段 | 触发 |
|---|---|---|
| `welcome` | `protocol_version, connection_id, identity, role` | 成功 `hello` |
| `error` | 见通用响应 | 拒绝 |
| `device.status` | `request_id, devices[{device_id,online,capabilities}]` | 对应请求 |
| `session.pending` | `request_id, authorization_id, expires_in_ms` | 已转发到设备，等待本地决定 |
| `session.requested` | `authorization_id, client_id, scopes, expires_in_ms` | 发给被请求设备的本地批准提示 |
| `session.approved` | `authorization_id, session{session_id,device_id,client_id,scopes,expires_in_ms}` | 设备批准后发给 device 与 client |
| `session.denied` | `request_id, authorization_id` | 请求客户端收到拒绝 |
| `session.expired` | `request_id, authorization_id` | 45 秒待批准超时，发给双方 |
| `session.stopped` | `session_id, reason` | 会话结束通知；`reason` 为 `stop_requested`、`expired`、`revoked`、`client_disconnected`、`device_disconnected`、`overflow` |

`expires_in_ms` 是告知值，服务端以自己的单调时钟为准：待批准最长 45 秒，批准后会话最长 120 秒。判定有 100 ms 量级周期，不能把网络显示值当精确定时。

## 流程

1. device 以被允许的证书建 `/v1/control`，发 `hello`，收到 `welcome`（role=device），再发 `device.ready`。client 同理。
2. client 发 `device.status` 可看到策略内 device ID。`online` 表示控制连接存在；合成能力只有 `device.ready` 后才出现。不存在的 ID 不披露策略细节。
3. client 发 `session.request`。NAS 要求目标为策略中的 device、在线且已声明 `synthetic.relay`；否则 `unknown_device`/`device_unavailable`。成功时 client 收 `session.pending`，被请求 device 收 `session.requested`，键为服务端 `authorization_id`。
4. 只有被请求 device 可对 `authorization_id` 发 `session.decide`。`approve` 使双方收到同一个 `session.approved`；`deny` 使 client 收 `session.denied`；授权 ID 立即消费，重复决定得到 `unknown_authorization`。待批准不会因连接继续在线而延长。
5. 双方可分别打开一个 `/v1/media?session=<session_id>`。媒体处理要求 mTLS 身份就是该会话的 client/device 且角色匹配，同一侧第二条媒体连接被拒绝关闭。只有一方已经接入时到达的二进制帧被丢弃，不跨连接排队；两端都接入后按原二进制字节转发，限制 256 KiB/消息，不写磁盘。
6. client/device 任一方从控制连接发 `session.stop`。双方收 `session.stopped`（`stop_requested`），媒体通道关闭并从会话表移除。旧 `session_id` 不能再接入媒体；它没有可刷新或重连的令牌。
7. 过期、任一方控制断开、媒体断开、媒体发送端超过有界队列/接收端过慢、证书撤销，都会按对应原因停止会话并释放资源。`overflow` 只终止受限的合成会话，不会阻塞控制连接上其他身份的会话。

当前没有命令队列、没有后台自动重试、没有离线授权、没有跨重启会话恢复，也没有权限续期或“恢复上次会话”消息。P1-D 验证了上述本地路径及若干撤销/轮换/重启场景；P1-E1 才负责 Python SDK 的 ≥100 次重连与 ≥100 次重放或过期操作的全量模拟。

## 媒体与后续范围的界限

`synthetic.relay` 只是不透明字节转发，不能解释为视频流产品协议。它不含逐帧时间戳、旋转协商、关键帧重订阅、内容类型、录制或解码，也没有真实手机生产者。现有本地 AFB1 分帧仍仅供受信本机接收器使用，不是本网络协议。

真实 `capture.snapshot`、`capture.stream`、`ui.action` 尚未设计/实现；将来必须另立版本化契约与独立授权范围，不能把 `synthetic.relay` 授权或现有 P1-C 的 `ui-*` 本地临时标识映射成远程权限。认证终止在 NAS 两段 TLS 上，按 D03 NAS 内存可见明文媒体；本阶段无媒体/密钥材料上传第三方。
