# 2026-12-29 · 多用户、多设备授权迁移与验收

**线上策略 v2 与三个独立 MCP 进程并发登录通过。** Codex 和 DeepSeek Harness 宿主尚未切换，执行说明见 [Skydive 交接](../handoff-skydive.md)。本轮只查询设备状态，未采集屏幕、发起控制或修改手机。

## 本地实现及测试

v1 认证后可见所有设备。v2 顶层保留 identities，必须同时声明 grants 数组，空数组拒绝全部。每项为客户端和设备身份的明确配对，例如 `{"client":"admin-codex","device":"phone-main"}`。只改镜像不会自动启用 v2。静态模式检查角色和重复配对。托管模式可预声明身份，须在双方实际登记且角色匹配后才生效，注销时应一并清理旧授权。

NAS 在设备列表和申请会话时检查授权，越权与不存在同样返回 unknown_device。策略重载取消失效的等待请求，撤销相关活动会话。保留 TLS 1.3、独立叶证书 pin、同身份单连接、单设备会话互斥。不同用户可同时使用不同授权设备。

WSL Linux musl、临时 PKI、真实 TLS/WebSocket 和模拟设备。库测试 11、session_flow 3、reload_restart 4、tls_identity 2，共 20/20。覆盖两个用户与两台设备、双向越权、同请求 ID、并行合成会话、等待及活动时撤权、互斥、轮换和吊销。格式、Clippy tests -Dwarnings、差异空白检查通过。未验证托管签发与 v2 组合或第二台真机。

## 线上升级

- 从 afds-nas:1.1.3-dev.1 切至 afds-nas:1.1.3-dev.2。手机保持 1.1.3-dev.1。镜像标签为构建标识，Rust 包版本仍为 1.1.3-dev。保留原 LAN 绑定、TCP 49157、资源限制、非 root、只读挂载和容器安全参数。独立签发服务未上线。
- 镜像归档 SHA-256 为 `50f06400cfcda22a7761847d837025fe060b02e6c391094317d142dd06c998ab`，中继二进制两端一致，为 `a17f79dc5cff4e3b75d58137a85320d870abf4ec37a52d389a5cb3bffd5ece33`。隔离预检容器加载 v2，策略摘要和健康检查通过。线上运行 healthy，RestartCount=0。旧容器正常退出。
- 旧配置树、容器参数和原镜像已在 NAS 私有目录备份。迁移后复核 SHA256SUMS、原服务端证书、私钥、客户端信任根及主配置，均一致。策略文件权限 0400、65532:65532。客户端旧连接配置和材料在本机受限目录另行备份。客户端 CA 未更换，新增三个独立 P-256 密钥和 clientAuth 证书，校验链、密钥匹配和指纹唯一性。三个新身份及过渡入口 admin-laptop 目前各仅授权 phone-main。私钥不随策略上传。

## 真实并发验收

同一 Windows 账户分别以 admin-codex、admin-dsh、admin-local 的 mcp.json 启动三个 Python stdio MCP 进程。每套均配置 expected_identity，SDK 在 Welcome 校验返回身份。三个进程均完成 initialize 和 tools/list（6 个工具），同时保持连接，以约 14 秒间隔完成三轮 afds_device_status，9/9 返回唯一设备 phone-main、online=true、ready。期间原管理入口亦可用。NAS 端已建立 TCP 连接数从 2 增至 5，三个测试进程正常退出后回到 2。未观察到身份占用或互踢。

这是三套实际凭据的并发登录验收，不代表两个宿主已完成配置。保留旧管理入口，待宿主切换并核验后安排撤销。静态签发无自动续期，三张证书均在 2027-12-29 UTC 到期。不要在同一个系统账号下假定程序间有强隔离。

## 回滚预案（未执行）

本次基线为 dev.1 与 v1 策略，旧容器 afds-nas-rollback-dev1。NAS 的 AFDS 数据目录下保留 rollback-20261229-acl，含 old.tar、config.tar、container.json、image.json、config.sha256、SHA256SUMS 和两版策略。磁盘备份含敏感材料，仅供管理员使用。

若需回滚，先确认无活动会话，校验本轮 SHA256SUMS，核对当前配置漂移和原身份是否仍可信。停止并改名保留 dev.2。只从已校验的 config.tar 在私有临时目录提取原 config/pki/policy.json，确认 65532:65532 和 0400，在原目录原子替换，随后将备用容器改回 afds-nas 并启动。复核健康、旧管理入口和手机重连。禁止把含新增用户的策略直接改为 v1，否则会扩大权限。若旧身份已泄露或已撤销，不得直接恢复旧策略。客户端配置切换失败时优先仅回退相应客户端。

### 2026-12-29 客户端切换验收（早期记录）

- 配置：Codex 与 DeepSeek Harness 的目标配置已保存；与备份逐行比较，分别仅有一行和两行变更。两个新身份的 expected_identity 及证书、密钥所在私有目录已核对。
- 截至 08:01 UTC：DeepSeek Harness 已正常退出并重开；两次 afds_device_status 查询请求仍在处理中，尚无结果。Codex 当前交接进程尚未重载，状态查询未执行。
- 双宿主并发、各两次状态结果及运行时加载配置差异均未验证，验收未完成。旧入口和证书保留；未撤销 admin-laptop 或修改 NAS 策略。
- 08:02 UTC：DeepSeek Harness 的标准模式会话无 AFDS 工具；改用“AFDS 手机助手”预设的新会话后，轨迹显示两次 afds_device_status 调用，均返回 phone-main、online=true、state=ready。未启动设备控制、截图或点按。此为单宿主结果，不能作为双宿主验收通过。

### 2026-12-29 收尾复核

11:58 UTC，Codex 的 afds_device_status 连续两次返回 phone-main、online=true、ready。11:58 和 12:02 UTC 检查两个实际宿主的 MCP 子进程，分别读取 admin-codex 和 admin-dsh 独立路径，两个控制连接同时处于 ESTABLISHED。桌面 DSH 两次调用取自上述先前记录，未在同一时间窗口重新发起。服务器身份另行签发并验证，见[收尾记录](client-switch-handoff-2026-12-29.md)。
