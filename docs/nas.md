# AFDS NAS P1-D 本地底座

版本 0.4.0-dev。**P1-D 只交付本机回环、合成身份的底座，不是可直接交给 AI 远程控制的 NAS，也没有接入真实手机或 Unraid。** 当前唯一可执行的数据权限是 `synthetic.relay` 合成媒体转发；真实截屏、视频编码和 UI 控制没有接入该服务。

实现位于 [afds-nas](../crates/afds-nas)、契约位于 [afds-protocol](../crates/afds-protocol)，线协议见 [P1-D v1 协议](protocol-v1.md)，实测见 [P1-D 验收记录](acceptance/P1-D.md)。

P1-E1 新增同目录的 Python SDK（[用法与边界](../sdk/python/README.md)），仅用标准库实现 v1 客户端，并只对 `synthetic.relay` 做本地模拟批准、重连与重放闭环；它没有改变 NAS 镜像或协议，也不提供真实采集/输入。P1-E1 结果见 [验收记录](acceptance/P1-E1.md)。

## 构建

Dockerfile 为两阶段构建：Rust 1.97.1 bookworm 仅用于编译，运行镜像基于 Debian bookworm-slim，以 UID/GID 65532 运行，仅包含 `afds-nas` 可执行文件与运行时库。两个上游镜像均按已核验的索引摘要固定。最终镜像不包含源码、编译器、测试工具或任何证书/私钥。

普通本地构建：

```powershell
docker build --tag afds-nas:0.4.0-dev .
```

普通 `docker build` 的层元数据包含构建时刻，所以两次干净构建的镜像 ID 可能不同（二进制摘要相同）。需要按字节复核时，固定标签、架构、源码和后使用 OCI 导出：

```powershell
docker buildx build --no-cache --provenance=false --sbom=false `
  --output "type=oci,rewrite-timestamp=true,dest=dist/AFDS-P1-D-docker-0.4.0-dev.tar" `
  --tag afds-nas:0.4.0-dev-reproducible .
docker load --input dist/AFDS-P1-D-docker-0.4.0-dev.tar
```

[Dockerfile](../Dockerfile) 固定 `SOURCE_DATE_EPOCH=1797552000`；`rewrite-timestamp` 把导出层文件时间规范化。相同 amd64 工具链、相同上下文与标签的两次干净导出应得到相同 tar SHA-256，结果见验收记录。该结论不推广到不同 BuildKit 版本或架构。没有推送任何镜像。

## 本地运行与安全约束

示例配置在 [deploy/config.example.json](../deploy/config.example.json)，其中容器内监听 `0.0.0.0:49157`；只有宿主发布显式绑定 `127.0.0.1` 才构成 P1-D 的本地回环边界。真实私网部署属于 E2，另行授权。Docker 宿主准备一个仅含运行所需文件的 `/srv/afds/config` 与 `/srv/afds/logs` 后，官方运行形态为：

```text
docker run -d --name afds-nas \
  --read-only \
  --tmpfs /tmp:rw,noexec,nosuid,nodev,size=16m,mode=1777 \
  --cap-drop=ALL --security-opt no-new-privileges:true \
  --user=65532:65532 --pids-limit=64 --memory=128m --cpus=0.5 \
  --log-driver=none \
  -p 127.0.0.1:49157:49157 \
  --mount type=bind,src=/srv/afds/config,dst=/etc/afds,readonly \
  --mount type=bind,src=/srv/afds/logs,dst=/var/log/afds \
  afds-nas:0.4.0-dev
```

禁止添加 privileged、Docker socket、宿主根目录/宿主网络/宿主 PID，或把端口发布到非可信接口。容器内 `/etc/afds` 只读；服务密钥建议 0400/0600 且属于 UID 65532，组和其他用户不得有权限。`/var/log/afds` 归 65532 且为 0700。不要挂入进程/宿主目录或不相关文件。

本机只验证了 Docker Desktop Linux amd64。真实 Unraid、主机防火墙、路由器转发、UPS 与长期运行没有验证。

## 配置与身份

配置是严格 JSON，拒绝未知字段、重复字段及相对路径。监听地址可配：本机原生运行用 `127.0.0.1:49157`，隔离容器内可用 `0.0.0.0:49157`；端口不能为 0。

| 字段 | 含义 |
|---|---|
| `schema_version` | 必须为整数 1 |
| `listen` | `IP:port`；P1-D 示例和验收只发布到宿主回环 |
| `server_certificate` | 服务端叶子证书 PEM，可含链 |
| `server_private_key` | 服务端私钥 PEM；拒绝组/其他权限位 |
| `client_trust_anchors` | 验证客户端证书链的私有 CA 集合 PEM |
| `identity_policy` | 显式身份/角色/叶子证书指纹允许列表 |
| `log_directory` | 仅本服务状态日志目录 |

`identity_policy` 示例形状如下；指纹是整张客户端叶子证书 DER 的 SHA-256 小写十六进制，不是 CA 指纹或公钥指纹：

```json
{
  "schema_version": 1,
  "identities": [
    {
      "id": "device-lab-01",
      "role": "device",
      "certificates_sha256": ["<64 lowercase hex characters>"]
    },
    {
      "id": "client-lab-01",
      "role": "client",
      "certificates_sha256": ["<64 lowercase hex characters>"]
    }
  ]
}
```

同一身份在轮换窗口可列出多张叶子证书（最多 8 张）。移除旧指纹就是撤销旧证书。指纹需由管理员用可信工具计算并与设备/客户端带外核对；证书必须由 `client_trust_anchors` 信任的 CA 签发并适用于 clientAuth。身份和角色只取自 TLS 握手后的叶子指纹映射，不取自 JSON 自报字段。

P1-D **没有**在线自助配对、二维码、密码或管理 WebUI。配对含义是管理员把带外核对过的证书指纹写入受保护的策略文件；合成 PKI 工具只供本地测试，不能用于真实部署。生产私 CA、证书签发和吊销公告机制未在本工位固化。

## 轮换、撤销和重启

`SIGHUP` 重读同一配置路径及其中引用的证书、信任锚和策略；可用 `docker kill --signal=HUP afds-nas`。只允许热重载安全材料，`listen` 与 `log_directory` 变动会被拒绝并要求重启。重载失败时旧配置继续生效。配置写入应原子替换，避免读到半写文件。

- **轮换重叠：** 给同一身份增加新叶子指纹并重载后，旧、新证书都通过身份检查；现有旧连接不因“仅新增”而断开。一个身份只允许一个控制连接，所以需先结束旧连接或移除旧指纹，才能用新证书建立控制连接。移除旧指纹并重载后，旧证书的新连接和旧连接都会被拒绝/关闭。
- **撤销：** 从允许列表删除身份/指纹并重载，相关控制连接被关闭，待批准请求清除。每条活动媒体连接也按自己实际使用的叶子指纹重验：即使同一身份的另一张证书仍在允许列表、控制连接仍合法，删除“仅媒体所用”的指纹也会以 `stop_reason=revoked` 停掉该会话并关闭媒体。停止/撤销用独立 `watch` 取消信号，不排在满的有界媒体数据队列之后。策略文件是持久的，NAS 或容器重启不会恢复已删除的证书。
- **重启失效：** 授权、待批准、会话 ID、控制/媒体连接全部只存在内存。进程或容器重启会关闭所有连接；旧会话 ID 不能恢复，必须重新建立 TLS 并重新取得本地批准。TLS 1.2 被拒绝，0-RTT 与服务端会话票据被禁用。

## 健康检查与日志

镜像的 `HEALTHCHECK` 执行 `afds-nas healthcheck --socket /tmp/afds/health.sock`。该 Unix socket 位于只属于容器 UID 65532 的临时目录，权限 0600，不经 TCP 发布；检查只说明进程、监听与本地健康线程可响应，**不代表有设备在线或已授权**。主 WSS 端口没有免认证健康路由。

日志写到挂载目录的 `status-YYYY-MM-DD.log`，UTC，目录 0700、文件 0600。内容是固定事件词汇（如 `listener_ready`、`auth_rejected`、`session_approved`、`session_stopped`），没有自由文本接口，因此不会写入请求 ID、身份名、地址、证书、密钥、作用域、操作正文或媒体。启动与跨 UTC 日时删除早于“今天及前六天”的匹配普通日志文件；符号链接、其他名称文件不动。样例运行必须用 `--log-driver=none`，这样 stdout/stderr 不留在 Docker 日志中；若改成其他驱动，容器日志留存需由管理员另行约束。本服务不写媒体文件或数据库。

## 本地合成身份复验

`tools/afds-synthetic-pki` 仅产生一次性测试 CA、服务端/设备/客户端证书和 `policy.json`，**绝不可用于真实部署**；运行镜像不含该工具和任何密钥。

```powershell
cargo run --locked -p afds-synthetic-pki -- "$env:TEMP\afds-p1d-docker-stage\pki"
```

生成后按 [P1-D 验收记录](acceptance/P1-D.md) 的 Docker Desktop 流程把**测试材料**放进独立命名卷、以固定非 Root 参数运行、调用 `tools/docker_probe.py --port 49157 --pki <目录>` 做真实 TLS/WS 闭环。该探针只用 Python 标准库，不是 P1-E SDK。

## 当前未覆盖

- `afds-agent` 仍是没有网络实现的 Android P1-C 能力；手机和真实 NAS 抓包/联调延期。
- 没有 Python SDK、MCP、真实截屏/视频流/UI 控制的网络实现；`capture.*`、`ui.action` 在 v1 解码即被拒绝。
- 没有公网、跨主机、NAT、丢包/高延迟、长期负载、UNRAID 或 arm64 Docker 验证。合成测试仅证明本机底座和约定边界。
- 当前加密提供者为 rustls 0.23.49 的 ring 0.17.14 后端；上游已标注 ring 后端不含后量子密钥交换。改用其他提供者需重新做依赖、构建与安全审查，不作为 P1-D 通过项。RustSec 扫描结果与依赖见 [登记表](dependencies.md)。
