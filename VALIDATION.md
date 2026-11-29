# HomeNAS Rust 验证与验收

本文是当前 Rust 主线的验证入口。旧 Node 服务的重启、恢复与测试记录已移至 [legacy/VALIDATION.md](legacy/VALIDATION.md)，不能用它判断当前 EXE 的质量。

所有命令从项目根运行。开发机需 Rust MSVC 工具链、C++ Build Tools 和 Windows SDK；浏览器验证另需 Node.js（支持内置 WebSocket）、Edge/Chrome，部分图片用例需 `npm ci` 安装开发依赖 sharp 或安装 Python Pillow。分发用户只需要 EXE。

## 第一层：进程内回归

```powershell
cargo fmt --manifest-path native/Cargo.toml -- --check
cargo test --manifest-path native/Cargo.toml --target x86_64-pc-windows-msvc
```

这些测试不启动 HomeNAS.exe、HTTP listener 或后台索引器，不访问实际用户 profile，不写自启/防火墙设置。API、WebDAV、HTTP 和照片查询测试使用临时目录与真实 SQLite schema，可在 Windows CI 中直接运行。测试结束自动清理；失败输出给出具体函数名。

| 测试位置 | 关键覆盖 |
| --- | --- |
| `api/tests.rs` | 匿名/成员权限、本机设置与主机/FRPC 边界、独立写/删授权、分享到期/撤权/列表、改密错误语义与会话失效 |
| `store/permission_tests.rs` | 授权矩阵、撤权/降权立即生效、账号 ID 复用不能恢复旧身份 |
| `dav/tests.rs` | Unicode 与共享边界、遍历/设备名/ADS/内部文件拒绝、目标 authority、一次解码、目标授权 |
| `http/tests.rs` | 请求路径百分号解码、WebDAV 网络入口、代理/隧道不能取得本机设置权限、跨站写请求拒绝 |
| `photos/timeline/tests.rs` | 查询与年份统计使用相同授权/排除条件、时区、稳定排序、游标绑定账号/筛选、相册/收藏隔离 |
| `photos/index.rs`、`photos/thumbnails.rs` | 批量扫描跳过未变项、删除清理、版本缓存、无版本/过期版本检查原图、离线命中后仍检查撤权 |
| `recycle.rs`、`store.rs`、`security.rs` | 恢复权限/账号/拒绝覆盖、只读连接与迁移失效、凭据缓存撤权与过期、短延迟及本机隔离 |
| `components/frpc/tests.rs` | 外部配置只能转发隔离网页端口、TLS/CA 路径、连接探测不注册代理、错误提示不回显秘密 |
| `backup.rs`、`activity.rs` | 加密/损坏/截断、数据库与笔记恢复、未选目录隔离、原数据保留、通知去重与恢复 |
| `cloud.rs` | 夸克文件搜索、浏览和目录管理；真实夸克授权须由用户账号手工验收 |
| `uploads.rs`、`archive.rs`、`shares.rs` | 分块会话重开、提交授权/同名保留、ZIP 层级和内部文件排除、提取码/访问次数/撤销 |
| `bookmarks.rs`、`storage_analysis.rs`、`photos/windows_image.rs` | 账号与撤权隔离、索引空间分析、系统图片解码与无效文件拒绝 |
| 其他模块内测试 | 路径、登录限流、缓存升级、加密/净化/搜索、FRPC 配置、人脸匹配与迁移、OCR |

本轮 76 项进程内测试通过，覆盖新增备份恢复、持久上传、ZIP/分享、通知、目录收藏、空间分析和 Windows 系统解码。执行结果与产物摘要见 [HomeNAS.verification.json](artifacts/HomeNAS.verification.json)。测试数量是回归范围的说明，不等于完整安全审计或真实照片精度证明。

## 第二层：构建与分发约束

```powershell
.\scripts\package-native.ps1
Get-FileHash artifacts/HomeNAS.exe -Algorithm SHA256
```

打包检查 x64 PE 导入表，拒绝动态 VC 运行库与未知非系统 DLL，输出 EXE、SHA-256 与版本文件。保留静态 CRT、内嵌 SQLite、`public/` 与城市数据。可用 `-OutputDirectory .tmp/validation-package` 先生成隔离候选，再用第三层测试验证它。

`HomeNAS.version.json` 和验证记录中的 SHA-256 必须与实际分发 EXE 一致。历史报告只证明其标注的旧摘要；不能直接继承为新产物的通过结果。

## 第三层：隔离 EXE 与浏览器回归

```powershell
python scripts/verify-native.py --exe artifacts/HomeNAS.exe
python scripts/verify-native-performance-security.py --exe artifacts/HomeNAS.exe
python scripts/verify-native-photo-startup.py --exe artifacts/HomeNAS.exe
node scripts/verify-native-browser.mjs artifacts/HomeNAS.exe
node scripts/verify-native-accounts-browser.mjs artifacts/HomeNAS.exe
node scripts/verify-native-notes-browser.mjs artifacts/HomeNAS.exe
node scripts/verify-native-features-browser.mjs artifacts/HomeNAS.exe
node scripts/verify-native-enhancements.mjs artifacts/HomeNAS.exe
node scripts/verify-native-appearance.mjs artifacts/HomeNAS.exe
node scripts/verify-transfer-queue.mjs
```

记事本浏览器专项还覆盖真实文件输入上传、剪贴板图片粘贴、鼠标点击选中与可见边框、左右旋转、保存后再次旋转及重新打开后的角度保留；浏览器实际下载的字节须与上传原图一致，并检查附件响应头、手机旋转布局和浏览器运行错误。图片选中框与布局样式只用于编辑，不写入保存的正文。

外观专项验证浅色、深色、海湾蓝和暖沙四套主题的即时应用、刷新保留、原生单选框键盘操作及同源窗口存储同步，检查正文/次要文字和主要/危险按钮普通与悬停状态的颜色对比度。覆盖桌面主要页面与弹窗，以及 390px 手机、320px 超大字体外观布局；使用临时 Rust profile，不修改实际用户偏好。

核心集成覆盖文件/授权/照片/笔记/WebDAV、重启与数据库完整性。传输安全专项覆盖冷凭据并发、gzip/304、sandbox、分享撤销、API/DAV 回收恢复、上传期间改只读和请求头期限，可加 `--models` 验证常驻 AI。安全专项 `verify-native-security.py --frpc 程序路径` 覆盖入口和限流；使用受控 FRPC 时须加 `--fixture`，报告不代表真实公网连通。

新增增强回归使用真实 EXE 与浏览器，覆盖刷新后选择原文件续传、错误前缀拒绝、文件夹层级/同名保留、目录收藏跳转、照片手动导入、分享提取码/次数与目录 ZIP 内容、加密备份及恢复副本、目录离线/恢复通知和 390px 布局。手机导入使用浏览器 File 夹具，不代表手机系统后台上传；WIC 基础测试不代表所有 HEIC/AVIF 编解码器均可用。

本机另用 libheif 项目的公开 `examples/example.heic` 验证了真实 EXE 的索引、360px 缩略图、1280×854 预览及原图字节完整性；样本 SHA-256、产物摘要与结果记录于验收证据。该结果依赖本机已安装的 Windows 编解码器，不代表干净 Windows 或所有 HEIF/AVIF 变体均可解码。

照片启动回归使用 3 万条合成索引，检查分页、筛选、时区和查询耗时；它不代表真实磁盘冷启动、原图解码或公网加载性能。后台预生成会与图片计时并发，相关报告不代表严格隔离的解码微基准。浏览器回归验证真实内嵌前端与 API，并实际创建/撤销分享和删除/恢复文件；前端 fixture 测试只证明被模拟的数据流。

其他专项脚本按修改范围选择，清单见 [scripts/README.md](scripts/README.md)。照片缓存/解码修改应补跑 `verify-native-photo-images.py` 和 `verify-native-photo-cache.mjs`。AI 修改需真实模型；FRP fixture 只证明进程编排，真实连通必须另验。

自动化使用随机端口、临时数据目录及 `--headless --test-mode --data-dir`，测试模式禁止写用户自启和防火墙。不要把测试命令改为实际业务 profile。测试脚本输出其报告路径；证据需记录命令、通过结果、产物摘要和测试范围。

## 第四层：发布前人工验收（仍待完成）

以下缺口不能由本机自动化代替。执行时填写测试日期、Windows 版本、EXE SHA-256、操作结果和脱敏证据；失败继续保持候选状态。

| 验收项 | 实测方法与通过条件 | 状态 |
| --- | --- | --- |
| 干净断网 Windows 10/11 x64 | 无 Node/Python/Rust/VC 开发环境，断网双击 EXE；完成初始化、文件读写、照片/预览、笔记和 WebDAV。基础功能无需下载组件 | 待实机 |
| 托盘与重复启动 | 正常双击打开网页；重复双击只唤起同一实例；托盘退出后 listener/进程结束 | 待交互实测 |
| 注销后登录自启 | 开启用户登录自启，真正注销 Windows 后重新登录；后台实例恢复且不重复弹网页；关闭自启后再次登录不启动 | 待实机 |
| 移动 EXE 后自启修复 | 退出后移动 EXE，手动启动新位置；核对当前用户 Run 项指向新位置；注销重登后从新路径启动，旧路径不复活 | 待实机 |
| 独立局域网设备 | 未初始化时远端不能设置；初始化后按授权访问文件与 WebDAV；关闭 LAN 后远端连接停止 | 待独立设备 |
| UAC 拒绝与端口冲突 | 拒绝防火墙提权仍能本机使用且提示清楚；占用配置端口后按界面选择新端口，拒绝更换时安全退出 | 待交互实测 |
| 真实 FRPS/HTTPS | 配置真实 FRPS、token、TLS 与 HTTPS 域名；外部网络登录/分享可用；该入口无法初始化及访问 WebDAV，断线后状态可诊断 | 待真实公网环境 |
| 真实人物相册聚类 | 获授权的多人物、多姿态/遮挡/光照相册；记录漏检、误合并、误拆分；人工命名/合并后重分析保留确认归属。明确样本与可接受标准 | 待真实样本与人工判定 |

`acceptance` 必须继续为 `candidate`，直到全部必需人工项有实际证据。可选组件已下载、PE 审查通过、合成数据或公开样例推理通过，均不能替代这些验收。
