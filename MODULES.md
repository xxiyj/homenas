# HomeNAS Rust 模块说明

本文描述当前维护的 Rust 实现。用户入口为 `artifacts/HomeNAS.exe`，源码入口为 `native/src/main.rs`。Node.js 后端说明已经移至 [legacy/MODULES.md](legacy/MODULES.md)，不适用于本版。

## 目录与运行边界

| 位置 | 职责 |
| --- | --- |
| `native/src/` | Rust 后端、Windows 集成、照片索引及本地推理 |
| `native/schema.sql`、`native/notes.sql` | 编译嵌入的 SQLite 建表基线；Rust profile 的增量迁移在 `store.rs` |
| `public/` | EXE 内嵌的 HTML、CSS、原生浏览器 JavaScript；修改后重新打包 |
| `src/data/` | 编译嵌入的城市数据；不是 Node 后端 |
| `scripts/` | Rust 打包、EXE 启动包装和开发验证工具；Node/Python 仅在开发机使用 |
| `artifacts/` | 分发 EXE、摘要、版本及候选验收记录 |
| `legacy/` | 停役 Node 实现、测试、服务/恢复脚本和历史说明；不参与 Rust 编译和启动 |

默认 profile 是 `%LOCALAPPDATA%\HomeNAS-Rust`，配置入口为 `locations.json`。SQLite、缩略图、缓存和加密笔记可按设置分别存放。原始共享文件位于用户选定目录；它们与索引、缓存不同，不能因清理工程而删除。旧业务数据、旧服务状态及私密快照不会被本版自动导入、迁移或清理。

## 启动与请求链路

1. `main.rs` 解析参数、选择 profile、取得单实例锁、初始化日志和 `App`。
2. Tokio 启动 HTTP、照片索引和组件后台任务；正常桌面模式由 Windows 托盘控制退出。
3. `http.rs` 在请求入口完成解码、来源判断、跨站限制和传输/迁移互斥，再分派 API、WebDAV 或内嵌静态资源。
4. `api.rs` 认证会话、分派业务操作。文件访问经 `store::permission` 和 `paths::resolve` 校验后才能读取或修改；照片和笔记有各自的业务权限检查。

| 模块 | 负责的逻辑与边界 |
| --- | --- |
| `main.rs` | 正常启动、测试模式、AI worker 子进程入口与退出协调 |
| `store.rs` | App/Store、写连接及只读连接复用、配置、账号/会话、实时目录授权、Rust 数据库增量迁移、原子写入 |
| `http.rs` | 网页与独立 WebDAV listener、FRP 专用入口、请求安全边界、上传、流式响应、Range/ETag 与缓存头 |
| `http/transport.rs` | Hyper HTTP/1 连接限制、请求头期限、读写空闲超时和优雅关闭 |
| `api.rs` | 本机首次设置、账号管理、文件操作、设置、诊断、分享链接和业务路由 |
| `api/file_operation.rs` | 网页文件/文件夹复制移动，锁外复制到隐藏暂存位置，提交前重核权限并拒绝覆盖；移动原项目进入回收站 |
| `security.rs` | 登录失败计数与限流、密码验证、可信本机/局域网来源判定 |
| `paths.rs` | Windows 路径与保留名校验、共享目录边界、应用数据保护、符号链接/重解析点限制 |
| `recycle.rs` | API/WebDAV 删除的同卷回收、持久清单、权限复核与拒绝覆盖恢复 |
| `backup.rs` | 完整版本备份、按间隔巡检源文件变化、独立副本恢复和备份路径保护；仅可信本机所有者 |
| `cloud.rs` | 夸克 OAuth 连接、加密令牌、文件搜索和目录管理；仅可信本机所有者，接口为非官方 |
| `activity.rs` | 持久任务记录、异常/恢复通知和定期维护；磁盘探测在数据库写锁外执行 |
| `uploads.rs` | 持久分块上传会话、偏移/原文件校验、同名保留、提交回执和过期清理 |
| `archive.rs`、`shares.rs` | 流式 ZIP/ZIP64、目录分享、提取码、访问次数和实时授权 |
| `storage_analysis.rs`、`bookmarks.rs` | 授权索引空间分析、账号私有目录收藏 |
| `dav.rs` | Basic 认证、Class 1 WebDAV、PROPFIND、COPY/MOVE 及 Destination 授权/路径解析；不支持 LOCK/UNLOCK |
| `notes.rs` | 独立加密笔记库、内容净化、正文搜索、附件与密钥处理 |
| `photos/` | 照片目录授权、索引、图片缓存、时间轴、相册、人物和地图，见下表 |
| `components/` | 可选组件下载/校验、AI 工作进程、FRPC 配置/进程/连接探测，见下表 |
| `inference.rs` | ONNX 运行时、图片分类及 OCR/人脸推理编排 |
| `ocr.rs` | OCR 检测、长图切片、文字旋转与识别解码 |
| `people_ai.rs` | 人脸检测/对齐、特征匹配、聚类和手动归属保留 |
| `platform.rs` | Windows 托盘、单实例、用户登录自启、UAC/防火墙与文件夹选择 |

## 照片模块

原来的 `photos.rs` 拆为以下子模块；其他业务仍通过 `crate::photos` 门面调用。跨子模块辅助函数限制在照片模块内部，避免外部依赖内部查询和缓存细节。

| 文件 | 职责 |
| --- | --- |
| `photos/mod.rs` | 公共门面、来源目录、排除规则、照片访问授权及端点分派 |
| `photos/index.rs` | 扫描循环、文件类型识别、照片元数据、EXIF/文件名日期和位置入库 |
| `photos/workers.rs` | 独立 AI 队列和后台缩略图预生成、失败退避与缓存维护 |
| `photos/thumbnails.rs` | EXIF 方向、缩放解码、缩略图/清晰预览、缓存生成及旧 WebP 缓存升级 |
| `photos/windows_image.rs` | 通过 Windows WIC 解码 HEIC/HEIF/AVIF，限制输出像素内存；编解码器由操作系统提供 |
| `photos/timeline.rs` | 权限/排除/筛选 SQL、总数和年份、稳定排序、游标分页与当前页信息补充 |
| `photos/collections.rs` | 账号私有相册、智能相册和收藏、人物与人脸指派 |
| `photos/geography.rs` | 离线城市坐标归属和权限过滤后的 GPS 照片坐标 |
| `photos/ai.rs` | AI 配置与处理版本、排队状态、照片 AI 控制接口 |

## 可选组件模块

`crate::components` 保留原来的调用接口，组件安装、FRPC 和 AI 推理分别维护。配置校验和连接探测不会直接依赖安装器内部实现。

| 文件 | 职责 |
| --- | --- |
| `components/mod.rs` | 公共门面、组件目录、文件就绪检查和安装状态 |
| `components/install.rs` | 固定版本清单、限量下载、SHA-256 校验、重试和安全解压 |
| `components/frpc/mod.rs` | FRPC 控制 API、进程启停、状态与重启监督 |
| `components/frpc/config.rs` | 托管配置、外部 TOML 白名单、TLS 设置和独立网页端口映射 |
| `components/frpc/probe.rs` | 不注册代理的连接测试、并发限制、超时及子进程/临时文件清理 |
| `components/frpc/tests.rs` | 配置边界、证书路径、探测配置与脱敏错误提示回归 |
| `components/ai.rs` | 常驻 AI 子进程通信/取消、模型会话复用、结果大小限制、入库前文件身份和模型版本复核 |

## 并发与性能约束

网页的 `public/core/transfers.js` 最多并发上传三个文件，每块 2 MiB；未完成会话在服务器保留七天，刷新/关闭/退出后重新选择原文件并校验已传内容再续传。提交保留同名文件，持久回执支持提交响应丢失后的重试；进程在文件发布与回执之间崩溃仍有重复提交窗口。`components/photo-import.js` 手动导入照片，按设备名和文件修改月份组织，不提供手机后台自动备份。`pages/health.js` 提供卷容量和索引空间分析；`pages/search.js` 聚合文件名、照片 OCR 和笔记正文。文件名搜索和目录收藏按当前授权过滤，文件列表先排序再分页。

备份与恢复共用一个后台执行名额。SQLite 快照在写锁内生成，源文件复制在锁外执行。设置中的本机备份计划选择目标磁盘/文件夹，按分钟间隔计算所选目录的路径、大小和修改时间指纹，仅在变化后生成完整版本；目录层级保留，新版本不加恢复密码。备份位置下的 `HomeNAS-Backups` 保存历史版本，旧版本不会自动清理。夸克网盘用于浏览和管理网盘文件，不参与备份计划。

索引每批最多 500 条或约一秒提交事务，大小、修改时间、类型及处理版本未变时跳过。目录遍历和 EXIF 读取在 Store 锁外进行；每小时全扫，并由文件系统通知和文件操作触发去抖扫描。城市代码在索引阶段预计算，时间轴使用排序索引，仅首页返回总数与年份；后续页标记 `summaryIncluded=false`。

Store 保留单写连接，只读请求使用独立 SQLite/笔记连接，最多复用四个空闲读连接；活跃读连接数量不设硬上限，允许嵌套读取。迁移后通过实例标识淘汰旧连接。登录及 WebDAV 的 bcrypt 在锁外执行，凭据使用进程随机密钥 HMAC 缓存五分钟，命中仍核对当前账号 UUID、密码散列、角色和实例。

只有明确匹配索引版本的图片 URL 可以直接命中缓存而不访问原图磁盘；无版本、过期版本和人脸图仍检查原文件。后台单独使用一个解码任务，不占用四个交互解码名额；失败缓存键退避一天。孤儿缩略图和预览缓存留七天宽限后清理，不清理原始文件。

AI 分析脱离扫描，使用常驻 `--ai-server` 进程复用模型。组件下载与解压在暂存区进行，最终切换时才取得迁移保护。阻塞文件操作在 `spawn_blocking` 中运行；仍有部分 API 写操作及创建/重置账号的 bcrypt 持有写锁，不能将读写分离理解为全部写操作均无阻塞。

## 需要保留的约束

- 本机权限由连接来源、Host、代理头和 tunnel 标记共同决定；FRP 的 loopback 传输不能获得初始化权限。WebDAV 拒绝外网域名、代理头与隧道入口。
- 浏览主机目录、添加共享目录及自定义 FRPC 程序/配置/CA 路径仅限可信本机。远程请求不能通过省略参数使用已经保存的自定义路径；停止隧道不受此限制。
- 目录读、写、删除权限分别检查。授权查询重新核对数据库中的账号身份，缓存的 User 不能绕过撤权、降权或账号删除后 ID 复用。
- HTTP 路径和 WebDAV Destination 各解码一次，然后交给统一路径策略。业务操作不能自行拼接未验证路径。
- 数据迁移持有独占 gate。上传提交、阻塞写操作和缓存生成持有共享 gate，任务被客户端取消也不能提前释放。下载在取得文件句柄和元数据后释放 gate；迁移保留原目录，已打开的文件可继续传输。扫描和 AI 仅在快照/提交时短暂取得保护。
- HTTP 请求头限 15 秒、100 项、64 KiB，每 listener 最多 512 个连接；读写空闲限 60 秒，持续传输没有总时长限制。静态资源 gzip/ETag 重验证，非静态响应统一 sandbox CSP，内部错误只回通用 500。
- SQLite 和网页/城市数据嵌入 EXE；根 `.cargo/config.toml` 提供静态 CRT 设置，必须从项目根运行 `scripts/package-native.ps1`。
- 发布候选限制以 [VALIDATION.md](VALIDATION.md)、[native/README.md](native/README.md) 和 [验收记录](artifacts/HomeNAS.verification.json) 为准。

安全和回归测试在对应模块旁的 `tests.rs` 中，公共隔离夹具在 `native/src/test_support.rs`。修改入口或权限策略时优先运行进程内测试，再按 [VALIDATION.md](VALIDATION.md) 扩展验证。
