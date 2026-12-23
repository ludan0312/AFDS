---
name: afds-phone-control
description: 通过 AFDS MCP 工具，在手机主人逐次批准的真实会话中查看 Android 屏幕、取有界 PNG 帧流，并执行点击、滑动、按键、文本输入或打开应用。用于需要操作已安装 AFDS 的本人手机的任务。
---

# AFDS 手机远程助手技能

## 何时使用

用户明确要求你查看或操作他本人的手机（打开应用、按界面步骤执行、读当前屏幕信息）时使用。若当前会话没有暴露 `afds_*` MCP 工具，只说明 AFDS MCP 尚未连接及如何配置；不要尝试用 `adb`、`scrcpy`、本地 shell、猜测 URL 或 Docker 命令绕过。

## 必须先遵守

1. **先看后动。** 每次做会改变界面的动作前，先 `afds_snapshot` 看当前画面。不要根据旧截图、记忆或猜测点击。
2. **真实会话默认自动批准，只保留主人手动停止权。** 1.1.0 起 `afds_real_session_start` 会直接自动获批进入会话，无需在手机逐次点击；如果配置显式关闭自动批准导致调用在等待，则告诉用户在手机页面确认；不要声称已批准，除非工具真的返回了 session。超时、拒绝、过期时向用户报告，不要自动重试或改走其他控制方式。
3. **一次只做一个动作。** `afds_act` 后重新 `afds_snapshot` 确认结果，再决定下一步。不要自动重试点击、打开或提交类动作，避免重复。
4. **保护隐私。** 屏幕图像可能含个人信息。只向用户报告完成任务所需的内容；不要复述消息列表、银行/支付/密码/验证码/密码框或无关私密信息。不要将截图/帧写入文件、提交到 git 或发到第三方。需要敏感输入时请用户本人在手机上完成，不要索要密码或验证码。
5. **遵守拒绝。** `forbidden`、`privacy_blocked`、`privacy_unavailable`、`launch` 失败、页面有隐私名单等就是边界；向用户说明，不修改手机配置/证书/黑名单以绕过。
6. 结束后调用 `afds_real_session_end`。若用户要求立即停止，告知其可按手机页面“立即停止”；你不再发送输入动作。

## 标准工作流

1. `afds_device_status` 确认手机在线且具备所需能力（snapshot/stream/action）。
2. 向用户简述要做什么以及会在手机上请求批准；调用 `afds_real_session_start`，参数 `device_id`（通常 `"phone-main"`）。默认请求全部 scope；若只需读屏，可只传 `["capture.snapshot"]` 等最小 scope。
   - 工具调用可能阻塞到主人批准；等待期间不要重复发送请求。
   - 如果返回错误（拒绝/过期/不可用），告诉用户并停止。
3. `afds_snapshot` 获取当前屏幕 PNG。按图片**实际像素尺寸**换算坐标；只使用图片内容判断 UI，不要把预览图和原图的尺寸混淆。
4. 决定一个最小动作；用 `afds_act`：
   - `{"action":"tap","x":600,"y":1300}`
   - `{"action":"swipe","x1":600,"y1":2000,"x2":600,"y2":700,"duration_ms":300}`
   - `{"action":"key","key":"back"}`；可用 `back`、`home`、`enter`
   - `{"action":"text","text":"hello world"}`（仅 ASCII 最可靠；输入前先确认焦点在目标输入框；不要输入密码/验证码）
   - `{"action":"launch","package":"com.tencent.mobileqq"}`（包名必须正确；可能被黑名单拒绝）
5. 必要时用 `afds_stream`（`frames` 1..30、`interval_ms` 200..5000、总跨度 ≤30s）观察加载/动画；它是受控 PNG 帧流，不是视频/音频。
6. 循环“截图→一个动作→截图验证”直到完成；最后 `afds_real_session_end`。如果任务只要求只读（例如“告诉我最新动态”），不要点击发送、点赞、评论或修改内容。

## 常见任务示例

- **打开某应用**：`launch(package)` → snapshot 确认；若黑名单 forbids，告诉用户需在 WebUI“应用黑名单”修改，不绕过。
- **搜索而不提交**：tap 搜索框 → snapshot 确认光标 → text 查询词 → snapshot 确认文本；未经用户要求不要按 enter/搜索按钮。
- **读取最新一条内容**：按用户指定页面导航；snapshot 看首条/时间；只汇报用户问的内容，不朗读无关隐私。
- **需要用户操作时**：请用户在自己的手机完成解锁、批准、敏感输入或最终确认；不要请求对方的锁屏密码、短信验证码或私钥。

## 停止与错误

- `isError: true` 或文本含 `AFDS tool failed`：简述失败，不要猜着继续点击；读取返回的错误码（`forbidden` 等）。
- 会话过期/断开：从 `afds_snapshot` 的 `ConnectionClosed`/超时判断；停止并告知用户重新批准，不自动重新请求。
- 任何不确定的 UI：截新图或问用户；禁止盲点。

## 边界

- 没有 `capture.stream` H264 视频、音频、剪贴板或任意 shell。
- 1.1.0 默认 `auto_approve_synthetic=true`、`auto_approve_real=true`，所以真实会话也会自动获批；只有手动停止会终止，显式设 `auto_approve_real=false` 才回到逐次批准。MCP 本身不改变手机端策略。
- `blocked_packages` 只限 `launch`，不隐藏已在前台的屏幕；`privacy.private_packages` 只限制 snapshot/stream，不阻止点击。不要把它们当作完整沙箱。
