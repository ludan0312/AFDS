# P1-D 本地底座与容器自审记录 · 2026-12-23

**结论：LOCAL / SIMULATED PASS；所有者已确认本阶段本地成果并指示继续 P1-E1（2026-12-23）。** 版本 0.4.0-dev。受测实现提交 `626cb80`（含初版 `aa74150` 与独立审查修复），此前 P1-C 提示文案修正为 `1107f95`。本轮只在本机、回环、合成身份和 Docker Desktop Linux amd64 上验证。**未连接或部署到真实 NAS/Unraid、手机、路由器；P1-D 范围没有真实采集、输入、Python SDK 或 MCP，P1-E1 的本地 SDK 是后续独立工位。**

## 交付物

| 对象 | 实测结果 |
|---|---|
| 可复现 OCI 镜像归档 | `dist/AFDS-P1-D-docker-0.4.0-dev.tar`，31,432,192 字节，SHA-256 `22c38b2627b0bec28cabde4a9b5d806aae203dc8eb770b475cf79ed4eba5cfb8` |
| 归档内 manifest / config 摘要 | `sha256:a6f46827c362b90dfe7a860a48f4e12add89f4c2a5dbcb728500dfd263e38d1d` / `sha256:81d9136d35dca3d7fb995677951504bfee28d7cfe13f89e1f462407ba113e981` |
| 载入后本地镜像 | `afds-nas:0.4.0-dev-reproducible`，Created `2026-12-18T00:00:00Z`，Linux amd64，UID/GID 65532 |
| 最终运行二进制 | `/usr/local/bin/afds-nas`，4,079,312 字节；SHA-256 `76f936c15489fcc2c09534dc4052be0dc3cd30b43a8ac4130934ae13e6ab206a`，权限 0555，`version` 输出 `afds-nas 0.4.0-dev` |
| Android 0.4 本地重建包 | `dist/AFDS-0.4.0-dev-arm64.zip`，262,489 字节，SHA-256 `048732d9efa0aede7e33c40f4be002b248b99df43ec441e5e2640ac86a8c33aa`；仅修正时限提示与版本/文档，不宣称真机重测 |
| 原 P1-C 真机验证包 | 仍保留 `dist/AFDS-0.3.0-dev-arm64.zip`，262,508 字节，SHA-256 `1d79b09c1cc87a0d2378fe55f604831d411d91241f2f0f8e8b990ecba2af30de`，未被覆盖 |

归档在 `dist/` 属被忽略的本机产物；没有推送 registry。运行二进制大小由最终镜像 `sha256sum` 校验，不把归档大小或镜像层大小混作二进制大小。

## 主机与 Linux 合成测试

环境：Windows 主机 Git、Rust/Cargo 1.97.1、Python 3.13.13、Node 24.19.0；Linux 使用固定 `rust:1.97.1-bookworm` 容器的独立 Linux target volume，Cargo `--locked`。

```text
python tools/verify.py                         exit 0
cargo fmt --all --check                        exit 0
cargo clippy --workspace --all-targets --locked -- -D warnings   (Linux) exit 0
cargo test --locked -p afds-protocol -p afds-nas                   (Linux) exit 0
cargo audit --file Cargo.lock                  exit 0，0 漏洞/0 警告
python tools/module.py                         exit 0，重建 ZIP 摘要见交付物
```

- `verify.py`：Windows 上 Rust 主机检查通过；`afds-core` 2 项、协议 4 项、`afds-nas` 跨平台单元 8 项（Windows 不编译 Unix 服务实现）、Python 10 项，格式/Clippy/冻结构建/探针交叉编译通过。
- Linux `afds-protocol` 4 项 + `afds-nas` 库 10 项 + 三个集成测试二进制 4+2+2=8 项，共 **22 项通过**。其中包含额外独立审查后的媒体撤销、满队列取消、控制 connection_id 绑定单测。
- `module.py`：Android 0.4.0-dev 重建/ELF 检查、Node WebUI 与 pad 回归（新增待批准提示必须为 45 秒断言）、WSL Linux 60 步与拒绝路径、生命周期/卸载脚本、ZIP 两次一致性通过。它只支持 P1-A/B/C 原有 Android 本地能力，**不是网络联调或新真机验收**。
- 没有重跑真机 P1-A/B/C 整套，不把本地回归当作设备证据。

## 本地合成协议与安全测试

Linux Rust 测试用真实进程、真实 TLS socket、真实 WebSocket（非 mock 握手）运行合成 PKI。证书由仅开发用的 `afds-synthetic-pki` 用 rcgen 临时生成；测试私钥不进入仓库/镜像。

| 风险面 | 已通过的实际断言 |
|---|---|
| TLS/mTLS 身份 | 协商 TLS 1.3；仅 TLS 1.2 的客户端被拒绝；无证书、外国 CA、同受信 CA 但未入 pin 的证书均不能建立应用连接；正确角色/叶子证书握手成功且能完成 hello |
| 消息严格性 | 字段顺序无关于严格 JSON；未知字段、重复键、错误类型、错误版本、未知消息、越界标识符被拒；非 hello 先发、重复 hello、错误角色、重复身份连接均有预期分类与关闭行为 |
| 合成会话与绑线 | 设备上线/状态；请求只接受 `synthetic.relay`，真实 scope 不被解码；仅目标设备批准；批准/拒绝/再决定分类；双 mTLS 控制 + 双媒体 WSS 按同 identity/session 绑定，双向二进制转发成功；其他已认证设备不能拼线；同侧重复媒体被拒且不破坏已有连接 |
| 停止与释放 | 任一方 `session.stop` 双端收到 `stop_requested`、两条媒体关闭、旧 session_id 重接被拒；`stop_session` 单测证明满媒体数据队列时独立 watch 取消仍送达且数据 sender 关闭；慢消费者/满队列路径以 `overflow` 停止该会话 |
| 轮换/撤销 | 同身份添加新 pin 并 SIGHUP，旧控制/旧会话保持；关闭旧连接后用新证书重新批准成功；移除旧 pin 后旧证书不能握手；仅移除活动媒体使用的第二张 pin、保留控制所用 pin 时，该媒体转发的会话仍被判定 `revoked` 并双端停止；移除客户端身份会关闭控制并撤销活动会话；重启不恢复撤销 |
| 重启失效 | 杀进程并重启后旧控制连接断开，旧 session_id 媒体连接被拒，必须重新建立 TLS 并重新批准才会产生新会话 ID |
| 无效重载 | 破坏策略文件后 SIGHUP 记 `config_reload_rejected`，原有效连接可继续状态查询；重载不更改监听/日志目录 |
| 日志与隐私 | 日志只含固定事件词汇；请求 ID canary、身份名、scope 名称、转发正文、PEM 字样均未出现在日志中；日志文件/目录权限 0600/0700（Linux 实测）；保留期单测覆盖今天与过去六天保留、第七天前删除、忽略无关文件和符号链接 |
| 健康检查 | 进程健康 socket 检查成功；最终容器 Docker HEALTHCHECK 为 `healthy`，`RestartCount=0` |

协议细节、状态机和限制以 [协议 v1](../protocol-v1.md)、[NAS 说明](../nas.md) 为准。本工位未声称 E1 的 ≥100 次重连/重放压力与 Python SDK 已做；`capture.*`、`ui.action` 明确未实现。

## Docker 构建、确定性与运行

1. 最初本机 `docker info` 找不到 `desktop-linux` 管道；启动 Docker Desktop 后 Linux 引擎 29.4.1/BuildKit v0.29.0 可用。基础镜像按索引摘要固定并已拉取本地。
2. `docker build --no-cache -t afds-nas:0.4.0-dev .` 成功。首次直接用普通 build 做两次干净构建时，镜像层与镜像 ID 因构建/文件时间变化而不同，但最终二进制摘要一致。因此不把普通 `docker build` 的 ID 稳定性写成通过。
3. 改用 [nas 文档](../nas.md) 中 `buildx --output type=oci,rewrite-timestamp=true` 命令（`SOURCE_DATE_EPOCH=1797552000`，关闭 provenance/SBOM 元数据）连续两次 `--no-cache`、相同 tag、相同 amd64 上下文，得到同一 tar SHA-256 `22c38b26…cfb8`；`docker load` 后 manifest/config 摘要一致、Created 固定。可重复范围限于该固定工具链/架构/输入/标签与导出方式，不外推到多架构或其它 BuildKit。
4. 构建上下文排除 `docs/tests/android-module/deploy/`、Python、target、dist、Git 与所有 Markdown、私有扩展数据；运行阶段只 `COPY` 最终二进制，编译器与开发工具不进入镜像。
5. 最终归档以**不可写根、非 Root、无特权**方式实际启动，仅绑定宿主 `127.0.0.1:49157`。Docker inspect 实测：`User=65532:65532`、`ReadonlyRootfs=true`、`CapDrop=["ALL"]`、`CapAdd=null`、`Privileged=false`、`no-new-privileges:true`、`PidsLimit=64`、内存 128 MiB、0.5 CPU、`LogDriver=none`；仅两个专用命名卷 `afds-p1d-secrets-test:/etc/afds:ro` 与 `afds-p1d-logs-test:/var/log/afds`，无 Docker socket/宿主根挂载。容器内进程 `docker top` 以前台 `afds-nas serve` 运行。
6. 用仅临时生成的合成 PKI 运行 `tools/docker_probe.py`，退出 0：

   ```text
   DOCKER PROBE PASS: TLS1.3 mTLS, rejected identities, bound relay, stop, no stale session reuse
   ```

   该探针只用 Python 标准库，经宿主回环与运行中的容器完成：真实 TLS 1.3/拒绝身份验证、设备/客户端控制 WSS、合成批准、双媒体 WSS 转发、停止、旧会话拒绝。其错误判定只接受实际 TLS/HTTP/传输关闭，**不再把 socket 超时当作关闭或拒绝**。
7. 镜像内以非 Root 做文件和进程检查：`/src` 不存在、无测试/生产 key 文件名、`/etc/afds` 空目录；运行时只通过只读卷提供配置。app 状态日志命名卷中只有固定事件（启动/监听、4 个拒绝身份、控制连接、pending/approved/stopped、断开），文件 0600、目录 0700；`docker logs` 对 `none` 驱动按预期不支持读取，无容器 stdout 日志留存。

## 独立自审发现、修正与复验

初版实现提交后，额外让独立只读审查者检查状态竞态与验收工具；发现 3 个中危逻辑缺陷和 2 个验收/证据问题。均在提交 `626cb80` 修正并重新跑过全部门禁；复审确认关闭，未修改文件或替实现背书。

1. **媒体 Stop 可被满队列丢失。** 初版把停止命令排进有界媒体队列，Full 时被忽略，数据排空后接收任务可能滞留并持续占用握手许可。修正为每个媒体绑定独立 `watch` 取消；`stop_session` 用不丢失的 `send_replace(true)`，`handle_media` 以 `biased select` 优先监听取消，绑定移除后数据 sender 丢弃。新增满队列单测，验证即使队列仍有数据也能收到取消且通道关闭。
2. **仅撤销活动媒体所用证书的 TOCTOU。** 初版重载只按控制连接的叶子判断 stale，旧快照下握手的媒体连接可在重载后才 attach/subscribe。修正为 `MediaBinding` 保存实际 `media_id/principal/leaf`，`attach_media` 在状态锁内按当前安全快照重验；`relay/detach` 必须匹配 media_id；`apply_security` 同时重验所有媒体叶子。新增集成测试：同身份控制用主 pin、媒体用第二 pin，删除第二 pin 后保留控制，会话仍必须 `revoked` 且媒体关闭。
3. **撤销控制连接的订阅窗口。** 初版注册后才订阅，可能错过一次 reload；旧处理器还能凭同一个 principal.id 操作新连接状态。修正为统一状态锁→watch 顺序，注册后先订阅并复核当前记录，之后每个控制操作在状态锁内校验真实 connection_id/principal，一旦不再 current 即关闭。新增单测确认旧 connection_id 无法匹配当前状态槽。
4. **探测脚本超时误判。** 初版 `expect_closed`/拒绝路径捕获了宽泛 OSError（socket.timeout 也是其子类），不关闭也可能通过。已收窄为 SSL/EOF/连接重置/断开类错误，超时不再接受；对最终加固镜像重新跑探针通过。此前第一版探针通过不单独作为这些否定的充分证据；此记录以修正后脚本复跑为准。
5. **当时缺少验收记录。** 初版文档已链接但本文件未创建；现在以本记录补齐。中危项另补了上述单测/集成回归，不再只靠说明文字。

实现过程中测试还纠正了其它失败路径：serde 内部标签+`deny_unknown_fields` 对字段顺序和大小写有陷阱，改为手写严格解析后通过字段乱序/重复键测试；Windows 上配置单测初用 Unix 绝对路径导致 `verify.py` 失败，改为跨平台绝对路径后通过；TLS 1.2 负例初版客户端同时提供 1.3 会被合法协商，改为只提供 1.2 后服务端拒绝；依赖初扫发现 rustls-pemfile unmaintained，已移除并复扫无告警。详见 [依赖登记](../dependencies.md)。

## 未覆盖与限制

- 仅 Docker Desktop Windows/Linux amd64 合成身份和回环；没有真实 Unraid、多主机、私网/VLAN、防火墙、路由器、NAT、丢包、高延迟、断电或长期运行测试。端口绑定真实私网仍属 E2。
- 没有真实手机 `afds-agent` 网络客户端、生产配对体验/生产私 CA 自动化、CRL/OCSP、Python SDK、MCP、P1-E1 的 ≥100 次重连/重放/过期闭环、P1-F/G。该本地底座不能直接交给 AI 远程控制。
- `synthetic.relay` 不是视频采集协议；没有截屏/编码/解码/关键帧/时间戳/旋转/UI 输入的真实网络实现。ring 经典 TLS 后端不提供后量子保护，未做正式第三方渗透或认证。
- RustSec 是时点扫描，Docker 可复现性是同工具链同架构同标签实测。日志保留用注入 UTC 时钟做单元测试，未真实等待七天；容器 `log-driver=none` 之外的日志驱动由管理员另负留存责任。
- 所有真机历史结论属于 P1-A/B/C 的原始提交与包；0.4.0-dev Android 包仅本地重建与自测，待另行授权后再考虑真机回归。**P1-D 本地成果已获所有者确认并进入 P1-E1；这不代表 E1/E2/F/G 或真实 NAS 已验收。**
