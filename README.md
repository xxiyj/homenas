# HomeNAS — Rust Windows 便携版

今后以 **`artifacts/HomeNAS.exe`** 为运行和发布入口，后端开发以 `native/` 为准。

## 使用

双击 `artifacts/HomeNAS.exe`，或运行 `HomeNAS.cmd`。程序显示托盘并打开管理网页，默认地址为 http://localhost:4173/ 。实际地址以托盘打开的网页和当前端口设置为准。

首次运行须创建新账号。新版数据默认位于 `%LOCALAPPDATA%\HomeNAS-Rust`；旧版账号、照片索引、相册及加密笔记不会自动导入。原始共享文件可在新版重新添加目录。

登录自启在首次设置或“设置 → Windows 与组件”中开启；使用当前用户 Run 项，无需安装 Windows 服务。托盘“退出”可关闭程序。后台启动可运行 `HomeNAS.cmd background`。

使用、数据备份和选装组件见 [native/README.md](native/README.md)。开发先读 [MODULES.md](MODULES.md)，分层测试及人工验收见 [VALIDATION.md](VALIDATION.md)，验证记录见 [artifacts/HomeNAS.verification.json](artifacts/HomeNAS.verification.json)。当前仍为发布候选版。

## 开发与发布

```powershell
cargo test --manifest-path native/Cargo.toml --target x86_64-pc-windows-msvc
.\scripts\package-native.ps1
```

网页资源在 `public/`；修改后须重新编译 EXE。`src/data/` 中城市数据仍由 Rust 编译嵌入。构建产物及校验值输出到 `artifacts/`。`npm start` 仅为 EXE 启动包装；用户无需安装 Node.js。

## 旧版归档

旧 Node.js 代码和本机配置备份路径记录在 [backups/latest-legacy.json](backups/latest-legacy.json)。压缩包经过完整性校验并附 SHA-256，包含私密配置，请勿公开分发。原 Node 说明保存在 [legacy/README.md](legacy/README.md)，仅供回滚参考。

旧 `HomeNAS` WinSW 服务已停止并禁用自动启动。旧业务数据保留原位置，不删除、不自动迁移。旧 JavaScript 后端、测试、服务/恢复脚本及临时笔记已实际移入 [legacy/](legacy/ARCHIVE.md)，逐文件摘要见 [归档清单](legacy/relocation-manifest.json)。根 npm scripts 仅保留 Rust 开发/打包与 EXE 启动，不再提供 `legacy:*` 运行命令。
