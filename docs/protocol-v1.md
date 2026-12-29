# AFDS NAS 控制协议 v1（P1-D 本地合成范围）

`PROTOCOL_VERSION = 1`，版本 0.4.0-dev。该协议只用于本机回环的合成设备与合成客户端；真实手机、真实 NAS、真实采集与输入尚未接入。参考实现是 [afds-protocol](../crates/afds-protocol) 与 [afds-nas](../crates/afds-nas)。

> **P1-E2b 扩展（versionCode 8 已真机自验）；后续扩展为源码，尚未部署/安装。** 本页前半保留 P1-D 合成范围说明；E2b 已部署 `capture.snapshot`、`ui.action`，后续工作区新增 `capture.stream`、`text`、`enter`（E2c 草稿，未安装）。设备声明能力后 client 可请求对应 scope，服务端按设备声明的能力校验。真实 scope **不会**被自动批准；必须由本人在 WebUI 对带 `:r` 标记的待批准请求二次确认。批准后复用同一 `/v1/media` 二进制 opaque relay，手机把客户端的中型 JSON 命令解释为有限的截图/流/输入操作。详细命令见文末。

> **1.1.0 更新：** 上述“真实 scope 不会自动批准”已不再适用于默认配置。`auto_approve_synthetic` 与 `auto_approve_real` 缺省均为 `true`；真实请求也直接自动批准（状态很快 `net-active:<sid>:r`），**默认只保留手动停止**。服务端线协议/scope 校验/黑名单/隐私规则不变。显式设 `auto_approve_real=false` 可恢复逐次本人批准。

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

`unsupported_version`、`already_initialized`、`not_initialized`、`forbidden`、`invalid_request`、`unknown_device`、`device_unavailable`、`device_busy`、`unknown_authorization`、`unknown_session`、`expired`、`identity_already_connected`、`connection_limit`、`too_many_pending`、`overflow`、`internal`。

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
3. client 发 `session.request`。同一设备所有 scope 共用一个待决或活动槽位。NAS 在同一把锁内检查并预留，冲突返回带原 request_id 的 `device_busy`，不排队、不抢占，也不披露持有者。NAS 要求目标为策略中的 device、在线且已声明 `synthetic.relay`；否则 `unknown_device`/`device_unavailable`。成功时 client 收 `session.pending`，被请求 device 收 `session.requested`，键为服务端 `authorization_id`。
4. 只有被请求 device 可对 `authorization_id` 发 `session.decide`。`approve` 使双方收到同一个 `session.approved`；`deny` 使 client 收 `session.denied`；授权 ID 立即消费，重复决定得到 `unknown_authorization`。待批准不会因连接继续在线而延长。
5. 双方可分别打开一个 `/v1/media?session=<session_id>`。媒体处理要求 mTLS 身份就是该会话的 client/device 且角色匹配，同一侧第二条媒体连接被拒绝关闭。只有一方已经接入时到达的二进制帧被丢弃，不跨连接排队；两端都接入后按原二进制字节转发，限制 256 KiB/消息，不写磁盘。
6. client/device 任一方从控制连接发 `session.stop`。双方收 `session.stopped`（`stop_requested`），媒体通道关闭并从会话表移除。旧 `session_id` 不能再接入媒体；它没有可刷新或重连的令牌。
7. 过期、任一方控制断开、媒体断开、媒体发送端超过有界队列/接收端过慢、证书撤销，都会按对应原因停止会话并释放资源。`overflow` 只终止受限的合成会话，不会阻塞控制连接上其他身份的会话。

当前没有命令队列、没有后台自动重试、没有离线授权、没有跨重启会话恢复，也没有权限续期或“恢复上次会话”消息。P1-D 验证了上述本地路径及若干撤销/轮换/重启场景；P1-E1 才负责 Python SDK 的 ≥100 次重连与 ≥100 次重放或过期操作的全量模拟。

## 媒体与后续范围的界限

`synthetic.relay` 只是不透明字节转发，不能解释为视频流产品协议。它不含逐帧时间戳、旋转协商、关键帧重订阅、内容类型、录制或解码，也没有真实手机生产者。现有本地 AFB1 分帧仍仅供受信本机接收器使用，不是本网络协议。

真实 `capture.snapshot`、`capture.stream`、`ui.action` 尚未设计/实现；将来必须另立版本化契约与独立授权范围，不能把 `synthetic.relay` 授权或现有 P1-C 的 `ui-*` 本地临时标识映射成远程权限。认证终止在 NAS 两段 TLS 上，按 D03 NAS 内存可见明文媒体；本阶段无媒体/密钥材料上传第三方。

## P1-E2b 真机采集与受限控制扩展

本扩展仍在 v1 线协议内，不新增控制消息类型。`device.ready` 的手机实现声明三种能力/scope：`synthetic.relay`、`capture.snapshot`、`ui.action`。`session.request.scopes` 必须是设备已声明能力中的非空、不重复子集；手机只接受 `[synthetic.relay]` 的合成回显，或仅由 `capture.snapshot`/`ui.action` 组成的真实 scope 集合（混合 `synthetic.relay` 与真实 scope 会被设备拒绝）。服务端只按能力交集校验，不把合成字节解释成输入；真实含义由手机端在获得对应批准后执行。

**授权：** 即使手机设置了 `auto_approve_synthetic=true`，也只对**精确** `[{synthetic.relay}]` 自动批准。任何真实 scope 请求在手机上保持 `net-pending:<authorization_id>:r`，必须在 WebUI 二次确认批准（或测试脚本调用相同的本地 root 命令）；没有自动批准真实 scope 的配置。批准后状态为 `net-active:<session_id>:r`，停止中为 `net-stopping:<session_id>:r`。拒绝/过期/停止与合成相同。

**媒体命令帧：** 真实 scope 会话批准后，客户端打开 `/v1/media?session=<session_id>`，与设备媒体 WSS 两端都接入后，客户端发送的每条二进制消息是一个 UTF-8 JSON 对象；手机回发的也是二进制消息。对 `synthetic.relay` 仍是纯 opaque 字节回显，不解析命令。NAS 对真实媒体只做原样二进制转发（仍限 256 KiB/消息、队列 16），不知道也不执行这些语义。

客户端命令示例（`id` 为客户端递增的正整数 u64）：

```json
{"id":1,"op":"snapshot"}
{"id":2,"op":"tap","x":600,"y":1300}
{"id":3,"op":"swipe","x1":600,"y1":2000,"x2":600,"y2":600,"duration_ms":300}
{"id":4,"op":"key","key":"back"}
{"id":5,"op":"launch","package":"com.tencent.mobileqq"}
{"id":6,"op":"stream_start","frames":5,"interval_ms":500}
```

- `snapshot` 需要 `capture.snapshot` scope；手机运行系统 `screencap -p`，返回 PNG（1..16 MiB）。因单帧上限，手机把标准 Base64 切成不超过 96 KiB 原文字节的块，发送若干二进制 JSON 帧：`{"id":N,"ok":true,"type":"snapshot","chunk":0,"chunks":K,"total_bytes":S,"data":"<base64>"}`。客户端按 `chunk` 重组、校验 PNG 签名与 `total_bytes`。图像可能含敏感内容，只放在批准会话内存/所有者本地，不写 repo、NAS 日志或手机状态日志。
- `ui.action` 允许：`tap`（坐标 0..20000）；`swipe`（四点 0..20000，`duration_ms` 1..5000）；`key` 仅 `back`（KEYCODE_BACK）或 `home`（KEYCODE_HOME）；`launch` 可打开任意合法包名，但若包名在手机私有 `blocked_packages` 黑名单中则返回 `forbidden`。黑名单默认空，可在 AFDS WebUI 页面内手动编辑保存（配置字段见 [手机网络配置](phone-network.md)）；保存后同一活动会话的下一次 `launch` 立即读取生效，不改变已批准 scope，也不能解除当前会话。
- 尚未部署的后续工作区补充了 `key` 的 `enter`（KEYCODE_ENTER）与 `text`（`{"id":N,"op":"text","text":"hello world"}`）。文本限 1..2048 UTF-8 字节、不能含控制字符（无换行/制表符）；手机经 `/system/bin/input text` 注入，空格按系统命令约定编码为 `%s`，输入目标是当前焦点。Android 的 `input text` 对非 ASCII/输入法的支持受系统版本限制（ASCII 最可靠），需要搜索时须先由坐标点击聚焦输入框，再 `text`+`enter`。该扩展需新手机版本安装后才生效，已部署 versionCode 8 尚不认识 `text`。
- 后续工作区新增 `capture.stream`：`stream_start` 需要该 scope，`frames` 1..30、`interval_ms` 200..5000、总跨度 `(frames-1)*interval_ms` ≤30000ms。手机在每个间隔经系统 `screencap -p` 抓一帧 PNG（≤16 MiB）并按与 snapshot 相同的 Base64 分块发送，帧头 `{"id":N,"ok":true,"type":"stream.frame","frame":i,"frames":K,"chunk":c,"chunks":C,"total_bytes":S,"data":"..."}`，最末 `{"id":N,"ok":true,"type":"stream.end","frames":K}`；SDK 的 `RealMediaChannel.stream(frames, interval_ms)` 会按帧重组并校验每一张 PNG。它是受控的屏幕连拍/低帧率帧流，不是 H264 硬件编码视频，无音频。停止会话会在至多一个间隔内中断未完成流；捕获错误返回 `capture_failed`。
- 每个成功动作/拒绝/错误回一个二进制 JSON，例如 `{"id":2,"ok":true}` 或 `{"id":2,"ok":false,"error":"forbidden"}`。错误词包括 `forbidden`、`invalid`、`capture_failed`、`action_failed`、`privacy_blocked`、`privacy_unavailable`（后两者为后续隐私配置；名单命中时 snapshot/stream 不读取画面，前台无法确定时失败关闭）。命令按收到顺序处理，客户端必须串行等待对应 id；SDK `RealMediaChannel` 不自动重试任何动作，避免重复点击/启动。
- 后续工作区的运行时隐私配置在 `config.json` 的 `privacy` 对象：`private_packages`（截图/帧流前台应用隐私名单）与 `allow_text_input`（关闭后 text 返回 forbidden）。WebUI “隐私配置”通过 `privacy-get` / `privacy-set <base64 JSON>` root CLI 原子保存，字段/包名严格校验；配置在每次 snapshot/stream 帧/text 前重新读取，下一次命令立即生效。
- 手机端在真实会话中调用 `/system/bin/screencap`、`/system/bin/input`、`/system/bin/monkey`；不接受文本、任意 shell、任意路径、坐标注入或包名注入。黑名单在 root-owned `config.json`，默认空；WebUI 通过 root-only 本地 CLI `blocklist-get` / `blocklist-set <base64 JSON>` 读取/原子写入，页面限制每行一个包名、最多 64 个，手机/CLI 再校验 ASCII 包名格式与文件权限。**这是黑名单而非白名单：不在名单内的合法包名都允许 `launch`，所以批准真实 `ui.action` 会话等价于允许打开手机任意应用并操作当前屏幕，必须逐次本人确认。**

**边界：** 已部署的 E2b versionCode 8 只做单张 PNG 截图、点击/滑动/back/home/launch 与黑名单；`capture.stream`、音频、剪贴板、任意应用枚举/文件访问、长按/多指手势、shell 仍不在该部署版本。后续工作区已增加上述 `text`/`enter`/`capture.stream`（受控 PNG 帧流），但仍需重建、安装与真机测试。真实 scope 不因 `auto_connect`/`auto_approve_synthetic` 自动授权；AUTOMATION/验收只可调用与同等本地批准路径，不能绕过。
