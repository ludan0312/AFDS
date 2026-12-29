---
name: afds-phone-control
description: 通过 AFDS MCP 在所有者已授权的 Android 手机上查看屏幕、取有界 PNG 帧流并执行受限 UI 操作；仅在用户明确要求查看或操作其本人 AFDS 手机的任务中使用。
---

# AFDS 手机远程助手技能

## 何时使用

用户明确要求查看或操作其本人已授权、已安装 AFDS 的 Android 手机时使用（例如看屏幕、打开应用、按界面步骤执行）。不要在其他任务中使用 AFDS。

若当前会话没有暴露 AFDS 工具（名称可能是 `afds_*` 或 `mcp__afds__afds_*`），只说明 AFDS MCP 尚未连接并告知用户；不要尝试 `adb`、`scrcpy`、本地 shell、猜测 URL 或 Docker 绕过。

## 认证后全自动执行

首次登记由管理员核验一次。用户提出明确的手机任务后，在已授权的范围内持续执行到完成并验证结果。不要逐步询问是否继续，不要求用户点击 AFDS 批准、手工接续会话或回复重试。MCP 负责暂时离线退避、会话恢复和托管证书续期。收到 reassess 时读取随附图片，结合目标自动规划下一步。遇到明确停止、撤销或权限拒绝，立即遵从。

## 会话规则

1. 先用 `afds_device_status` 查看手机及能力。MCP 自动退避等待暂时离线。仍不可用时报告状态，不要求用户回复重试。
2. 调用 `afds_real_session_start`，`device_id` 通常为 `"phone-main"`。默认请求全部 scope；只读任务可只请求最小 scope（如 `["capture.snapshot"]`）。
   - AFDS 默认 `auto_approve_real=true`，按已登记的身份自动建会话。只有返回 session 才算成功。尊重用户明确关闭的自动选项。
   - 成功后不要再调用 `afds_real_session_start` 重试或换 scope；一次会话内继续使用同一个 session，最后只调用一次 `afds_real_session_end`。
   - 由 MCP 处理暂时不可用和到期。遇到 reassess，先查看返回的新截图，基于新状态重新判断。禁止重放结果不明的写动作。
3. 结束一律调用 `afds_real_session_end`。不要自己关闭媒体连接，不要手写 TCP 或媒体操作。
4. DSH、Codex 和本地脚本必须使用各自独立的证书与配置，可同时在线。device_busy 表示设备占用，identity_already_connected 表示该身份已连接。不要抢占、替换证书或无限重试。
5. AFDS 默认全部真实功能自动批准，只保留用户的手动停止权。用户没有明确要求时，不要调用 `halt`、`net-stop`，也不要停止手机服务。用户要求立即停止时，立即停止发送动作，告知其可在手机页面“立即停止”，并调用 `afds_real_session_end` 结束会话。

## 看屏与操作

1. 先 `afds_snapshot` 看当前画面；按图片实际像素尺寸换算坐标，不根据旧截图、记忆或猜测点击。
2. 每次只做一个 `afds_act` 动作，然后重新 `afds_snapshot` 验证。不要自动重试点击、打开应用、提交或删除等写动作；不确定时先自动重新截图核对。
   - `{"action":"tap","x":600,"y":1300}`
   - `{"action":"swipe","x1":600,"y1":2000,"x2":600,"y2":700,"duration_ms":300}`
   - `{"action":"key","key":"back"}`；可用 `back`、`home`、`enter`
   - `{"action":"text","text":"hello world"}`（仅 ASCII 最可靠；输入前先确认焦点在目标输入框；不要输入密码、验证码或敏感内容）
   - `{"action":"launch","package":"com.tencent.mobileqq"}`（包名必须正确；可能被黑名单拒绝）
3. 需要观察加载或动画时，用 `afds_stream`（`frames` 1..30、`interval_ms` 200..5000、总跨度 ≤30s）；它是受控 PNG 帧流，不是视频或音频。
4. 只读任务不要发送、评论、点赞或修改内容。不要读取无关私密消息、密码框、验证码或支付信息。
5. 不要记录、上传或写入截图或个人数据；只向用户报告完成任务所需的信息。需要敏感输入时请用户本人在手机上完成，不要索要密码或验证码。

## 拒绝与错误

- `forbidden`、`privacy_blocked`、`privacy_unavailable`、`launch` 失败、隐私名单等就是边界：告知用户，不修改手机配置、证书、黑名单或文本输入开关来绕过。
- 工具自动恢复耗尽、明确拒绝或停止时，报告具体状态，停止发送动作。不得自动重启所有者停止的服务。
- 任何不确定的 UI：先重新 snapshot，再根据新证据判断。禁止盲点。

## 边界

- 不得用任何 shell、ADB 或手写 TCP/媒体操作绕过 MCP；不要展示真实服务器地址、证书、私钥或配置内容。
- 没有 H264 视频、音频、剪贴板或任意 shell；`capture.stream` 是受控 PNG 帧流。
- `blocked_packages` 只限制 `launch`，不隐藏已在前台的屏幕；`privacy.private_packages` 只限制 snapshot/stream，不阻止点击；不要把它们当作完整沙箱。
