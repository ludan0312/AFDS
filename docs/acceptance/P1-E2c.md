# P1-E2c 帧流、文本输入、隐私配置与 MCP 自验记录 · 2026-12-23

**状态：真机自验完成（待所有者确认）；P1-F/P1-G 正式发布收口仍未完成。**

- 版本：workspace/SDK `0.6.0-dev` / `0.3.0-dev`；Android `version=0.6.0-dev`, `versionCode=9`；最终 ZIP `dist/AFDS-0.6.0-dev-arm64.zip` 1,517,296 字节，SHA-256 `90f6652007b786e560bcda24049a37a1b5624c3165dc26d5e7983c20bd735d8`；手机 agent SHA-256 `56367f57…c2ada8`。
- 已部署 Unraid：`afds-nas:0.6.0-dev-e2c-local`（镜像 ID `sha256:cd250b11…4e744`，容器 ID `a57021f1…3f252`，healthy；NAS 二进制 SHA-256 `3b6910de…0d34d8`）；保留旧 0.4/0.5 镜像。手机已安装 versionCode 9 并重启自动上线，NAS capabilities = `synthetic.relay, capture.snapshot, capture.stream, ui.action`。
- **capture.stream 真机：** 真实会话批准后 `RealMediaChannel.stream(frames=3, interval_ms=300)` 返回 3 个合法 PNG（1,373,287 / 1,405,721 / 1,387,599 字节），每帧签名校验通过；实现为有界 PNG 连拍帧流（非 H264/音频），最多 30 帧、间隔 200..5000ms、总跨度 ≤30s。
- **文本输入真机：** `ui.action` 扩展 `text`/`key("enter")`；在 QQ 搜索框（仅注入、不提交）输入 `afds e2c`，截图确认文本与空格正确显示。文本限 1..2048 UTF-8 字节、拒控制字符；非 ASCII 受 Android `input text` 限制，真机只验证了 ASCII/空格。
- **隐私配置真机：** `privacy.private_packages=["com.tencent.mobileqq"]` 且 `allow_text_input=false` 时，snapshot 返回 `device:privacy_blocked`、text 返回 `device:forbidden`；会话仍正常停止到 net-online。测试后恢复 `private_packages=[]`、`allow_text_input=true`。WebUI 新增隐私设置区（Node mock 覆盖；本次页面真机保存未重新点击）。
- **MCP 真机端到端：** 以私有临时配置启动 `python -m afds_sdk.mcp`（stdio），`initialize` 返回 `afds-mcp 0.3.0-dev`，`tools/list` 6 个工具；`afds_device_status` 成功；`afds_real_session_start` 先出现 `net-pending:<auth>:r`，由手机本地 owner CLI 批准后成功；`afds_snapshot` 返回 text+image，`afds_stream(frames=2)` 返回 text+2 images，`afds_real_session_end` 成功，进程正常 EOF 退出且 stderr 为空。没有自动批准、没有 MCP 自动重试。临时 MCP 配置/截图/遥测目录已删除，测试内容不入库。
- **回归：** 本轮隐私/持久化集成测试通过；Node WebUI/pad/network UI 通过；Python 25 项通过；Android `tools/module.py` 构建/Clippy/既有模拟全部通过；此前 capture.stream/text 协议与网络测试通过。真机最终已 `halt`：手机 `stopped`/`net-stopped`、无 AFDS 进程，NAS 离线；blocked_packages=[]，隐私配置恢复安全但空名单默认（未配置私有名单时截图不阻断）。安装暂存目录与本地临时图片已删除。
- **仍未做：** P1-F 权限/异常退出/无残留/日志遥测的正式加固与故障注入矩阵、公网可靠性验收；P1-G 最终许可证原文/归集、正式版本去掉 `-dev`、签名发布包/校验清单/回滚包与发布说明。因此不能标记总目标完成；手机改回停止状态。
