# HomeNAS 启动入口

1. 双击 `artifacts/HomeNAS.exe`（或 `HomeNAS.cmd`）。
2. 在本机浏览器完成新版初始化；默认端口为 4173，实际地址以托盘打开的网页和当前设置为准。
3. 在初始化或设置中启用“登录后自动启动”。退出使用托盘菜单。

以后使用、开发和发布均以 Rust 版为准。完整说明见 [native/README.md](native/README.md)。旧 Node 服务已停用，旧代码和配置已备份，旧业务数据保留原位置；新版不会自动导入旧账号、相册或笔记。

新版备份：先从托盘退出，再一起备份 `%LOCALAPPDATA%\HomeNAS-Rust`、设置中迁移过的外部数据目录、笔记密钥与原始共享文件。旧版重装恢复说明见 `legacy/START-HERE.md`，不要套用于新版。
