# P1-A 模块说明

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

WebUI 只调用固定命令。空闲 → 发起本地演练 → 等待本人批准 → 本次演练授权。等待和授权各限 30 秒。每秒刷新，演练心跳中断约 4 秒退出。页面隐藏或离开时请求停止。停止会结束服务，重新启动只回空闲。管理器模块操作按钮单独调用 action.sh，无需 WebUI 或网络。桥接失败显示未知，不显示授权成功。若桥接不可用，不能依靠网页确认停止，需核对模块操作结果和进程。

仅有管理器内可见状态，无独立系统通知。授权演练不代表远程身份认证，不绑定真实请求。不能将心跳或 Root CLI 当作本人在场证明。真实控制前还需验证管理器按钮可达性、当前会话绑定、持续可见性及停止路径。轮询周期 40 ms，未测真机功耗。停止响应依赖本地进程调度，不是实时保证。

## 后续真机验收清单（另行授权）

1. 确认无同名模块及私有目录冲突，确认设备备份、维护时段与回退路径。只安装已核对摘要的测试包。
2. 核对全名、安装脚本、SELinux、权限、空闲状态。三次真实重启均应空闲且无授权残留。
3. 由所有者本人在管理器核对演练范围并批准。核对拒绝、30 秒上限、页面隐藏、心跳中断及桥接失败提示。
4. 共十轮启停，交替使用网页与独立操作按钮。每轮核对单实例、停止后进程及套接字消失、重启无旧授权。
5. 核对禁用、移除、卸载后状态和残留。异常时停止验证，不修改系统安全策略或清除系统日志。

接口依据为 [KernelSU 模块文档](https://kernelsu.org/guide/module.html)、[WebUI 文档](https://kernelsu.org/guide/module-webui.html) 和 [SukiSU 上游接口快照](https://github.com/SukiSU-Ultra/SukiSU-Ultra/blob/4d2be92086794b33afad813e7e032dab99a97623/manager/app/src/main/java/com/sukisu/nova/ui/webui/WebViewInterface.kt)。该快照不等同目标管理器版本。
