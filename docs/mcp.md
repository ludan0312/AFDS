# AFDS MCP / 通用自动化适配器

源码：`sdk/python/afds_sdk/mcp.py`，零第三方依赖，stdio JSON-RPC MCP。只适配既有 SDK 真实会话，不自行批准、不保存截图/帧到磁盘、不提供 shell 或绕过 scope 的工具。

## 认证后自动运行

推荐使用 [在线登记](enrollment.md) 自动生成独立配置。CLI 只需首次私下接收配对包，之后不用将私钥或配对包交给 AI。可直接复制[创建 MCP 和 Skill 的指令](../skills/README.md)。以下是通用 stdio 配置，按所用客户端调整外层字段并替换绝对路径。

```json
{
  "mcpServers": {
    "afds": {
      "command": "/absolute/path/to/python",
      "args": ["-m", "afds_sdk.mcp"],
      "env": {
        "PYTHONPATH": "/absolute/path/to/AFDS/sdk/python",
        "AFDS_MCP_CONFIG": "/private/admin-codex/mcp.json"
      }
    }
  }
}
```

## 启动

旧版离线签发方式可复制 [deploy/mcp-config.example.json](../deploy/mcp-config.example.json) 为所有者本机受限文件，填写 `host`/`port`/`server_hostname` 与私有 CA、管理员客户端证书/私钥路径（个人值不入仓库）。设置 `AFDS_MCP_CONFIG` 后运行：

```text
PYTHONPATH=sdk/python python -m afds_sdk.mcp
```

MCP stdio 每行一个 JSON-RPC 消息，支持 `initialize`、`tools/list`、`tools/call`、`ping`。不要在此进程 stdout 打印调试日志。

## 工具

- `afds_device_status`：列出设备在线/能力。
- `afds_real_session_start`：`device_id`，可选 `scopes`/`timeout`；按手机授权策略建立会话。一个 MCP 进程同时只保持一个真实会话。
- `afds_snapshot`：当前批准会话的单张 PNG（MCP image content）。
- `afds_stream`：`frames` 1..30、`interval_ms` 200..5000、总跨度 ≤30s 的受控 PNG 帧流；MCP 返回多张 image content。不是 H264/音频。
- `afds_act`：单次 `tap`/`swipe`/`key`(back/home/enter)/`text`/`launch`，字段对应 SDK `RealMediaChannel`。文本/launch 的系统/黑名单限制仍适用。
- `afds_real_session_end`：停止真实会话并丢弃媒体通道。

通用 AI 闭环只能是：查询能力 → `afds_real_session_start`（遵从手机策略）→ `afds_snapshot`/`afds_stream` 看状态 → `afds_act` 执行一个已批准动作 → 再观察；不自动重试非幂等动作，不跨会话保存内容。任何真实采集/操作都在已批准的 `capture.snapshot`/`capture.stream`/`ui.action` scope 内。真实画面可能含敏感内容；MCP 主机日志、模型上下文和对话记录由调用方负责，不应写入仓库或第三方。现成的通用 AI 技能见 [skills/afds/SKILL.md](../skills/afds/SKILL.md)，创建提示词见 [skills/README.md](../skills/README.md)。

> **1.1.0 默认授权：** 手机端默认 `auto_approve_real=true`；`afds_real_session_start` 会直接获批进入会话，不需要手机逐次确认。所有者只在需要时手动停止。MCP 自身仍不会绕过手机认证/scope/隐私规则，也不能自动恢复已停止的会话。

## 独立身份迁移

服务器版 DeepSeek Harness 使用独立的 `admin-dsh-server`。该身份的离线工具支持在 v1.1.3-dev.2 标签之后加入。请在服务器侧使用更新后的 tools/client_identity.py，按下方同一流程 request 和 finish，将身份替换为 admin-dsh-server。私有配置根目录必须位于代码仓库之外。策略 v2 还需按授权范围添加 grants，例如 `{"client":"admin-dsh-server","device":"phone-main"}`。桌面版继续使用 admin-dsh。

本节为旧式离线登记方案，不具备托管续期。新部署请使用上方在线登记。

1. 经所有者批准后，先在仓库外受限位置备份 NAS 策略、各客户端当前有效配置和凭据。确认有可回滚的管理通道。以下命令只处理离线文件，不访问 NAS。需要本地 OpenSSL CLI，Windows 可使用 Git 自带版本。SDK 运行时仍只用标准库。
2. 分别在 DSH、Codex 和脚本所在的受信账户下生成独立密钥。身份依次为 admin-dsh、admin-codex、admin-local。以下以 Codex 为例，目录须在仓库外并限制 Windows ACL，同一 Windows 账户下的不同程序仍有可能互读文件。

```powershell
$root = Join-Path $env:LOCALAPPDATA 'AFDS/clients'
python tools/client_identity.py request admin-codex --root $root
```

3. 只把对应目录中的 client.csr 交给受信签发者。由现有客户端 CA 核验申请者与身份并签发 clientAuth 叶证书，存为 client.crt。禁止把 CA 私钥分发给客户端。准备私有模板，填写主机、端口、服务器 CA 绝对路径和 server_hostname。下例 client-ca.pem 为签发客户端证书的 CA 公钥证书。

```powershell
python tools/client_identity.py finish admin-codex --root $root --client-ca "$root/client-ca.pem" --template "$root/template.json"
```

4. 工具验证证书链、客户端用途和密钥匹配，生成独立 mcp.json 与 policy-entry.json，拒绝覆盖。只将三个 policy-entry.json 中的对象追加到 NAS 策略 identities 数组，保持 phone-main 与回滚入口不变。检查身份及 SHA-256 叶证书 pin 唯一，按原子替换与 SIGHUP 流程重载。每个 MCP 进程分别设置 AFDS_MCP_CONFIG 指向自己的文件。SDK 脚本也可用 afds_sdk.mcp.client_from_config 读取 admin-local 配置。expected_identity 与 NAS welcome 不符会断开。
5. 验证三个身份可同时查询状态，同一设备冲突返回 device_busy。完成切换后撤销旧共享 pin 并重载。轮换单个身份时先加入其新 pin，验证后仅撤掉旧 pin。失败时恢复备份策略并重载，再恢复客户端配置，避免同时使用同一身份。密钥泄露时不得恢复已泄露 pin。

## 恢复契约

MCP 单次调用最多尝试 5 次，间隔 0.5、1、2、4 秒，另外计入网络和等待批准的超时。短暂离线或空能力返回 briefly_unavailable 与 retry_after_ms。device_busy 表示手机被占用，identity_already_connected 表示同身份冲突。每个 MCP 实例只维护一个任务。底层 NasClient 仍由调用方显式管理会话。

120 秒期限不延长。调用时剩余估计不足 2 秒或失联时，按原设备和原 scope 建新会话，先取一张新图。若原授权没有 capture.snapshot 则终止恢复，绝不自行扩大 scope。reassess 表示仅返回新图，需要重新判断。previous_result 为 unknown 时旧动作结果未知，为 not_sent 时未发送。不得盲目补发。dispatched 只说明已下发。明确停止、撤销或拒绝后停止该流程。locally_closed_stop_unconfirmed 表示本地已关闭但未收到服务端确认，不会自动重连。
