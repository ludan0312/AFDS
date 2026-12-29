# 让 AI 使用 AFDS

前置条件是管理员已完成[首次登记](../docs/enrollment.md)，本机存在该客户端独立的 mcp.json。下面两段可以分别复制给配置助手。只替换本机路径，不把凭据、配对包或截图粘贴进对话。仓库模板不会自动修改已安装的客户端。

## 创建 MCP

```text
请在当前 AI 客户端创建名为 afds 的本地 stdio MCP 服务，先读 docs/mcp.md。使用本机 Python 3.13 或兼容版本的绝对路径，参数为 ["-m","afds_sdk.mcp"]。PYTHONPATH 指向本项目 sdk/python 的绝对路径，AFDS_MCP_CONFIG 指向本客户端专属的已登记 mcp.json 绝对路径。不要把证书内容、配对包或私钥写进 MCP 配置。合并现有配置，不覆盖其他服务。Codex、DSH、本地脚本分别使用自己的身份。验证 initialize、tools/list 和 afds_device_status，不要为验证而启动真实采集或输入。
完成后，在用户明确交代的手机任务范围内全自动处理。手机按策略自动批准。MCP 自动续期、退避及重建会话。不要中途询问是否批准、是否继续或要求用户重试。收到 reassess 时先检查新图再决定，不重发结果不明的写操作。尊重用户停止和权限拒绝。
```

## 创建 Skill

```text
请为当前客户端创建 afds-phone-control 技能。读取 README.md、docs/mcp.md 和 skills/afds/SKILL.md，使用已有技能正文及 frontmatter，按客户端要求安装。它只用于用户明确交代的本人手机任务。
首次配对完成后默认全自动。查询状态，按目标设备启动一次会话，先截图，每次一个动作，再截图核实，自动持续执行到目标达成。MCP 处理掉线、到期、证书续期。reassess 表示已换会话，检查新画面再规划。不要要求用户中途批准 AFDS、重复下指令或回复重试。动作回执不代表画面已改变，禁止自动重放结果不明的写动作。
停止、撤销和隐私拒绝立即生效。只读请求不做写操作。不用 ADB 或 shell 绕过限制，不保存截图或凭据，不输入密码和验证码。任务结束调用 afds_real_session_end，报告结果。
```

也可以直接安装 [skills/afds/SKILL.md](afds/SKILL.md)。

## 工具速查

| MCP 工具 | 用途 |
|---|---|
| `afds_device_status` | 查看手机是否在线与能力 |
| `afds_real_session_start` | 发起真实会话（认证后默认自动批准） |
| `afds_snapshot` | 当前屏幕 PNG |
| `afds_stream` | 1..30 帧受控 PNG 帧流 |
| `afds_act` | 单次 tap/swipe/key/text/launch |
| `afds_real_session_end` | 结束会话、丢弃媒体通道 |

技能只是行为指引，不提供额外权限。实际 scope、黑名单、隐私名单、手动停止由手机 AFDS 和 NAS 强制。
