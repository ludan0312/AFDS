# 依赖登记

## 1.1.3-dev 登记服务

本次复用锁文件中已有的 rcgen 0.14.12、x509-parser 0.18.1、time 0.3.55、sha2、hex、base64、rustls 和系统随机源。rcgen 用于设备密钥/CSR 和独立容器签发，启用其 x509-parser 特性验证申请签名。签发前重建 leaf 参数并用 rustls 的客户端验证器验证链。x509-parser 检查中间证书 CA、路径长度与有效期。没有新增 Cargo 包版本。AI 首次申请使用本机 OpenSSL CLI，后续使用 Python 标准库，不打包 OpenSSL 命令行程序。

## P1-E2b 新增（已真机自验）

`afds-agent` 的 Android `network` 特性新增直接依赖 `base64 0.23.1`（已在 P1-D 锁定图中的现有版本，用于经批准会话的 PNG 分块；只在 `network` 选项启用，不进入 musl 本地模拟/默认 host 构建），其余沿用已登记 crate；`Cargo.lock` 最终 SHA-256 `e36ad3a97fdf9b081a59332920abc74c566d17cb325e89e8135f82dab95a337b`。`cargo-audit 0.23.0` 重新扫描仍为 1689 条公告/120 个依赖、退出 0。Python SDK 源码版本升为 `0.2.0-dev`，仍只用标准库（新增只使用 `base64` 标准库）；无新增 pip/npm 包。E2b NAS 镜像已部署到 Unraid，versionCode 8 模块已安装并真机自验；许可证归集/签名仍归 P1-G。

## P1-E2a 新增（2026-12-23）

Android 模块 `afds-agent` 升到 0.5.0-dev（versionCode 7）并新增可选 Cargo 特性 `network`，只在 Android 生产构建启用；它复用 P1-D 已锁定的 `afds-protocol`、`serde`、`serde_json`、`tokio`、`tokio-rustls`、`rustls`(ring)、`tokio-tungstenite`、`futures-util`，没有新增或升级任何外部 crate 版本。`Cargo.lock` 因本地包版本升到 0.5.0-dev 及 `afds-agent` 普通/开发依赖列表更新而改变（SHA-256 `e73215f779db4e89cab7d53b5158855afc2e303c8d70440bb3dc9df0c8dde853`），并非新增第三方版本；测试开发依赖 `afds-nas`、`afds-synthetic-pki`、`tempfile`、`libc`、`tokio` 的额外特性只是复用锁定包。全工作区 `cargo fmt`/Clippy/测试通过。2026-12-23 在固定 Linux 工具链用 cargo-audit 0.23.0 重新扫描：加载 1689 条公告、120 个锁定依赖，退出 0、零漏洞/零警告；这只是当前 RustSec 快照，不代替 P1-G 归集。Linux 下 `cargo test -p afds-agent --features network` 另通过 6 项单元测试与 5 项真实进程内 NAS 集成测试（TLS 负向、批准/拒绝/停止、心跳、真实 45 秒过期、自动模式、真实断线重连）；这些属于开发者回归，`tools/verify.py` 和 `tools/module.py` 尚未自动运行该 Linux 特性套件，验收时用固定 Rust 容器手工执行。

Android 构建用 NDK r27c clang/llvm-ar 交叉编译 `ring`，`llvm-readelf` 确认最终二进制静态链接 Rust/TLS 代码、只动态依赖系统 `libc.so`、`libdl.so`，不打包额外共享库。`x86_64-unknown-linux-musl` 的 P1-A/B/C 模拟与默认 host 构建不启用 `network`，不引入 TLS/WSS 依赖。真机 `phone-main` 私有配置、CA、证书、私钥只在 `/data/adb/afds/network`（或配置指定的 root:root 0600 普通文件），不进 ZIP 或仓库。发布包 `dist/AFDS-0.5.0-dev-arm64.zip`（1,408,883 字节，SHA-256 `335a37f5…b3e672a40`）；`bin/afds-agent` 3,682,136 字节，SHA-256 `74bb30c7…c4cc8118c`。许可证归集与发布签名仍留 P1-G。

## P1-E1 新增（2026-12-23）

新增 `sdk/python/afds_sdk` 0.1.0-dev（源码目录导入，暂不发 wheel/pyproject）和 `tests/e1_simulation.py`、`tests/e1_expiry.py`。SDK 运行时只使用 Python 3.13.13 标准库：TLS 由标准库 `ssl` 的 OpenSSL 3.0.19 提供，TCP/Unix 基础由 `socket`，WebSocket 握手/帧使用 `hashlib/base64/struct`，随机掩码和请求 ID 用 `os.urandom/secrets`，JSON 用 `json`。没有新增第三方 pip 包、Rust crate、JS 包或 MCP；`Cargo.lock` 不变。P1-E1 脚本只调用本地合成 NAS 回环，不连接真实设备/NAS，不导入系统外模块（以 `python -I` 路径验证）。

SDK 内的 WebSocket 客户端是面向 v1 使用的 RFC 6455 子集：强制 CA/主机名校验、TLS 1.3 mTLS、客户端掩码帧、文本/二进制/分片/控制帧与关闭；不使用压缩扩展或自研密码算法。SHA-1 仅用于 RFC 6455 的 `Sec-WebSocket-Accept` 握手校验，不承担安全认证；认证与机密性全部由 OpenSSL TLS 1.3 完成。没有导入 `websockets`/`requests`/`cryptography` 等外部包，也没有把 `tools/docker_probe.py` 当 SDK。

P1-E1 验收脚本的合成设备用 SDK 同一份 `_ws` 传输实现和一个独立线程，仅作本地模拟所有者批准；它不是可信手机端实现。P1-E1 不修改 NAS 二进制、镜像或 Cargo.lock；被测服务仍是 P1-D 的 `afds-nas` 0.4.0-dev 镜像摘要 `sha256:a6f468…38d1d`（见 [P1-D 记录](acceptance/P1-D.md)）。Python/OpenSSL 仅为本机开发和运行时依赖，发行打包与许可归集仍到 P1-G。

## P1-D 新增（2026-12-23）

新增本地 `afds-protocol` 0.4.0-dev、`afds-nas` 0.4.0-dev 与仅开发用的 `afds-synthetic-pki` 0.4.0-dev；原 `afds-core`、`afds-agent`、`afds-probe` 随工作区升至 0.4.0-dev，Android 能力未增加。没有引入 Axum（按需改用 tokio-tungstenite 的直接握手以缩小依赖面）或任何 Python SDK/MCP 运行包。完整版本锁定在 [Cargo.lock](../Cargo.lock)，登记时 SHA-256 为 `fba27f8e97a031e197cef3a98c3b75beeb4e4351037ffd00f8d504a45b269a8e`。生产构建使用 Rust 1.97.1、`--locked`，Docker 内不启用 `tls12` 特性；测试专用 dev-dependency 才启用 rustls `tls12`，用于确认服务端拒绝 1.2。

直接运行依赖（Linux amd64 镜像解析结果）：

| crate | 锁定版本 | 用途 | 上游声明许可（SPDX） |
|---|---|---|---|
| serde | 1.0.230 | 协议结构序列化 | MIT OR Apache-2.0 |
| serde_json | 1.0.157 | 严格 JSON | MIT OR Apache-2.0 |
| tokio | 1.55.0 | 异步运行时、信号、超时、有界队列 | MIT |
| tokio-rustls | 0.26.6 | 异步 TLS 1.3 服务端 | MIT OR Apache-2.0 |
| rustls | 0.23.49 | TLS 1.3、mTLS、webpki 验证 | Apache-2.0 OR ISC OR MIT |
| tokio-tungstenite | 0.30.0 | RFC 6455 WebSocket 握手/帧 | MIT |
| futures-util | 0.3.34 | Sink/Stream | MIT OR Apache-2.0 |
| getrandom | 0.3.4 | 会话/批准标识 OS CSPRNG | MIT OR Apache-2.0 |
| sha2 | 0.11.3 | 叶子证书 SHA-256 指纹 | MIT OR Apache-2.0 |
| hex | 0.4.3 | 指纹和随机标识编码 | MIT OR Apache-2.0 |

`afds-protocol` 仅依赖 serde/serde_json。`rustls` 的 ring 后端由 ring 0.17.14（Apache-2.0 AND ISC）提供；rustls-pki-types 1.16.0、rustls-webpki 0.103.17、zeroize 1.9.2 等为其传递依赖。按 `cargo tree -p afds-nas -e normal --locked --target x86_64-unknown-linux-gnu` 统计，Linux 运行依赖共 59 个外部 crate；许可证表达式分布为：41 个 `MIT OR Apache-2.0`、8 个 `MIT`、3 个 `Apache-2.0 OR MIT`、2 个 `ISC`，以及各 1 个 `(MIT OR Apache-2.0) AND Unicode-3.0`、`Apache-2.0 AND ISC`、`Apache-2.0 OR ISC OR MIT`、`BSD-3-Clause`、`Unlicense OR MIT`。未发现 GPL/AGPL 运行依赖；这是机读登记，不代替 P1-G 发布前对实际二进制/镜像的完整声明归集。

开发/测试依赖包括 rcgen 0.14.12、x509-parser 0.18.1、time 0.3.55、tempfile 3.27.0、libc 0.2.192 等，均不进入最终运行镜像；合成 PKI 工具及探测脚本仅本地使用。构建/验证工具为 Rust 1.97.1、Docker Engine/Client 29.4.1、BuildKit v0.29.0、buildx v0.33.0-desktop.1、Python 3.13.13 标准库；运行基础镜像 `rust:1.97.1-bookworm` 与 `debian:bookworm-slim` 在 [Dockerfile](../Dockerfile) 中按已拉取核对的索引摘要固定。上游工具链与基础镜像许可沿用各自发行声明，未复制进仓库。

**RustSec 审查与失败修正。** 2026-12-23 用 cargo-audit 0.23.0 对锁定文件扫描 1683 条公告、120 个锁定依赖：初查仅报 `rustls-pemfile 2.2.0` 已被标记 unmaintained（RUSTSEC-2025-0134，无修复版本）。未接受该告警：在构建窗口内移除了该直接依赖，改用已经在依赖图中的 `rustls-pki-types` 自带 PEM 解析；随后 `cargo audit --file Cargo.lock` 退出 0、零漏洞/零警告。本记录不等于持续安全保证，后续引入或升级依赖需重新扫描。

**P1-D 加密边界提示。** rustls 0.23.48 起把 ring 后端标注为不含后量子密钥交换；当前选用 ring 是为复用已可移植构建的经典 TLS 1.3 提供者。未宣称 PQ、FIPS 或第三方密码学认证。更换为 aws-lc-rs/其他提供者、启用 TLS 1.2、恢复会话票据或引入密码库均需单独审查，未在 P1-D 中做。

## P1-C 新增

三个本地包更新为 0.3.0-dev。无新增外部 crate、Python 包、JS 包或 FFI。复用本机版本的 /system/bin/input 和 /system/bin/dumpsys，逐项传递固定参数，不复制或分发系统程序。模拟输入接收器仅在非 Android 目标编译。构建与测试沿用原工具链。

## P1-B 新增

三个本地包版本 0.2.0-dev，Cargo.lock 未引入外部包。设备只调用目标 ROM 自带的 screencap、screenrecord 和 Bionic 接口（新增 mkfifo、prctl、getppid），不复制系统组件。WebUI 与开发脚本未安装额外运行库。OS 随机源使用 /dev/urandom。

验收使用现有 Windows FFmpeg 8.1.2 full build（本机 -L 声明 GPL v3 或后续）与 WSL Ubuntu FFmpeg 8.0.1（GPL 构建），合成测试用 libx264 编码。仅调用本地程序，不链接或分发这些程序或源码。再次分发、镜像包含或编解码专利事项须另行审查。

## P1-A 新增

本地 afds-agent 0.1.0-dev，无外部 crate。NDK libc flock 使用一个局部 FFI 调用，Linux 与 Android 使用相同接口。WebUI 直接使用管理器提供的接口，无下载脚本或打包的 JS 依赖。Python 标准库生成 ZIP。

模拟工具包括 rustup 的 x86_64-unknown-linux-musl 目标、rust-src 1.97.1（Rust 许可同下，musl 主体 MIT）、内置 rust-lld（LLVM 许可）、本机 Node 24.19.0（MIT 及附带声明）、WSL Ubuntu 的系统 sh 和 Python 3.14.4（各自上游许可）。均不随模块分发。未引入外部包或复制上游代码。

## P1-0 历史

Cargo.lock v4 只有本地 afds-core 与 afds-probe 0.1.0-dev，后者按路径依赖前者。无外部 crate、pip 包、构建脚本或复制的上游源码。原创授权待核验。

|来源|版本与用途|许可及审查边界|
|---|---|---|
|rustup 已安装的 Rust、Cargo、目标标准库|1.97.1，MSVC 主机及 aarch64-linux-android|Rust 主体 MIT 或 Apache-2.0。标准库和工具链附带其他声明，见 sysroot/share/doc/rust/COPYRIGHT-library.html 和 licenses。|
|Google Android SDK 官方包 ndk/27.2.12479018|r27c，Clang 18.0.3、链接器及 llvm-readelf|SDK 条款和组件各自许可，见 NDK 根目录 NOTICE、NOTICE.toolchain。仅作本机构建工具，不打包工具链。|
|本机 CPython 标准库|3.13.13，tomllib、unittest 等|PSF License 及随附声明，仅主机工具。|
|Git for Windows|2.54.0.windows.1，本地版本管理|Git 主体 GPL-2.0，未嵌入产品。|
|本机 MSVC 构建环境|Windows 主机链接，宿主工具集未单独锁版|Microsoft 工具许可，仅本机使用。|

探针动态依赖 Android 平台 libc.so、libdl.so，不打包系统库。动态依赖检查不覆盖静态链接内容。探针仅本地验证，发布前需按最终二进制重新核对标准库、运行库及第三方声明。Tokio、Axum、rustls 和 MCP 等均未引入。
