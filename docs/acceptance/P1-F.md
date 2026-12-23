# P1-F 隐私与可靠性加固自验 · 2026-12-23

> **1.1.0 授权模式变更：** 所有者随后明确指示全部功能默认自动授权，只保留手动停止权；本记录中“需逐次批准”的描述为 1.0.0 及可选手动模式的历史证据，当前默认见 [CHANGELOG](../../CHANGELOG.md)。

**状态：实现方自验完成（待所有者确认）；范围是已记录的本地/真机检查，不等于对抗性公网审计。**

- **逐次授权：** 真机真实会话先进入 `net-pending:<auth>:r`，经本人本地 owner 决定后 `net-active:<sid>:r`；`auto_approve_synthetic=true` 时真实请求仍不会自动批准。截图/帧流/text 缺失 scope 返回 `forbidden`。
- **隐私开关：** 真机设置 `private_packages=[QQ]` 后 snapshot 返回 `device:privacy_blocked`；设置 `allow_text_input=false` 后 text 返回 `device:forbidden`；随后恢复默认。若名单非空但前台无法确定，失败关闭为 `privacy_unavailable`。不声称密码框识别或阻止已获取媒体。
- **文案/授权边界：** 真实请求页面以 `:r` 显示真实屏幕/控制警告；批准需 `isTrusted` 两连击；黑名单只阻止 launch，不能限制当前屏幕截图/输入；文档/验收不含 QQ 正文、个人域名/IP、ADB 序列号、私钥。
- **无媒体残留：** 临时验收截图/帧保留仅在所有者本机受限目录，查看后整目录删除；仓库内无图片；NAS/手机状态日志不记媒体；真实会话结束后 `net-online`，`net-stop-session` 返回 accepted 且客户端收到 `session.stopped stop_requested`；最终 `halt` 后无 afds-agent 进程、`net-stopped`、NAS `phone-main offline`。
- **可靠性回归：** TLS 负向（无证书/错 CA/错主机名/未 pin/仅 TLS1.2）、真实 45s 过期、心跳断链、自动重连新 TLS 不恢复旧会话、非法坐标/scope/text 拒绝、黑名单/隐私配置原子写入 `0600` 且保留字段；重复决定/停止幂等。`cargo-audit` 为零漏洞；发布版构建通过 Android Clippy -Dwarnings 与旧 musl 模拟。
- **残余风险：** root/ADB 可绕过手机策略；黑名单/隐私名单需正确配置，默认空不提供应用隔离；NAS 内存可读真实媒体（D03）；未做恶意客户端 DoS、长时间弱网、公网渗透、其他 ROM 或未来 Android 兼容验证。`allow_text_input` 仅开关 `ui.action` 文本命令，不是键盘输入/剪贴板隔离。
