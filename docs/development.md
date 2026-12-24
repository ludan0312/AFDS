# Autopilot Flight Director System (AFDS)

> **说明：** 这是前期技术版 README 的归档，保留构建/验收细节；当前面向使用者的入口、版本和快速上手请看 [根目录 README](../README.md) 与 [正式发布记录](acceptance/P1-G.md)。下面正文中的早期版本/部署状态是历史记录。

Android 模块 0.5.0-dev · P1-E2a（真机自验完成，待所有者确认）；Python SDK 0.1.0-dev · P1-E1（已确认）；已部署到所有者 Unraid 的 NAS 镜像 0.4.0-dev · P1-D（已确认）。当前源码工作区 crates 为 0.5.0-dev。

**当前边界：** P1-D 在本机回环以合成身份验证 Rust NAS 服务、TLS 1.3 mTLS、显式叶子证书允许列表、撤销/轮换、重启失效、有界合成媒体转发和非 Root 容器；所有者随后授权在自有 Unraid 部署该镜像并配置公网转发。P1-E1 新增纯标准库 Python SDK。P1-E2a 为 Android 模块加入**仅出站**的 NAS 链接，使用私有 CA/mTLS 和 `phone-main` 身份，只有 `synthetic.relay` 合成回显。默认配置手动连接并逐请求批准；**所有者明确要求最终部署采用自动模式**：`auto_connect=true` 开机自动连接，`auto_approve_synthetic=true` 自动批准合成回显，直到本人手动停止（停止服务、断开 NAS 或停止会话）。该长期授权仅限合成回显，不采集屏幕、不录音、不注入输入。**P1-E2b 已部署并真机自验有限的真实截图/点击/滑动/导航/打开应用；尚无 `capture.stream`、音频、文本输入、MCP、公网加固验收或通用 AI 代理远程操作。** 所有者自行配置的公网入口不属于 P1-F/G 安全验收。

> **P1-E2b 真机自验完成（待所有者最终确认）：** 源码与已部署的 NAS/手机已新增真实 `capture.snapshot` / `ui.action` scope、有限截图/点击/滑动/返回/主页/打开应用、WebUI 内可手动编辑的应用黑名单 `blocked_packages`、SDK `request_real_session`/`open_real_media` 与真实 scope 手动批准界面。真机已通过该接口打开 QQ、进入“我的空间 → 说说”并查看最新说说；没有把 QQ 内容写入仓库。**真实 scope 永不自动批准**，`auto_approve_synthetic` 仅适用于精确 `synthetic.relay`；`capture.stream`、文本输入、任意 shell 均未实现。详见 [P1-E2b 自验记录](acceptance/P1-E2b.md)。

## 先读这些

- [P1-D 本地 NAS 底座与运行方式](nas.md)
- [P1-D v1 线协议](protocol-v1.md)
- [P1-D 威胁模型](threat-model-P1-D.md)
- [P1-D 验收记录（所有者已确认）](acceptance/P1-D.md)
- [P1-E1 Python SDK 与本地闭环验收记录](acceptance/P1-E1.md)
- [P1-E2a 手机出站接入与真机自验记录（待所有者确认）](acceptance/P1-E2a.md)
- [手机端网络配置：地址、端口、CA/证书、心跳、重连与自动模式](phone-network.md)
- [Python SDK 用法与边界](../sdk/python/README.md)
- [架构与已批准 D01–D08](decisions/P1.md)
- [安全边界](../SECURITY.md)
- [依赖、许可证与 RustSec 审查](dependencies.md)
- 历史：[P1-0](acceptance/P1-0.md)、[P1-A](acceptance/P1-A.md)、[P1-B](acceptance/P1-B.md)、[P1-C](acceptance/P1-C.md)；[受限操作](control.md)、[采集约定](media.md)、[模块历史说明](module.md)

## 构建与本地验证

Windows 主机沿用 Rust 1.97.1 MSVC、Python 3.13、Node 24 和 Android SDK。主机级检查（不连接手机，会写 `target/`）：

```powershell
python tools/verify.py
python tools/validate.py tests/fixtures/example.toml
```

Android 模块本地重建沿用 WSL Ubuntu Root 的隔离临时目录，`--features network` 只用于 Android 目标，生成 `dist/AFDS-0.5.0-dev-arm64.zip`。这个包不是 P1-C 已真机验证的 0.3.0 包，也不是没有网络功能的 0.4.0-dev 包；`x86_64-unknown-linux-musl` 的旧本地模拟构建仍不启用网络特性：

```powershell
python tools/module.py
```

Linux 合成集成测试（需要可用的 Linux Rust 1.97.1 目标；本项目用固定 Rust 镜像运行）：

```text
cargo test --locked -p afds-protocol -p afds-nas
cargo test --locked -p afds-agent --features network
```

P1-D 正式镜像是非 Root 多阶段构建，基础镜像按摘要固定；普通和可复验确定性导出命令见 [Docker 构建](nas.md#构建)。没有向任何 registry 推送镜像。

## 能力与配置

- P1-D 默认仅 Linux 容器或本机回环，合成 `device`/`client` 身份由显式 SHA-256 叶子证书 pin 映射；不同身份/角色/会话不能拼线，撤销重载关闭活动会话，重启不恢复授权。只实现 `device.status`、`session.request`、`session.decide`、`session.stop` 与 `synthetic.relay`；`capture.*`、`ui.action` 不在 v1。
- P1-E1 Python SDK 只依赖 3.13 标准库（TLS 经标准库 `ssl`/OpenSSL），同步单线程，不自动重试非幂等操作，`reconnect()` 不恢复旧授权。SDK 与测试不接受真实 scope；≥100 次重连与 ≥100 次重放、旧授权恢复/误执行为零的实测见 [P1-E1 记录](acceptance/P1-E1.md)。
- P1-E2a Android 模块保留 P1-A/B/C 本地能力，并新增 `phone-main` 私有证书 mTLS + TLS 1.3 WSS 出站控制/媒体连接。`host`、`port`、`server_name`、`server_ca`、`client_certificate`、`client_private_key`、`auto_connect`、`auto_approve_synthetic`、`heartbeat_interval_ms` 与 `reconnect` 策略全部在设备 `/data/adb/afds/network/config.json` 配置（root 0700、文件 0600）；手机不监听网络端口。见 [手机网络配置](phone-network.md)、[模块说明](module.md) 与 [P1-E2a 记录](acceptance/P1-E2a.md)。
- 默认安全配置 `auto_connect=false`、`auto_approve_synthetic=false` 保留手动连接/二次确认批准、无自动重连；最终部署按所有者指示设为自动模式，重连会建立全新 TLS/控制连接并只按当时策略处理新请求，旧待批准/会话不恢复。`halt`（WebUI 红色“立即停止”/模块操作按钮）和 `net-stop` 都停止重连；心跳间隔仅指 WSS Ping 周期，手动模式约 4 秒页面可见性超时仍是固定的本地安全策略。
- P1-C 的本地固定 60 步测试仍保留：仅自有前台测试页、本人逐次批准、一次操作在途、无远程接口。采集与控制互斥，退出/心跳失效后不自动恢复。见 [受限操作说明](control.md)。
- [基础 Schema](../protocol/schemas/bootstrap.json) 仍只约束离线 TOML 示例，不是 NAS 配置或生产配置验证器；P1-D 的严格 JSON 配置在 [nas.md](nas.md) 中说明。

原创代码采用 **MIT + NO CLAUDE License (MITNC-1.0)**（`LicenseRef-MITNC-1.0`，[许可证原文](../LICENSE)；上游 [the-shop/mitnc](https://github.com/the-shop/mitnc)）。它允许非排除方（包括商业用途）使用，只排除 Anthropic, PBC 及其定义范围内的关联方/自动化系统；不是 Non-Commercial。因针对特定主体的限制，属于 source-available，不是 OSI 开源或 FSF 自由软件。第三方运行依赖及许可证见 [登记表](dependencies.md) 与发布包内 `THIRD_PARTY_NOTICES.md`/`licenses/`。历史版本 1.0.0 的发布包内许可证文本有误，正式许可证纠错版为 **1.1.2**；详见 [P1-G](acceptance/P1-G.md)。
