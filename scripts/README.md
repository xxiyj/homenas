# Rust 主线开发工具

本目录没有 Node 后端启动器或旧 WinSW 安装/恢复入口。用户运行 `../artifacts/HomeNAS.exe`；维护入口见 [MODULES.md](../MODULES.md) 和 [VALIDATION.md](../VALIDATION.md)。Node.js/Python 只用于开发验证。

| 工具 | 用途 |
| --- | --- |
| `start-native.ps1` | 根启动包装器调用，启动已打包 EXE |
| `package-native.ps1` | 从根配置编译/打包 Rust，审查 PE 依赖并输出摘要 |
| `verify-native.py` | 隔离 EXE 核心集成、重启与数据完整性 |
| `verify-native-security.py` | API/分享/照片方法、认证限流、WebDAV/FRP 安全专项；参数见 `--help` |
| `verify-native-performance-security.py` | gzip/304、冷凭据并发、sandbox、分享撤销、回收恢复、上传提交与请求头超时；`--models` 增加常驻真实 AI 进程检查 |
| `verify-native-photo-startup.py` | 3 万张合成索引的时间轴查询/分页/筛选回归 |
| `verify-native-photo-images.py` | JPEG/透明 PNG、EXIF 方向、原文件完整性；需 Pillow 与 baseline EXE |
| `verify-native-browser.mjs` | 真实 EXE 的设置、文件/照片/笔记入口与时间轴分页 |
| `verify-native-features-browser.mjs` | 真实 EXE 的上传/自动刷新、容量诊断、预览、复制移动及回收、统一搜索分页/定位与手机布局；OCR 文字在临时库植入，不验证推理 |
| `verify-transfer-queue.mjs` | XHR fixture：分块并发/FIFO、暂停续传、前缀校验、失败/重试、取消及退出清理 |
| `verify-native-enhancements.mjs` | 真实 EXE：刷新续传、文件夹上传、同名保留、目录收藏、照片手动导入、提取码/次数/目录 ZIP、加密备份恢复、离线通知及手机布局 |
| `verify-native-overview-access.mjs` | 隔离 EXE：首页外网开关、受控子进程启停、失败回退、状态同步、成员权限与手机布局；不代表真实公网连通 |
| `verify-native-accounts-browser.mjs`、`verify-native-notes-browser.mjs` | 账号和笔记 UI 专项 |
| `verify-native-layout-browser.mjs` | 桌面/手机布局 |
| `verify-native-appearance.mjs` | 真实 EXE：四套主题、刷新保留、跨窗口同步、键盘选择、文字/按钮对比度与手机/超大字体布局 |
| `verify-native-photo-cache.mjs` | 真实 EXE 图片缓存、版本失效和 Cookie 隔离 |
| `verify-native-components.py`、`verify-native-photo-ai.py` | 选装下载与真实模型推理；需要网络或模型目录 |
| `verify-native-frpc.py` | 真实 FRP 验证或 `--fixture` 子进程测试，二者证据不可混同 |
| `verify-map-browser.mjs`、`verify-photos-browser.mjs`、`verify-settings-browser.mjs` | 使用临时静态服务器和模拟 API 的前端 fixture |
| `verify-photo-{first-viewport,scroll,viewer,years}.mjs` | 首屏、滚动调度、查看器与年份导航 fixture |
| `headless-browser.mjs`、`browser-test-utils.mjs`、`photo-browser-probe.js` | 独立浏览器、计时/报告与前端探针辅助，不启动业务后端 |
| `build-china-map.mjs` | 城市地图资源生成 |

浏览器辅助默认使用 Edge，可设 `NAS_BROWSER_BINARY` 为 Chrome/Edge 可执行路径。运行 fixture 生成图片需要先 `npm ci`（仅开发依赖 sharp）；不要安装或启动 `legacy/` 的原始依赖。

旧服务/恢复/Node 测试工具位于 [legacy/scripts/](../legacy/scripts/)，是历史参考。原 schema 导出工具也已归档，Rust schema 与增量迁移由 `native/` 维护。
