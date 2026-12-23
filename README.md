# Autopilot Flight Director System (AFDS)

0.4.0-dev · P1-D 本地底座（已确认）；Python SDK 0.1.0-dev · P1-E1 本地模拟（自审完成，待所有者确认）。

**当前边界：** P1-D 在本机回环以合成身份验证了 Rust NAS 服务、TLS 1.3 mTLS、显式叶子证书允许列表、撤销/轮换、重启失效、有界合成媒体转发和非 Root 容器。P1-E1 只新增纯标准库 Python SDK 与本地合成设备闭环，仍只有 `synthetic.relay`。没有真实 NAS 部署、手机网络实现、真实远程采集/控制或 MCP。Android 模块仍只有已在 P1-C 验证的本地能力（当前源修订仅把待批准提示从错误的 120 秒改为 45 秒并在本机重建）。**尚不能把手机交给 AI 远程操作。**

## 先读这些

- [P1-D 本地 NAS 底座与运行方式](docs/nas.md)
- [P1-D v1 线协议](docs/protocol-v1.md)
- [P1-D 威胁模型](docs/threat-model-P1-D.md)
- [P1-D 验收记录（所有者已确认）](docs/acceptance/P1-D.md)
- [P1-E1 Python SDK 与本地闭环验收记录](docs/acceptance/P1-E1.md)
- [Python SDK 用法与边界](sdk/python/README.md)
- [架构与已批准 D01–D08](docs/decisions/P1.md)
- [安全边界](SECURITY.md)
- [依赖、许可证与 RustSec 审查](docs/dependencies.md)
- 历史：[P1-0](docs/acceptance/P1-0.md)、[P1-A](docs/acceptance/P1-A.md)、[P1-B](docs/acceptance/P1-B.md)、[P1-C](docs/acceptance/P1-C.md)；[受限操作](docs/control.md)、[采集约定](docs/media.md)、[模块历史说明](docs/module.md)

## 构建与本地验证

Windows 主机沿用 Rust 1.97.1 MSVC、Python 3.13、Node 24 和 Android SDK。主机级检查（不连接手机，会写 `target/`）：

```powershell
python tools/verify.py
python tools/validate.py tests/fixtures/example.toml
```

Android 模块本地重建沿用 WSL Ubuntu Root 的隔离临时目录，生成 `dist/AFDS-0.4.0-dev-arm64.zip`；它不再是 P1-C 已真机验证的 0.3.0 包：

```powershell
python tools/module.py
```

Linux 合成集成测试（需要可用的 Linux Rust 1.97.1 目标；本项目用固定 Rust 镜像运行）：

```text
cargo test --locked -p afds-protocol -p afds-nas
```

P1-D 正式镜像是非 Root 多阶段构建，基础镜像按摘要固定；普通和可复验确定性导出命令见 [Docker 构建](docs/nas.md#构建)。没有向任何 registry 推送镜像。

## 能力与配置

- P1-D 默认仅 Linux 容器或本机回环，合成 `device`/`client` 身份由显式 SHA-256 叶子证书 pin 映射；不同身份/角色/会话不能拼线，撤销重载关闭活动会话，重启不恢复授权。只实现 `device.status`、`session.request`、`session.decide`、`session.stop` 与 `synthetic.relay`；`capture.*`、`ui.action` 不在 v1。
- P1-E1 Python SDK 只依赖 3.13 标准库（TLS 经标准库 `ssl`/OpenSSL），同步单线程，不自动重试非幂等操作，`reconnect()` 不恢复旧授权。SDK 与测试不接受真实 scope；≥100 次重连与 ≥100 次重放、旧授权恢复/误执行为零的实测见 [P1-E1 记录](docs/acceptance/P1-E1.md)。
- P1-C Android 模块仍为固定 60 步、仅自有前台测试页、本人逐次批准、一次操作在途、无远程接口。待批准上限 45 秒（提示文案已修正），批准后整体 120 秒；采集与控制互斥，退出/心跳失效后不自动恢复。见 [受限操作说明](docs/control.md)。
- [基础 Schema](protocol/schemas/bootstrap.json) 仍只约束离线 TOML 示例，不是 NAS 配置或生产配置验证器；P1-D 的严格 JSON 配置在 [nas.md](docs/nas.md) 中说明。

原创代码拟采用 LicenseRef-MITNC-1.0，正式发布前仍须核验原文与适用性。第三方运行依赖及许可证见 [登记表](docs/dependencies.md)；本阶段不发布。
