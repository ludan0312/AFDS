# AFDS MCP / 通用自动化适配器

源码：`sdk/python/afds_sdk/mcp.py`，零第三方依赖，stdio JSON-RPC MCP。只适配既有 SDK 真实会话，不自行批准、不保存截图/帧到磁盘、不提供 shell 或绕过 scope 的工具。

## 启动

复制 [deploy/mcp-config.example.json](../deploy/mcp-config.example.json) 为所有者本机受限文件，填写 `host`/`port`/`server_hostname` 与私有 CA、管理员客户端证书/私钥路径（个人值不入仓库）。设置 `AFDS_MCP_CONFIG` 后运行：

```text
PYTHONPATH=sdk/python python -m afds_sdk.mcp
```

MCP stdio 每行一个 JSON-RPC 消息，支持 `initialize`、`tools/list`、`tools/call`、`ping`。不要在此进程 stdout 打印调试日志。

## 工具

- `afds_device_status`：列出设备在线/能力。
- `afds_real_session_start`：`device_id`，可选 `scopes`/`timeout`；发起真实会话并等待**手机 WebUI 本人逐次批准**，无自动批准。一个 MCP 进程同时只保持一个真实会话。
- `afds_snapshot`：当前批准会话的单张 PNG（MCP image content）。
- `afds_stream`：`frames` 1..30、`interval_ms` 200..5000、总跨度 ≤30s 的受控 PNG 帧流；MCP 返回多张 image content。不是 H264/音频。
- `afds_act`：单次 `tap`/`swipe`/`key`(back/home/enter)/`text`/`launch`，字段对应 SDK `RealMediaChannel`。文本/launch 的系统/黑名单限制仍适用。
- `afds_real_session_end`：停止真实会话并丢弃媒体通道。

通用 AI 闭环只能是：查询能力 → `afds_real_session_start`（由所有者手机上批准）→ `afds_snapshot`/`afds_stream` 看状态 → `afds_act` 执行一个已批准动作 → 再观察；不自动重试非幂等动作，不跨会话保存内容。任何真实采集/操作都在已批准的 `capture.snapshot`/`capture.stream`/`ui.action` scope 内。真实画面可能含敏感内容；MCP 主机日志、模型上下文和对话记录由调用方负责，不应写入仓库或第三方。现成的通用 AI 技能见 [skills/afds/SKILL.md](../skills/afds/SKILL.md)，创建提示词见 [skills/README.md](../skills/README.md)。

> **1.1.0 默认授权：** 手机端默认 `auto_approve_real=true`；`afds_real_session_start` 会直接获批进入会话，不需要手机逐次确认。所有者只在需要时手动停止。MCP 自身仍不会绕过手机认证/scope/隐私规则，也不能自动恢复已停止的会话。
