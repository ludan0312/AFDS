# P1-A 模块说明（历史；当前状态见 P1-E2a 记录）

> **2026-12-23 当前状态：** 模块已是 0.5.0-dev（versionCode 7），在 P1-C 本地能力上新增 P1-E2a 的**仅出站** NAS 合成连接：Android 构建启用 `afds-agent` 的 `network` 特性，WebUI 增加“连接 NAS / 仅批准本次合成转发 / 拒绝 / 停止本次合成会话 / 断开 NAS”，并新增第四个网页资源 `webroot/style.css`。`phone-main` 的证书、私钥、CA 与连接配置只在手机 `/data/adb/afds/network`（root:root 0700，文件 0600），不进入模块 ZIP；未放入该目录时不会联网。`host`、`port`、`server_name`、CA/证书/私钥路径、`auto_connect`、`auto_approve_synthetic`、网络心跳间隔和重连策略的字段见 [手机网络配置](phone-network.md)。默认关闭自动连接/自动批准；**所有者最终部署明确设为开机自动连接并自动批准 `synthetic.relay`，仅手动停止**，不扩展到真实采集/输入。重连建立全新的 mTLS/WSS 控制连接，不恢复旧待批准/会话。真机自动上线、自动批准回显、手动关闭以及手动模式批准/拒绝/停止均已自验；细节和证据见 [P1-E2a 验收记录](acceptance/P1-E2a.md)。下文为 P1-A 当时记录，其中“三个网页资源”“无网络接口”等描述不再是当前完整状态；P1-C 之后待批准提示和时段以当前源码/P1-C 记录为准。

> **P1-E2b 真机自验（versionCode 8，待所有者最终确认）：** 真实 `capture.snapshot`/`ui.action` 提示与操作、WebUI 内可手动编辑的应用黑名单 `blocked_packages`、SDK 真实媒体 API 已部署并真机验证。真实 scope 在 WebUI 显示 `:r` 和敏感内容警告，永不自动批准；`snapshot`/`tap`/`swipe`/`key`/`launch` 只在本人批准的会话执行。黑名单只拦截 `launch`，默认空，页面保存后对新 `launch` 立即生效；真机页面保存 `com.example.afdsuitest` 后 CLI 读取一致，随后清空。真机测试后 AFDS 已手动停止（`stopped`/`net-stopped`，NAS 离线）。见 [P1-E2b 自验记录](acceptance/P1-E2b.md)。

测试包仅演示本机状态。管理器显示 Autopilot Flight Director System，内部 ID afds。模块仅含元数据、四个脚本、三个网页资源和 ARM64 二进制。没有系统挂载、远程接口、采集或输入实现。

## 构建与复验

Windows 复用 P1-0 工具链，另需 rustup 目标 x86_64-unknown-linux-musl、Node.js 和 WSL Ubuntu。先审查 tests/lifecycle.py 与模块源码。下列第二个命令在 WSL Ubuntu 以 root 运行本地测试以核验 root:root。脚本在独立 /tmp 临时目录构造模拟模块，结束后清理。请勿对不可信代码运行。

```powershell
python tools/verify.py
python tools/module.py
```

第二步运行 Android Clippy，编译两个目标，检查 ELF 和测试路径隔离，执行 Node 模拟及 Linux 进程测试，再按固定清单双次生成 dist/AFDS-0.1.0-dev-arm64.zip 并检查哈希。不会调用 ADB。模拟版本仅接受 /tmp 下显式测试目录，Android 使用固定路径。

## 本地行为

service.sh 设置 umask 077 并关闭 core dump，在后台启动单实例空闲进程。/data/adb/afds 及 runtime 仅允许 root:root 0700，控制套接字和空锁文件 0600。每次启动验证所有者、类型、权限及文件链接数。服务不保存授权，持有排他锁时可回收崩溃遗留的套接字。禁用或移除标记、模块目录消失均触发退出。卸载只清理已验证的运行对象及空目录，不递归删除数据。

P1-E2a 的网络配置、CA、证书和私钥在 `/data/adb/afds/network`（或配置指定的 root:root 0600 普通文件）中，同样要求目录 0700、配置引用的文件 0600；每次连接前验证。网络线程只属于当前 `afds-agent serve` 进程。默认手动模式下只有点连接且页面可见才运行；最终部署的自动模式在 `service.sh` 启动进程后即自动联网，不依赖页面心跳。网络断线按配置策略指数退避重连，主动停止（WebUI 红色“立即停止”/模块操作按钮写入 `halt`，或“断开 NAS”写入 `net-stop`）不会重连；重新启动服务或开机才恢复自动连接。页面隐藏触发的旧 `stop` 在自动链路空闲时不会断网；本地采集/操作进行中仍以本地安全停止优先。**卸载按既有策略保留 `network/` 身份目录（不递归删除数据）**；停用、退役或轮换时应另行移除其中的私钥。网络线程只接受匹配当前状态的本地 root 固定命令，无任意主机/路径输入。

WebUI 只调用固定命令。空闲 → 发起本地演练 → 等待本人批准 → 本次演练授权。等待和授权各限 30 秒。每秒刷新，演练心跳中断约 4 秒退出。页面隐藏或离开时请求停止。停止会结束服务，重新启动只回空闲。管理器模块操作按钮单独调用 action.sh，无需 WebUI 或网络。桥接失败显示未知，不显示授权成功。若桥接不可用，不能依靠网页确认停止，需核对模块操作结果和进程。

仅有管理器内可见状态，无独立系统通知。授权演练不代表远程身份认证，不绑定真实请求。不能将心跳或 Root CLI 当作本人在场证明。真实控制前还需验证管理器按钮可达性、当前会话绑定、持续可见性及停止路径。轮询周期 40 ms，未测真机功耗。停止响应依赖本地进程调度，不是实时保证。

## 后续真机验收清单（另行授权）

1. 确认无同名模块及私有目录冲突，确认设备备份、维护时段与回退路径。只安装已核对摘要的测试包。
2. 核对全名、安装脚本、SELinux、权限、空闲状态。三次真实重启均应空闲且无授权残留。
3. 由所有者本人在管理器核对演练范围并批准。核对拒绝、30 秒上限、页面隐藏、心跳中断及桥接失败提示。
4. 共十轮启停，交替使用网页与独立操作按钮。每轮核对单实例、停止后进程及套接字消失、重启无旧授权。
5. 核对禁用、移除、卸载后状态和残留。异常时停止验证，不修改系统安全策略或清除系统日志。

接口依据为 [KernelSU 模块文档](https://kernelsu.org/guide/module.html)、[WebUI 文档](https://kernelsu.org/guide/module-webui.html) 和 [SukiSU 上游接口快照](https://github.com/SukiSU-Ultra/SukiSU-Ultra/blob/4d2be92086794b33afad813e7e032dab99a97623/manager/app/src/main/java/com/sukisu/nova/ui/webui/WebViewInterface.kt)。该快照不等同目标管理器版本。
