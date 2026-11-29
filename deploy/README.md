# 外网访问部署

此目录是待填入真实域名的部署模板，未替你创建云主机或开放端口。需要一台 Linux VPS、Docker Compose、Node.js（仅生成配置时需要）、OpenSSL，以及指向 VPS 的域名 A/AAAA 记录。不要配置没有可用 IPv6 的 AAAA 记录。

## 1. 先在 Windows 本机初始化

运行本地 NAS，在 `http://localhost:4173` 创建所有者、明确选择共享目录。首次初始化仅允许主机本地请求；不要先把空实例接入外网。

## 2. VPS 配置

把整个 `deploy` 目录复制到 VPS，然后执行（替换域名与邮箱）：

```sh
cd deploy/vps
node configure.mjs nas.your-domain.com admin@your-domain.com
sh create-relay-cert.sh nas.your-domain.com
docker compose config --quiet
docker compose pull
docker compose up -d
```

生成器拒绝覆盖已有配置，FRP 使用随机 256 位 token。将 `windows/frpc.toml` 与 `vps/tls/server.crt` 通过 SSH 等可信通道传回 Windows，证书改名为 `C:\HomeNAS\relay-ca.crt`。不要传私钥。证书有效期 825 天，到期前需要更新服务器证书和 Windows 信任文件。

VPS 防火墙只需开放 TCP 80、443、7000 以及自己的 SSH 端口。7417 是 Docker 内部 NAS 转发端口，**不要发布至宿主机**。不要额外开放 FRP 管理后台端口。

Caddy 自动签发 HTTPS 证书；FRP 的 7000 端口使用单独的、已在 Windows 信任的 TLS 证书。HTTPS 出口在 VPS，原始文件仍在 Windows。NAS 通过 FRP 出站连接 VPS，不需要家庭公网 IP。

## 3. Windows FRP

从 [FRP 官方发布页](https://github.com/fatedier/frp/releases/tag/v0.72.0) 下载匹配 Windows 架构的客户端，将 `frpc.exe` 和生成的配置放到 `C:\HomeNAS`。检查 `frpc.toml` 中证书路径，运行：

```powershell
C:\HomeNAS\frpc.exe verify -c C:\HomeNAS\frpc.toml
```

在项目 `.env` 中设置：

```ini
HOST=127.0.0.1
TRUST_PROXY=1
FRPC_PATH=C:\HomeNAS\frpc.exe
FRPC_CONFIG=C:\HomeNAS\frpc.toml
RELAY_PUBLIC_URL=https://nas.your-domain.com
PUBLIC_BASE_URL=https://nas.your-domain.com
```

重启 NAS 服务后，所有者可进入「设置 → 外网连接」查看进程状态、最近日志并校验、停止或重启客户端。也可直接在该页选择“使用现有配置文件”，填入上述绝对路径并启用自动启动，保存后立即应用；保存后的界面配置优先于 `.env`。现有 TOML 不会被修改，建议配置 `log.to = "console"` 以在页面查看输出。

如果选择“表单生成配置”，填入相同域名、7000 端口、token 和 `C:\HomeNAS\relay-ca.crt`，本地 NAS 端口默认沿用网页端口，映射端口为 7417。表单强制启用 TLS 并验证 CA 与服务器名称（默认为 FRPS 地址）；使用 IP 连接时，TLS 服务器名称应填证书中的域名。表单只管理一个 NAS TCP 代理，需要多个代理或其他协议时使用现有配置文件。

启用时保存前执行 `frpc verify`，失败会保留旧配置和连接；验证通过不表示已连通 VPS。FRPc 自身会重连服务器，进程退出则由 NAS 按 5–60 秒退避拉起。主动停止不会触发拉起，临时启停不改变下次 NAS 启动时的自动启动选项。停止或重新应用配置会中断外网访问，建议在局域网操作。

`TRUST_PROXY=1` 仅用于上述可信代理链；若直接面向家庭网络，应关闭它。页面不会自动修改该环境变量或防火墙。客户端进程状态不能作为隧道在线证明。token 不会回传页面，但会写入数据库和生成的 TOML，需妥善保护文件和备份。

## 4. 外网验收

- 手机关闭 Wi-Fi，用移动网络登录 HTTPS 域名，检查文件列表、上传、下载和照片。
- 用家庭成员账号检查未授权目录、文件写入、原图及缩略图都无法访问。
- 未登录访问 `/api/files?rootId=1` 应返回 401。
- 停止并恢复 VPS FRP 容器，确认隧道和文件、照片页面恢复。
- Windows 服务安装后重启电脑，确认未登录 Windows 时 NAS 仍在线。
- 运行根目录的 `npm run benchmark -- https://nas.your-domain.com`，按提示输入测试账号，保存指定网络的中位数与 P95。不要把回环地址结果当外网验收结果。

本仓库在没有 VPS 和域名的环境中只验证本地功能及配置结构；HTTPS 签发、镜像拉取和断线重连需在目标环境验收。
