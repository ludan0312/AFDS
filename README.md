# Autopilot Flight Director System (AFDS)

0.1.0-dev · P1-A 本地生命周期演练已完成目标机验收，测试模块已卸载。首次打开页面前后的意外停止仍待查。无采集、控制、联网或外部授权。详见 [模块说明](docs/module.md) 和 [P1-A 验收](docs/acceptance/P1-A.md)。

## Windows 本地复验

需要 Git、Rust 1.97.1 MSVC 工具链（含链接器、rustfmt、Clippy）、Python 3.13 和 Android SDK。确认已有 SDK 许可及 ANDROID_HOME 后，缺少目标或 NDK 时可分别运行：

```powershell
rustup target add aarch64-linux-android
android sdk install ndk/27.2.12479018
```

在仓库根目录运行：

```powershell
python tools/verify.py
python tools/validate.py tests/fixtures/example.toml
```

复验脚本要求精确的 rustc 版本，使用 Cargo --frozen。探针输出在 target/aarch64-linux-android/release/afds-probe。API 28 仅为探针链接参数，产品最低版本未定。仓库不覆盖全局 Rust 默认工具链。

## 配置边界

[基础 Schema](protocol/schemas/bootstrap.json) 仅约束离线 TOML 样例。schema_version 必须是整数 1，port 为可省略的整数 1–65535，默认 49157。拒绝未知字段、重复键、布尔和浮点值。Python 仅实现当前字段的校验，不是通用 Schema 引擎。禁止在样例中填写真实部署数据。

- [架构与工位](docs/decisions/P1.md)
- [安全边界](SECURITY.md)
- [来源与许可证](docs/dependencies.md)
- [验收与失败记录](docs/acceptance/P1-0.md)

原创代码拟采用 LicenseRef-MITNC-1.0，授权文本尚未核验。本阶段不发布。
