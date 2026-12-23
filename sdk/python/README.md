# AFDS Python SDK（P1-E2b 采集/控制扩展）

版本 `0.2.0-dev`，针对 AFDS NAS v1 协议。保留 `synthetic.relay`（P1-E1）兼容 API；另新增 `request_real_session` / `open_real_media` 用于**本人逐次批准**的真实会话。后续源码默认请求 `capture.snapshot` + `capture.stream` + `ui.action`；已部署的 versionCode 8 只支持 snapshot+action，向其请求 stream 会因设备未声明能力而不可用，可在 `request_real_session(..., scopes=("capture.snapshot","ui.action"))` 明确只请求旧能力。新增 stdio [MCP 适配器](../../docs/mcp.md)（`python -m afds_sdk.mcp`），仍然没有音频、文件上传或公网功能。运行时只用 Python 3.13 标准库（`ssl`、`socket`、`json`、`secrets`、`base64` 等），不依赖第三方 pip 包。

本工位暂不提供发布打包元数据；把 `sdk/python` 加入 `PYTHONPATH`（或 `sys.path`）后导入 `afds_sdk`。发布打包、类型存根和最终许可声明留到后续发布收口。

## 最小用法

```python
from afds_sdk import NasClient

client = NasClient(
    "127.0.0.1", 49157,
    cafile="/path/to/server-ca.pem",
    certfile="/path/to/client.crt",
    keyfile="/path/to/client.key",
    server_hostname="localhost",
)
client.connect()
try:
    for device in client.device_status():
        print(device.device_id, device.online, device.capabilities)

    pending = client.request_session("device-sim-01")
    session = pending.wait(timeout=50)     # 等设备本人在本地批准；不自动续权

    # 设备侧也应打开同一 session 的媒体后才会有对端转发。
    # 媒体只在内存中有界转发；队列/对端超时会使会话停止。
    with client.open_media(session) as media:
        media.send(b"opaque synthetic bytes")
        # reply = media.recv(timeout=5)

    client.stop_session(session)
finally:
    client.close()
```

`NasClient` 是单线程同步客户端，不是线程安全的。它总是验证私有 CA、服务器证书/主机名并强制 TLS 1.3 mTLS。证书/私钥通过文件路径提供；SDK 不打印、不缓存到磁盘、没有遥测。

## 行为边界

- **不自动重试非幂等操作。** `request_session`、`stop_session` 等失败后不会自动重发；批准 ID/会话 ID 一旦消费或失效，必须由设备/所有者重新授权。`reconnect()` 只丢弃旧连接并重新 TLS/hello，**不会恢复任何旧授权**。
- **协议违规/发送超时后连接不可继续用。** 帧级 `ProtocolError`、帧中途接收超时或发送超时会废弃该连接；调用方须显式关闭/重连，不能把旧连接继续当同步流使用。空闲等待超时不会破坏尚未开始的帧边界，可继续读。
- `request_session(...).wait()` 只会等待这一个 `authorization_id`：设备拒绝抛 `SessionDenied`，45 秒待批准超时抛 `SessionExpired`，其它服务端拒绝抛 `ServerError`（带分类 `code`）；传输丢失抛 `ConnectionClosed`/`TransportError`。网络超时是 `TimeoutError`。
- `open_media(session)` 只是另开一条绑定当前 TLS 身份的二进制 WSS。服务端可能先完成 WebSocket 升级、随后关闭无效/过期会话，所以“升级成功”不代表已授权；必须经过有效批准且同会话双方都接入才可能收到数据。不要把它当确认句柄。
- `sdk/python` 只在 P1-E1 的本地合成设备/客户端验收中使用；真实 RSA/ECDSA 证书由管理员按 [NAS 文档](../../docs/nas.md) 提供，不要把真实私钥写入仓库或聊天。
- `sdk/python` 没有依赖安装脚本、发布 wheel 或 `pyproject.toml`；版本与许可以 P1-G 发布收口为准。本阶段只按仓库内源码路径导入。

P1-E1 的自动化模拟脚本见 [tests/e1_simulation.py](../../tests/e1_simulation.py) 与 [tests/e1_expiry.py](../../tests/e1_expiry.py)，实测记录见 [P1-E1 验收记录](../../docs/acceptance/P1-E1.md)。

## 真实采集/受限控制会话（P1-E2b）

`request_session(...)` 仍是 **仅合成** 的兼容 API，会继续拒绝 `ui.action` 等 scope。真实 scope 必须显式用单独方法请求，且不能在现有手机配置中自动批准：

```python
pending = client.request_real_session("phone-main")  # 默认 capture.snapshot + ui.action
session = pending.wait(timeout=50)                    # 需所有者在手机 WebUI 二次确认
with client.open_real_media(session) as remote:
    png = remote.snapshot(timeout=10)                 # 1..16 MiB PNG，分块重组后才返回
    remote.launch("com.tencent.mobileqq")             # 手机 blocked_packages 黑名单中的包会被拒绝
    remote.tap(600, 1300)
    remote.swipe(600, 2000, 600, 600, 300)
    remote.key("back")                                # 仅 back/home/enter
    remote.text("hello world")                        # 新增：文本输入（ASCII 最可靠）
    remote.key("enter")
    frames = remote.stream(frames=5, interval_ms=500)   # 后续源码：最多 30 帧 PNG 连拍流
client.stop_session(session)
```

真实媒体仍是 `/v1/media?session=...` 的 mTLS/WSS，但二进制消息是手机端解释的 JSON 命令；`synthetic.relay` 仍是原样字节回显、不解析。`RealMediaChannel` 不做自动重试，调用方必须按 `id` 串行等待；超时/错误后需停止会话或重新取得批准，不能重复提交可能非幂等的点击/启动。`snapshot` 是只读的但 SDK 同样不会自动重试。`launch` 可使用任意合法包名，除非它在手机 WebUI 可手动维护的 `blocked_packages` 黑名单中；黑名单是拒绝列表，不默认限制其它应用。`tap/swipe` 不做应用内容识别，也不保证目标页面已加载。真实画面可能含敏感内容：只留在所有者批准的内存/本地，不要写入仓库、日志或上传第三方；SDK 不写媒体文件或遥测。已用该 SDK 在已部署 NAS 与 versionCode 8 手机上真机自验截图/打开 QQ/导航/停止；验证截图已删除，不在仓库保存 QQ 内容。
