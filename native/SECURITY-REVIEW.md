> 历史审查：本文记录 2026-11-11 对指定摘要产物的审查，不代表当前 EXE 的全部验收。当前验证入口为 [../VALIDATION.md](../VALIDATION.md)，产物结果以 [验证记录](../artifacts/HomeNAS.verification.json) 为准。

# HomeNAS Rust 安全审查

审查日期：2026-11-11

## 访问边界

- WebDAV 仅允许直接来自私有、回环或链路本地 IP 的连接，Host 只能是 IP 或 localhost；拒绝域名、Forwarded / X-Forwarded-* / X-Real-IP 头和 FRP tunnel。共享网页端口和独立 WebDAV 端口采用相同规则。
- FRP 使用独立 loopback listener。该入口没有本机初始化权限，也不提供 WebDAV。托管配置只转发当前网页端口；外部 TOML 配置限制字段、TCP 类型、loopback localIP 和网页 localPort，拒绝 include、plugin、visitor 及其他服务端口。
- 局域网开关仍控制 LAN 监听，不要求关闭局域网访问。网页及 WebDAV 请求仍需有效会话或 Basic 认证，并执行账号、目录权限检查。

## 认证与请求限制

- 登录和 WebDAV Basic 认证共享持久化失败计数：每账号 24 小时 3 次；每来源 IP 每 15 分钟 64 次、全局每 15 分钟 128 次。账号大小写形式归一化。达到限制返回 HTTP 429，`Retry-After` 为相应窗口剩余秒数。成功认证或修改/重置密码会清除该账号的失败计数；窗口从首次失败计时，重启不清除计数。
- 未知账号执行 dummy bcrypt；用户名最多 128 字节、密码最多 72 字节。bcrypt 并发限制为 2。WebDAV 初始无 Authorization 的 challenge 不计失败。
- 登录和改密请求体上限 16 KiB，其他 JSON 上限 3 MiB；请求体读取超时 15 秒。FRP 控制动作限定 POST，写入型 API 拒绝 GET。

## 依赖审计

升级 `rusqlite` 至 0.41.1 / `libsqlite3-sys` 至 0.39.1、`quick-xml` 至 0.41.0、`zip` 至 9.5.1，修复本次扫描发现的 SQLite WAL、XML 属性解析和 ZIP 解压 advisories。`cargo audit --file native/Cargo.lock`：368 个依赖，0 条漏洞。

## 验收证据

- `cargo test --manifest-path native/Cargo.toml --target x86_64-pc-windows-msvc`：25 项通过。
- `node scripts/verify-native-browser.mjs .tmp/security-verified/HomeNAS.exe`：通过；设置页、FRP 可留空提示、桌面与 390px 布局无浏览器错误。
- `python scripts/verify-native-security.py --exe .tmp/security-verified/HomeNAS.exe --frpc E:\Cloud\HomeNAS-Rust\cache\components\frpc.exe`：通过；WebDAV 域名/转发头/路径绕过、共享与独立端口、FRP 隔离、方法权限、认证限流及跨重启计数均覆盖。
- `python scripts/verify-native.py --exe .tmp/security-verified/HomeNAS.exe`：通过；账号权限、文件、照片、笔记、WebDAV、端口切换、重启及 SQLite 完整性检查通过。
- `python scripts/verify-native-frpc.py --exe .tmp/security-verified/HomeNAS.exe --fixture`：通过；覆盖 NAS 进程的 TLS/token 错误、超时和并发探测处理。fixture 不代表真实 FRPS 或公网 HTTPS 验收。

## 发布状态与限制

- 候选 EXE：`.tmp/security-verified/HomeNAS.exe`，SHA-256 `a8c5f321b8411c84742c65549b14173fab4cb1d31288849ea210de0c5ad4c5cc`。
- 2026-11-11 18:48（Asia/Shanghai）已替换并启动 `artifacts/HomeNAS.exe`，正式 EXE 与候选 SHA-256 一致。原配置在 4174 端口提供服务；现场检查网页响应 200，WebDAV 域名、转发头和 FRP 入口请求均拒绝。旧程序与版本文件保存在 `artifacts/release-backups/security-20261111-184814/`。
- 当前环境不能启动真实 `frps.exe`，真实公网 FRP/HTTPS 连通验收待完成。干净 Windows 安装和交互式发布验收也仍待完成。
