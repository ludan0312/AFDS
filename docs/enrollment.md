# AFDS 1.1.3-dev · 证书登记与自动续期

第一次登记需要管理员核对申请。登记后的会话由手机按配置自动批准，不会因换会话或正常续期再次询问。旧版 1.1.2 镜像不含登记程序。不要对生产实例直接执行示例。

## 信任与文件

- NAS 业务端口仍用 TLS 1.3 双向认证与叶证书 SHA-256 登记。独立容器 afds-issuer 监听另一个可配置端口。首次连接用管理员通过可信渠道私下交付的配对包验证服务器证书和名称。后续续期必须在 TLS 中出示已登记的证书并证明持有私钥。注册端口不转发控制或媒体。
- 使用离线客户端根 CA 给签发服务签发专用中间证书。中间证书必须为 CA、pathlen:0、允许 keyCertSign，且剩余有效期至少 90 天。签发私钥为支持的 PKCS#8 PEM，建议 P-256，权限 0600。根 CA 私钥不得进入任何容器。续期沿用原客户端密钥。泄露时吊销整条登记并重新配对。
- 建议注册入口仅允许可信网段。两个服务的服务器证书均须匹配 server_name，并由配对包的 server-ca.pem 验证。可分别签发两张服务证书，不必共享服务器私钥。host 用于 TCP 拨号，两个端口在同一主机上。注册连接不跟随手机业务链路的 LAN 备用入口。
- 建议在仓库外预建以下四个目录，所有者 65532:65532，目录 0700、私有文件 0600。禁止将私钥、注册表、配对包放入镜像、Git 或对话。对注册表按私有配置保护，它包含申请、身份、证书和配对令牌摘要。

| 宿主机目录示例 | 内容 |
|---|---|
| /srv/afds/nas | [config.json](../deploy/config.example.json)、pki/server.crt、pki/server.key、pki/client-ca.pem、pki/policy.json |
| /srv/afds/issuer | [issuer.json](../deploy/issuer.example.json)、server.pem、server.key、server-ca.pem、client-ca.pem、issuer.pem、issuer.key、policy.json |
| /srv/afds/registry | 登记程序独占写入，NAS 只读挂载整个目录，支持原子替换 |
| /srv/afds/logs | NAS 脱敏状态日志 |

两处 policy.json 为同一份静态策略的受控副本，更新须同步。新建托管环境可用 `{"schema_version":1,"identities":[]}`，仅启用 AFDS_REGISTRY 时 NAS 接受空静态基线。已有部署保留全部现有条目。静态身份不能由登记程序覆盖。两处 client-ca.pem 均为受信客户端根公钥证书。issuer.pem 只放中间证书。

## Docker 命令

以下使用 Linux Shell。首次 init 创建空登记表，已有文件会拒绝覆盖。宿主机路径、端口和防火墙需与部署环境匹配。示例为全新实例，先确认无同名容器和挂载冲突。

```bash
docker build -t afds-nas:1.1.3-dev .
docker run --rm --read-only --cap-drop ALL --security-opt no-new-privileges:true \
  -v /srv/afds/issuer:/etc/afds-pki:ro \
  -v /srv/afds/registry:/var/lib/afds-registry \
  --no-healthcheck --entrypoint /usr/local/bin/afds-enroll afds-nas:1.1.3-dev init

docker run -d --name afds-issuer --restart unless-stopped --read-only \
  --cap-drop ALL --security-opt no-new-privileges:true --pids-limit 64 --memory 128m \
  -v /srv/afds/issuer:/etc/afds-pki:ro \
  -v /srv/afds/registry:/var/lib/afds-registry \
  -p 49158:49158 --no-healthcheck --entrypoint /usr/local/bin/afds-enroll \
  afds-nas:1.1.3-dev serve

docker run -d --name afds-nas --restart unless-stopped --read-only \
  --cap-drop ALL --security-opt no-new-privileges:true --pids-limit 64 --memory 128m \
  --tmpfs /tmp:rw,noexec,nosuid,nodev,size=16m,mode=1777 \
  -v /srv/afds/nas:/etc/afds:ro -v /srv/afds/logs:/var/log/afds \
  -v /srv/afds/registry:/var/lib/afds-registry:ro \
  -e AFDS_REGISTRY=/var/lib/afds-registry/registry.json \
  -p 49157:49157 afds-nas:1.1.3-dev
```

签发容器禁用了继承的 NAS 健康检查，因为它没有 NAS 健康套接字。注册服务需要单独检查监听和登记流程。只有管理员在 Docker 主机运行下列命令，不能将 Docker 权限授予 AI。先生成一个配对包并私下交付，再处理下一个。

```bash
docker exec afds-issuer afds-enroll pair create --role device --identity phone-main
docker exec afds-issuer afds-enroll pair create --role client --identity admin-codex
docker exec afds-issuer afds-enroll pair create --role client --identity admin-dsh
docker exec afds-issuer afds-enroll pair create --role client --identity admin-local
```

输出为一次性 Base64 配对包，包含随机令牌、服务器 CA、端点、身份和角色。Base64 不提供保密性。不要记录终端输出、通过公共剪贴板传递或接收来源不明的包。首次申请限 10 分钟。服务端绑定首份签名有效的申请，重复轮询必须使用相同令牌和原 CSR，不能换成其他公钥。

## 手机和 AI 申请

1. 手机端在 SukiSU WebUI 的“服务器与证书”粘贴 device 包，点击“申请设备证书并启用自动连接”。保持服务空闲和页面前台直到完成。私钥在手机本地生成。页面离开或轮询超时后可点“查看状态 / 继续领取”。有外部配置时不会覆盖。若配对包有误，可使用“取消未完成的本机申请”清除本机 pending.json，并在服务端拒绝原申请。该操作不能撤销已签发证书。WebUI 通过管理器的本地命令桥传递配对包，请关闭命令调试日志并只在可信管理器中使用。手机 CLI 的 cert-request 从标准输入读取配对包，cert-poll 提交或领取，cert-status 查询本地状态，cert-renew 通过 mTLS 同步。均为 afds-agent 子命令。
2. AI 端在本机私有终端使用 Python 3.13 和 OpenSSL CLI，Windows 可使用 Git 附带的 OpenSSL。示例从源码仓库根目录执行。发布包使用实际 sdk-python 目录。为每个身份使用不同目录并限制 ACL。同一系统账户的其他程序不受路径分隔保护。

```powershell
$env:PYTHONPATH = (Resolve-Path sdk/python).Path
$clientDir = Join-Path $env:LOCALAPPDATA 'AFDS/clients/admin-codex'
python -m afds_sdk enroll --identity admin-codex --profile $clientDir
```

3. 在隐藏输入提示粘贴 client 包。比对申请端显示的完整 CSR SHA-256 与 pending 对应行，核对角色和身份。使用该行的 id 作 REQUEST_ID。发现异常时拒绝并重新生成配对包。管理员命令不通过网络暴露。

```bash
docker exec afds-issuer afds-enroll cert pending
docker exec afds-issuer afds-enroll cert approve REQUEST_ID
# 以下为独立管理操作，按需使用
docker exec afds-issuer afds-enroll cert reject REQUEST_ID
docker exec afds-issuer afds-enroll cert list
docker exec afds-issuer afds-enroll cert renew REQUEST_ID
docker exec afds-issuer afds-enroll cert revoke REQUEST_ID
```

4. 签发过程验证 CSR 签名，仅接受客户端使用的 P-256/SHA-256，重建证书主题、用途、序列号和有效期，不采用申请中的 CA 权限。批准后发放 90 天 clientAuth 证书。每次领取先核验叶证书指纹和本地密钥配对。申请待批 30 分钟，批准后允许原申请在 1 小时内领取。两端每 5 秒轮询，最多约 120 轮。AI 端安装后使用生成的 mcp.json 创建 [MCP 和 Skill](../skills/README.md)。

```powershell
# 按需继续未完成的领取、查本地状态或主动同步
python -m afds_sdk resume --profile $clientDir
python -m afds_sdk status --profile $clientDir
python -m afds_sdk renew --profile $clientDir
```

## 自动续期与吊销

运行中的手机联网工作线程与 MCP 每约 6 小时检查一次。MCP 在创建连接时也检查到期窗口。剩余 30 天内由签发服务自动续期，正常续期不用管理员操作。管理员 cert renew 可提前签发，同一时刻最多保留一个旧 pin。旧 pin 最多重叠 24 小时，且不超过原到期时间。强制提前续期前先确认终端能在窗口内同步。长期关机超过有效期或错过提前续期窗口需要重新登记。离线签发配置没有此托管能力。

cert revoke 一并撤销该登记的新旧 pin。NAS 每秒读取注册表，移除被撤销的连接和会话。实际生效取决于挂载可见性、进程运行和调度，应检查客户端已断开。注册表缺失、损坏或与静态身份冲突时撤去托管访问，保留已有静态策略。静态凭据仍按原 policy + SIGHUP 管理。吊销仅作用于本系统，不签发外部 CRL。历史失效记录在下一次创建邀请时清理。

## 迁移与回滚

现有实例先备份静态策略、证书、模块配置、客户端和容器参数。先保留可用管理入口，再启用托管注册表。新客户端独立验证后撤去旧共享 pin。保留已有 phone-main 配置时无需重新登记，但旧证书不会自动续期。若要把旧手机切换到托管身份，必须安排停机，备份并移出原 network 目录，解决静态身份冲突后配对。先恢复隐私和禁止启动名单，再开放 AI 访问。失效证书重新登记也使用新目录。需要回滚时停用新入口并恢复可信备份，不恢复已吊销的密钥或过期的注册表快照。
