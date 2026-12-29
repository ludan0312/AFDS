# Skydive 交接 · Codex 和 DeepSeek Harness 切换独立 AFDS 身份

> 后续状态见[收尾验收](acceptance/client-switch-handoff-2026-12-29.md)。下文保留原迁移步骤供复核，不要重复切换。服务器版另用 admin-dsh-server。

2026-12-29 更新。本文取代旧迁移计划。**NAS 已完成迁移，三套证书已签发且并发登录通过。只需切换两个客户端，勿重复签发、重建 NAS、改手机或复用共享配置。** [验收与回滚](acceptance/P0-access-v2.md)。切网提速留到下一版本。

## 1. 核对与备份

在当前 Windows 用户下操作。两处配置目前都指向旧的 AFDS 私有目录下的 mcp-config.json。新配置按下表区分，三个身份目前均只允许 phone-main。

| 用途 | 身份 | 相对 %LOCALAPPDATA% 的配置文件 |
|---|---|---|
| Codex | admin-codex | AFDS\clients\admin-codex\mcp.json |
| DeepSeek Harness | admin-dsh | AFDS\clients\admin-dsh\mcp.json |
| 独立脚本 | admin-local | AFDS\clients\admin-local\mcp.json |

在 AFDS 仓库根目录运行。以下 PowerShell 输出已展开的本机路径，不读取密钥。将输出的绝对路径填入后文对应位置，不要把占位符或环境变量字面量写入配置。

```powershell
$codex = Join-Path $HOME '.codex\config.toml'
$plugin = Join-Path $HOME '.dsh\profiles\desktop\node_modules\@local\dsh-afds-preset'
$dsh = Join-Path (Get-Item -LiteralPath $plugin).Target 'cordis.patch.yml'
$dir = Join-Path $env:LOCALAPPDATA 'AFDS\clients'
$c = Join-Path $dir 'admin-codex\mcp.json'
$d = Join-Path $dir 'admin-dsh\mcp.json'
$python = Join-Path $env:LOCALAPPDATA 'Programs\Python\Python313\python.exe'
$sdk = (Resolve-Path -LiteralPath '.\sdk\python').Path
foreach ($p in @($codex,$dsh,$c,$d,$python,$sdk)) {
  if (!(Test-Path -LiteralPath $p)) { throw "路径不存在 $p" }
  $p
}
$backup = Join-Path $env:LOCALAPPDATA ("AFDS\client-switch-" + (Get-Date -Format yyyyMMdd-HHmmss))
New-Item -ItemType Directory -Path $backup -ErrorAction Stop
Copy-Item -LiteralPath $codex,$dsh -Destination $backup -ErrorAction Stop
```

核对两个 mcp.json 的 expected_identity 与上表一致，certfile、keyfile 位于各自私有目录。不要打印文件内容或把客户端配置、密钥和备份放入仓库。保留旧配置用于过渡。同一个 Windows 账户下的进程仍可能互读文件。

## 2. Codex

编辑上面的 $codex。已核对存在 [mcp_servers.afds] 和 [mcp_servers.afds.env]。现有 Python 3.13 绝对路径、args、PYTHONPATH 和 PYTHONDONTWRITEBYTECODE 均保留，**只替换 env 下的 AFDS_MCP_CONFIG 为 $c 的完整路径**。使用 TOML 单引号避免反斜杠转义。勿重复追加同名表。

```toml
[mcp_servers.afds.env]
AFDS_MCP_CONFIG = '<替换为 $c 输出值>'
```

保存后重新加载 AFDS MCP 或在当前任务保存完毕后重启 Codex。旧进程不会自动获取新环境变量。不要从当前正在执行交接的进程强制结束自己。

## 3. DeepSeek Harness 桌面版

已核对 desktop 下的 @local/dsh-afds-preset 是指向本机工作区的符号链接。编辑 $dsh 指向的源文件一次，不要另建通用 mcp.json、修改 node_modules 副本或覆盖整个 YAML。按 id 定位 mcp-afds，当前约第 136–149 行。保留其他插件、!!js 标签和现有缩进。将 command 改为 $python 的绝对路径，AFDS_MCP_CONFIG 改为 $d 的绝对路径。目标片段如下。

```yaml
- id: mcp-afds
  name: '@deepseek-ai/dsh-mcp-client'
  config:
    serverName: afds
    transport: stdio
    command: '<替换为 $python 输出值>'
    args: ['-m', 'afds_sdk.mcp']
    env:
      PYTHONPATH: '<替换为 $sdk 输出值>'
      AFDS_MCP_CONFIG: '<替换为 $d 输出值>'
    startupTimeoutMs: 30000
    failOnStartupError: true
```

重载对应预设或正常退出并重开 DeepSeek Harness。不要设置全局 AFDS_MCP_CONFIG。每个身份只运行一个连接实例。若同步操作说明，参照仓库 skills/afds/SKILL.md，保留本人停止、隐私拒绝和不重放不确定输入的约束。

## 4. 双宿主验收与收尾

1. 保持两个宿主同时运行，各自调用 afds_device_status 两次。应均看到 phone-main、online=true、state=ready。确认两个宿主实际加载的配置不同。只看 tools/list 不能证明已连 NAS。检查时不要启动真实控制、截图或点按。
2. identity_already_connected 时核对是否错用了同一路径或残留同身份进程，不能抢占其他用户。device_busy 表示同一设备已有请求或会话，等待释放。unknown_device 时核对当前身份授权，勿放宽权限。
3. 将实际双宿主结果追加到验收记录。两端均正常且旧入口不再被依赖后，交由所有者确认撤销 admin-laptop。未确认前不要删除旧证书、改变 NAS 策略或关闭回滚入口。
4. 切换失败只恢复受影响的客户端配置，先比对备份，保留期间其他改动。避免两个程序同时恢复到共享身份。脚本专用 admin-local 不得借给任一宿主。三张证书为静态签发，2027-12-29 UTC 到期，提前安排轮换。
