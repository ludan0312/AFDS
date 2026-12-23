# AFDS AI Skill 与创建提示词

## 用法 A：直接安装现成技能

把 `skills/afds/` 整个目录复制到你使用的 AI 技能/Skills 目录（支持 `SKILL.md` 的客户端通常放 `.agents/skills/` 或客户端指定的目录）。技能名：`afds-phone-control`。

技能前置条件：

1. AFDS MCP 已在该 AI 客户端注册并启动（见 [MCP 文档](../docs/mcp.md)）。
2. 手机 AFDS 服务在线；1.1.0 默认全部真实功能自动批准，你只需要保留手动停止权（显式关闭自动字段时才回到手机逐次确认）。
3. 不要把你的真实证书/私钥/服务器地址写进技能或聊天记录；它们只放你自己的本机受限配置。

## 用法 B：把下面提示词发给通用 AI，让它创建/适配技能

```text
请为我的 MCP 客户端创建一个名为 afds-phone-control 的技能（SKILL.md，含 name/description frontmatter），用于通过 AFDS MCP 工具操作我本人已授权的 Android 手机。
先读取本仓库的 README.md、docs/mcp.md、skills/afds/SKILL.md。将其中工作流和安全规则完整保留：
- 开始前 afds_device_status；真实会话用 afds_real_session_start。1.1.0 默认在手机端自动批准，直接使用返回的会话；若工具在等待，告诉我在手机上处理，绝不绕过或伪造批准。
- 先 afds_snapshot 看当前画面，再每次只做一个 afds_act 动作，之后重新 snapshot 验证；不自动重试点击/打开/提交。
- 可用动作 tap/swipe/key(back/home/enter)/text/launch；text 不输入密码、验证码或敏感内容；不要用 adb/shell 绕过 MCP。
- privacy_blocked/privacy_unavailable/forbidden 是边界，停止并告知我，不修改黑名单/隐私配置绕过。
- 不复习无关私密消息，不落盘截图，不上传第三方；结束调用 afds_real_session_end。
- 只读任务（例如读取当前页面首条内容）不做发送/点赞/评论等写操作。
请生成适配本客户端格式的技能文件，不要添加隐藏的自动批准、自动重试、文件保存或额外权限。
```

## 工具速查

| MCP 工具 | 用途 |
|---|---|
| `afds_device_status` | 查看手机是否在线与能力 |
| `afds_real_session_start` | 发起真实会话（需手机主人逐次批准） |
| `afds_snapshot` | 当前屏幕 PNG |
| `afds_stream` | 1..30 帧受控 PNG 帧流 |
| `afds_act` | 单次 tap/swipe/key/text/launch |
| `afds_real_session_end` | 结束会话、丢弃媒体通道 |

技能只是行为指引，不提供额外权限。实际 scope、黑名单、隐私名单、手动停止由手机 AFDS 和 NAS 强制。
