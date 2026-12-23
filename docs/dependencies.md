# 依赖登记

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
