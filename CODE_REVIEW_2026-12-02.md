# Syntra Office 代码质量评审

**评审日期** 2026-12-02　·　**版本** `main@b203f1bbafabd3fc4f69a4374c5124963b3db9a7`　·　**范围** 当前仓库

## 修复后复验

下表对应原评审的 15 个编号。原始故障、样例和发布判断保留在后文，便于比较工作区修复与评审基线。

**验收结果**　15 项均已修复。全工作区 Rust 测试通过 790 项，从最终源码重新构建服务端和浏览器资源后，Playwright 一次运行通过 174 项，含 79 项 API 用例和 95 项 Chromium 界面用例。工作区全目标 Clippy 以 `-D warnings` 通过，`cargo fmt --all -- --check` 和 `git diff --check` 通过。

Rust 默认跳过 6 项诊断与外部环境测试，其中连接池容量诊断已另行执行并通过。剩余 5 项是 release 配置下的计算容量基准和 4 项需要独立 S3 服务的测试。常规服务端测试使用本地 SQLite、隔离存储和回环 HTTP；远端 S3、Docker 镜像与生产吞吐不在本次实测范围。

| 编号 | 工作区修复 | 验收依据 |
|---|---|---|
| 01 | Calc 对整个稀疏工作表移动坐标、类型、样式、批注与合并区域，绘制时再裁剪视口 | Chromium 在双工作表导入样例上分别插行、删行、插列、删列。openpyxl 读回四份导出，原 AA60 的粗体文本 `0007` 分别位于 AA61、AA59、AB60、Z60，第二张表的 AA60 保留。[结构编辑回归](e2e/tests/office-fidelity.ui.spec.ts) |
| 02、03 | Writer、Slides、Whiteboard 接受新的远端正文时清除依赖旧版本的撤销历史。共享编辑器和 Calc 在未保存、写入中或保存失败时提示离开 | 用浏览器与独立写入者编辑两个段落，撤销后重读服务端；分别在防抖内、保存失败及写入未确认时取消离开，再保存并重开。[编辑器回归](e2e/tests/review.ui.spec.ts) |
| 04、07 | 文件读取、下载和写入事务使用有效的个人或组授权。分享、评论事件在写入通知前检查收件人偏好，广播仅发送已入库的通知 | 用不同账号验证读写、组成员变化、撤销、到期和回收。对两类事件分别开关通知，同时检查数据库列表与实时通道。[分享与通知回归](crates/server/tests/messaging_regressions.rs) |
| 05 | 普通下载、公开分享和批量下载复用当前文件表示，复制保留可识别的存储格式 | 用 python-docx、openpyxl、python-pptx 重新打开三种格式的四路 HTTP 交付结果，12/12 读到修改后的值。三份保留原件与上传内容逐字节一致。[交付逻辑](crates/server/src/handlers/file_content.rs) |
| 06 | Writer 按段落和字符位置追踪插入、删除，导出为对应位置的标准 DOCX 修订 | 在 LibreOffice 中分别接受和拒绝同一份双段落文档的全部修订。接受后为 `Al中pha`、`Bet`，拒绝后为 `Alpha`、`Beta`，两种结果都剩 0 条待审修订。[修订模型](crates/doc-engine/src/writer/revisions.rs) |
| 08、09 | VLOOKUP 区分精确和近似匹配；DOCX 通过节引用和关系目标解析默认页眉、页脚 | 真实 XLSX 上传后导出 CSV，阈值为 0、10、20 时查 15，默认、TRUE 和 FALSE 分别得到中档、中档、`#N/A`。python-docx 对照原样例与重定位样例，核对页眉、页脚文字及 PAGE 域。[公式测试](crates/doc-engine/src/calc.rs) · [DOCX 保真测试](crates/export/tests/docx_render_fidelity.rs) |
| 10 | Calc 按每页实际行列生成表格和裁剪后的图形，按实际输出计算渲染预算 | 3,000 行 × 10 列实表通过 HTTP 上传（201，1.86 秒），生成正文索引，再导出 PDF（200，6.06 秒）。逐页读取 104 页，30,000 个值均在。另用跨页样例核对合并文字出现的页码与图像可见范围。[分页实现](crates/export/src/pdf_calc.rs) |
| 11、12 | 目录分页、目录名筛选和全局正文搜索分别接入真实接口。索引随保存、恢复、重命名和删除更新，迁移为已有文档回填 | Chromium 进入第 2 页，打开文件再返回，检索不同目录同名文件与仅正文命中项。API 验证跨格式词、中文、通配符字面量、共享范围、恢复和分页总数。[搜索接口回归](e2e/tests/search.api.spec.ts) · [浏览器回归](e2e/tests/search.ui.spec.ts) |
| 13、14 | 空闲协作在 SQL 中先筛版本；目录列表一次查询取齐文档 ID 与有效分享数。收藏、最近、回收站及房间文件也复用相同的元数据查询 | 未变版本连续 50 次跳过旧正文的反序列化；独立提交的新版本可通过 WebSocket 收到。1、50、100 项的 HTTP 列表请求均借用 3 次连接（含鉴权），元数据故障返回 500。[快照读取](crates/server/src/services/collaboration.rs) · [目录测试](crates/server/tests/directory_queries.rs) |
| 15 | 根元素语言、Writer 查找替换的文案和可访问名称随界面语言更新 | Chromium 切换中英文，按中文可访问名称用键盘将“春天”替换为“秋天”。[语言和键盘测试](e2e/tests/review.ui.spec.ts) |

### 编辑行为与兼容范围

编辑器采用两项保守的内容保护行为。收到改变正文的外部版本后，基于旧正文的撤销和重做历史失效。离开仍有草稿的编辑器时，用户可取消导航继续编辑，也可确认放弃尚未保存的修改。Writer 修订验证覆盖段落、标题的字符增删和段落边界；历史全文修订没有唯一位置时保留原生元数据。外部接受与拒绝使用 LibreOffice 实测，表格及列表内部修订、桌面版 Microsoft Word 的交互仍待单独验收。

### Diesel 与 Horme

生产主库使用 Diesel 2.3、Horme 0.4.0 和有上限的 deadpool。取得数据库句柄只会克隆提供者，查询或同步事务执行时才租用连接。默认池上限为 5，同时运行和排队的操作总数上限为 10。连接获取、SQLite 锁等待和操作执行各有超时。运行中的阻塞任务持有配额直到实际退出，避免取消请求后立即放入更多后台工作。备份校验会单独打开待校验的离线 SQLite 文件，执行只读完整性检查。[数据库适配层](crates/server/src/database.rs) · [默认参数](config/default.toml) · [备份校验](crates/server/src/services/database_backup.rs)

用两个连接的真实 HTTP 服务占满连接及队列后，读、写接口返回 503；放回资源后再次读取返回 200，先前被拒绝的写入没有落库。SQLite 真正的锁等待与 SQL 错误分别返回 503、500。[连接池 HTTP 回归](crates/server/tests/database_backpressure_http.rs)

另外执行了容量分别为 1 和 5 的独立诊断，每个连接执行 33 次 SQL，结束后所有操作配额归还、连接回到空闲状态。空闲 WebSocket 仍每两秒复查凭据与版本；稳定版本跳过正文传输和解析。[容量诊断](crates/server/src/database.rs#L1418) · [协作轮询](crates/server/src/handlers/ws.rs)

### 检索性能

在同一个 SQLite 3.50.4 内存库比较旧的两条 JSON 模糊查询与当前 FTS5 三元组索引查询。每份正文为 8,244 字节，同一账号搜索无命中长词，各预热一轮并取 9 轮中位数。1,000 份文档由 9.97 ms 降至 0.27 ms，5,000 份由 49.30 ms 降至 0.26 ms。执行计划显示使用 FTS5 虚表索引。单字、双字检索对可见文本使用字面量匹配。以上为本机 SQL 时间；首次回填和后续写入都需要生成索引，线上延迟还包含存储和网络开销。[索引与触发器](migrations/031_document_search.sql) · [搜索查询](crates/server/src/handlers/search.rs)

## 提交前追加复查

以下两项是初次评审后在独立 SQLite 实例和 Chromium 中发现的工作台问题，现已修复。

| 优先级 | 修复前的行为 | 修复结果与回归覆盖 |
|---|---|---|
| P2 | Writer 打开并保存后，最近文件仍为空。活动区把访问显示为“你编辑了”。 | Writer、Calc、Slides、Whiteboard 和 PDF 在成功打开后记录当前用户的访问时间。重复打开会置顶，同一页面内的 PDF 编辑不会重复记入。只读打开显示为“你打开了”，撤权后文件从工作台消失，清空历史后重新加载仍为空。加密 PDF 在成功解锁后进入历史。[服务端处理](crates/server/src/handlers/recent.rs) · [工作台回归](e2e/tests/dashboard.ui.spec.ts) · [编辑器入口回归](e2e/tests/file_open.ui.spec.ts) · [PDF 回归](e2e/tests/pdf.ui.spec.ts) |
| P2 | 点击“从模板”会跳到普通文件页，无法选择模板。 | 工作台可选择模板、命名副本并进入对应编辑器。副本与普通新建文档共用存储和配额事务。浏览器回归核对了 Writer 副本的正文、下载内容、配额增量，以及编辑副本后模板原件的内容。[模板选择器](crates/frontend/src/pages/dashboard/templates.rs) · [创建处理](crates/server/src/handlers/templates.rs) · [工作台回归](e2e/tests/dashboard.ui.spec.ts) |

这两项修复的定向验证共通过 10 项 Chromium 回归、86 项前端 Rust 单测，以及 170 项服务端集成测试（API 146 项、目录查询 3 项、持久化 21 项）。其中，模板列表首次返回 503 后可手动重试，关闭再打开会重新获取列表；模板副本因配额不足被拒绝后，文件列表和已用配额均未增加，提升配额后可重试成功。

### 搜索命中页的内存与延迟

原查询把整页命中文档的可见正文送入 Rust，再逐条截取摘要。修复后先分页，标题命中直接返回完整标题，正文命中在 SQLite 查询中逐行生成摘要。两条路径继续执行相同的可见性检查。真实 HTTP 回归覆盖了长正文末段、中文短词、大小写不同的 Unicode 词、分页和撤权。[搜索查询](crates/server/src/handlers/search.rs) · [摘要处理](crates/server/src/database/search_excerpt.rs) · [端到端用例](e2e/tests/search.api.spec.ts)

| 命中位置 | 每页条数 | HTTP 中位延迟，修复前 → 后 | 进程峰值工作集，修复前 → 后 |
|---|---:|---:|---:|
| 标题 | 20 | 75.89 → 37.37 ms | 45.71 → 32.82 MiB |
| 标题 | 100 | 247.76 → 36.79 ms | 86.11 → 33.22 MiB |
| 正文 | 20 | 94.61 → 63.70 ms | 45.65 → 34.05 MiB |
| 正文 | 100 | 294.73 → 144.32 ms | 84.65 → 34.43 MiB |

本机 Windows 11，单客户端、调试构建、热文件缓存。100 篇合成文档各含 512 KiB 正文，正文查询词位于第 520,193 个字符。两版交错启动，每格每版使用 3 个进程和同一预置库的独立副本，每进程预热 1 次再计时 7 次。延迟含鉴权和读取完整 HTTP 响应，工作集取三个进程各自峰值的中位数。全部 192 次响应均核对了总数、页长和摘要。同期有其他项目编译，结果仅代表这组本机负载。

### 模板列表与保存

模板选择器原先会下载所有可见模板的正文。现在它通过 `GET /templates?view=summary` 仅读取模板 ID、名称、说明和文档类型。默认的 `GET /templates` 继续返回完整模板，两种响应沿用相同的排序和可见性规则。[模板接口](crates/server/src/handlers/templates.rs) · [工作台选择器](crates/frontend/src/pages/dashboard/templates.rs)

在修复前的独立服务上，80 KiB 正文的创建和更新均返回 HTTP 400。当数据库拒绝写入正文时，同时修改名称、说明和正文的请求反而返回 HTTP 200，重新读取能看到新名称和说明，正文仍是旧值。模板写入现复用文档保存的并发限制、读取超时和 20 MiB 模型预算，正文以外的请求字段仍限 64 KiB。更新在同一事务内写入所有变更并读回结果。[请求处理](crates/server/src/handlers/model_request.rs) · [持久化回归](crates/server/tests/persistence_regressions.rs)

实际 HTTP 回归中，两个各含 104 KiB 正文的可见模板，其选择器列表响应小于 1 KiB，默认列表仍返回完整正文。创建、更新超过 96 KiB 的 Writer 模板均成功；正文超过 20 MiB 或正文以外的字段超过 64 KiB 时均返回 413。注入数据库写入错误后，更新返回失败，重新读取的名称、说明、正文和时间戳均与原模板一致，解除故障后重试成功。[模板接口回归](crates/server/tests/api_tests.rs) · [工作台回归](e2e/tests/dashboard.ui.spec.ts) · [故障回归](crates/server/tests/persistence_regressions.rs)

本轮最终验证通过 326 项服务端 Rust 测试（单元 148、API 147、持久化 22、传输 7、数据库背压 2），默认跳过 1 项诊断。搜索与工作台端到端回归通过 12 项（HTTP API 8、Chromium 界面 4）。工作区全目标严格 Clippy 和格式检查通过。

### 文件夹的浏览器前进与后退

从工作台进入文件页，再连续打开两层文件夹时，原先按一次浏览器后退就会回到工作台。进入子目录和通过面包屑切换目录时，现在会写入浏览器历史。前进或后退会从 URL 恢复目录、筛选词和页码，并刷新文件列表与面包屑。Chromium 在修复前复现了跳回工作台的问题，修复后验证了两层目录的后退、前进、面包屑跳转，以及回到筛选过的列表视图。本轮前端 86 项单测、9 项 Chromium 相关回归、WASM 严格 Clippy 与格式检查均通过。[文件管理器](crates/frontend/src/pages/file_manager.rs) · [浏览器回归](e2e/tests/file_open.ui.spec.ts)

## 初次评审的发布判断

本轮记录 15 项发现，含 6 项 P1、8 项 P2、1 项 P3。建议在下一次面向用户的发布前，先修复 Calc 结构编辑和协作撤销。本地 Chromium 和服务端实测中，Calc 把 AA60 的内容从新版本删除，Writer 在撤销时把已经同步的另一段正文一起撤回。文件交付同样需要从收件人一侧验收。即使发起方看到分享成功，收件人却可能打不开文档，或拿到扩展名正确、内容格式错误的附件。

| 优先级 | 用户场景 | 直接后果 |
|---|---|---|
| P1 · 01 | Calc 插入或删除一行、一列 | 当前工作表可视区域外的单元格从保存结果消失 |
| P1 · 02 | 他人修改已同步，再撤销自己的上一步 | 用旧的整份快照覆盖对方已保存的修改 |
| P1 · 03 | 输入后立即离开主编辑器 | 防抖期间的最后一次修改丢失 |
| P1 · 04 | 把私人文件分享给另一位用户 | 分享记录建立，收件人仍无法打开内容 |
| P1 · 05 | 公开下载、批量下载或复制编辑过的 Office 文件 | 下载内容可能是内部 JSON，外部 Office 读取器无法打开 |
| P1 · 06 | Writer 开启修订后修改一小段文字 | 导出的 DOCX 可能把整篇正文作为额外的插入修订 |

P1 表示日常操作会影响内容完整性或阻断核心流程。P2 表示可重复的功能错误、容量限制或明显的资源浪费。P3 表示有明确用户影响的体验缺口。编号供排期和验收引用。

## 编辑与协作

**01 · P1　Calc 把显示范围用作删除数据的边界。** XLSX 导入和前端加载都保留完整的稀疏坐标。用户在当前工作表插删行列时，代码遍历该表的值和样式，只留下行号小于 50、列号小于 26 的条目，再按剩余键重建保存内容。即使只在 A1 上方插入一行，原来 AA60 的值也会消失。原上传文件可供找回，当前协作文档和后续交付仍受影响。**修复与验收** 将几何变换移入工作表模型，视口只控制绘制。用包含 A1、Z50、AA60 和第二个工作表的 XLSX 分别插删行列，保存、重开并用独立读取器核对值、样式与应有坐标。[导入坐标](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/export/src/xlsx.rs#L1172) · [加载单元格](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/pages/calc.rs#L943) · [网格尺寸](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/pages/calc.rs#L1013) · [移位过滤](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/pages/calc/glory_calc.rs#L809) · [保存重建](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/pages/calc/glory_calc.rs#L226)

**02 · P1　协作撤销会覆盖他人已提交的内容。** Writer、Slides 和 Whiteboard 使用共享编辑会话。A 保存后，B 新增一段内容。A 处于无本地改动状态时会采用 B 的新版本和正文，但旧撤销栈仍保存整份旧文档。A 点击撤销后，客户端带着最新版本号提交旧正文，服务端的版本检查可以正常通过。重新加载或显式接受冲突时有清栈逻辑，普通广播路径缺少相应处理。**修复与验收** 收到外部新基线时先使整份快照的旧撤销记录失效。若产品要支持跨协作版本撤销，记录可重放的本地逆操作。用两个会话编辑不同段落，确认 A 的撤销和重做均保留 B 的段落。[接收远端版本](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/pages/document_editor.rs#L128) · [快照入栈和撤销](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/pages/document_editor.rs#L269) · [保存版本](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/pages/document_editor.rs#L368) · [服务端条件更新](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/services/persistence.rs#L1195)

**03 · P1　离开主编辑器时存在丢失最后修改的窗口。** 共享编辑会话等待 1 秒触发自动保存，Calc 等待 1.5 秒。页面销毁时会取消尚未执行的定时器。主编辑器的返回和关闭入口会直接导航。用户输入后马上刷新、关闭或返回，服务端可能仍是上一版。PDF 页已有离开提醒，嵌入式 Writer 的返回动作也有单独处理。**修复与验收** 应用内导航遇到未保存或正在保存的状态时，等待确认写入或让用户选择放弃。刷新或关闭标签页时按脏状态提示。分别覆盖防抖内离开、写入未确认、保存失败后离开，重新进入后核对内容。[主编辑器定时器](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/pages/document_editor.rs#L309) · [清理](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/pages/document_editor.rs#L80) · [关闭入口](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/pages/document_editor.rs#L623) · [Calc 定时器](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/pages/calc/glory_calc.rs#L1512) · [PDF 的离开处理](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/assets/pdf-editor.js#L245)

## 文件交付、分享与通知

**04 · P1　定向分享缺少收件人读取和编辑的完整路径。** 对个人文件指定用户或组时，服务端保存收件人和权限。指定用户时还会发送文件通知。普通文件和文档的权限判定只识别私人文件所有者或房间角色，写事务也没有读取分享授权。公开令牌只适用于没有指定收件人的分享。已有 E2E 验证发起方得到 201 和正确字段，止于记录创建。**修复与验收** 在同一套有效权限规则中计算所有者、房间角色和有效用户或组分享，供读取、下载和写事务复用。以独立收件人账号打开私人文件，验证只读、读写、到期、撤销和组成员变更。[产品承诺](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/README_ZH.md#L70) · [创建分享](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/shares.rs#L161) · [文件权限](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/access.rs#L77) · [事务权限](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/services/persistence.rs#L47) · [现有测试断言](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/e2e/tests/shares.api.spec.ts#L18)

**05 · P1　同一文件的不同交付入口返回不同格式。** 导入的 DOCX、XLSX、PPTX 编辑后，服务端把最新内容写成原生 JSON。普通下载根据存储后缀和目标格式重新导出。公开分享和批量 ZIP 直接输出存储字节并沿用原文件名。批量复制还把原生字节保存到按 Office 文件名生成的新路径，之后普通下载的后缀判断也可能失效。**修复与验收** 让单文件、公开分享及批量下载共用“交付当前版本的指定格式”入口。复制时保留存储表示，明确区分当前版本与上传原件。对三种格式各修改一个可识别值，分别用独立读取器打开四种交付结果，并验证原件仍可下载。[保存路径](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/services/persistence.rs#L1131) · [普通下载](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/files.rs#L1209) · [公开下载](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/shares.rs#L798) · [批量下载](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/batch.rs#L564) · [批量复制](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/batch.rs#L813)

**06 · P1　Writer 把局部增删记成全文插入。** 启用修订后，只要纯文本发生变化，回调就把修改后的全文存入 `Insert`，位置固定为第一个块。DOCX 导出先写原有正文，再为这条修订生成单独的插入段。删除第二段的一个字也会留下全文插入标记，多次输入还会累积多个全文快照。**修复与验收** 以实际块、字符范围和增删类型记录修订，在对应的文本运行中导出。用两段文字分别插入和删除一个字符，检查标准 DOCX 的修订位置，并在外部阅读器中接受、拒绝后核对整篇正文。[编辑回调](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/pages/writer.rs#L150) · [正文及标记的输出顺序](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/export/src/docx.rs#L385) · [修订 XML](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/export/src/docx.rs#L498)

**07 · P2　关闭分享或评论通知仍会收到消息。** 偏好接口按用户与事件类型写入 `enabled`。真实评论和分享生成同名事件，公共发送服务直接写入通知表，再向在线用户广播。**修复与验收** 在统一的发送入口应用偏好，沿用无记录时默认开启的语义。用真实评论和分享分别触发一次关闭、一次重新开启后的事件，同时检查通知历史和实时消息。[偏好定义与写入](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/notification_prefs.rs#L146) · [分享事件](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/shares.rs#L227) · [评论事件](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/comments.rs#L257) · [通知落库与推送](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/services/notification.rs#L45)

## 计算、格式与打印

**08 · P2　VLOOKUP 忽略近似匹配参数。** 当前解析器可识别 `TRUE`、`FALSE`，计算时也读取第四参数，但匹配分支只检查相等。已排序的阈值 0、10、20 中查找 15，省略第四参数或传入 `TRUE` 应返回阈值 10 所在行。现有测试用确切命中的键，覆盖不到这个差别。编辑器和需要重算的导出共用该引擎。**修复与验收** 为有序首列实现近似分支，独立覆盖精确命中、两档之间、低于最小值、高于最大值和显式 `FALSE`，并核对导出的缓存值。[计算逻辑](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/doc-engine/src/calc.rs#L2730) · [已有测试](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/doc-engine/src/calc.rs#L3600) · [导出重算](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/convert.rs#L136) · [Excel 参数定义](https://support.microsoft.com/en-us/excel/use-the-table-array-argument-in-a-lookup-function)

**09 · P2　DOCX 页眉页脚依赖固定部件名。** 标准文件通过节属性的关系 ID 指向页眉或页脚。当前导入器固定读取 `word/header1.xml` 和 `word/footer1.xml`，读取失败时填空。合法的 `header2.xml` 因而可能在导入及再次导出后消失。外部发送的合同、信头和页脚版本标识都可能受影响。**修复与验收** 复用现有 OOXML 关系解析器，先覆盖单节默认页眉和页脚。对暂不支持的多节差异显示导入提示。以内容相同、部件名不同的两个外部文件核对导入结果和标准重导结果。[固定部件名](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/export/src/docx.rs#L1137) · [写入模型](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/export/src/docx.rs#L1195) · [已有关系解析](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/export/src/ooxml_import.rs#L257) · [标准关系示例](https://learn.microsoft.com/en-us/office/open-xml/word/how-to-replace-the-header-in-a-word-processing-document)

**10 · P2　多页表格 PDF 重复构造整张工作表。** 打印器为每个分页区域生成整表，再靠裁剪显示该页。以默认尺寸的 3,000 行 × 10 列为例，30,000 个格子预估 102 页，预算按 306 万个格子计算，超过 200 万的重复渲染上限。**修复与验收** 依据已有行边界只绘制当前页及与该页相交的合并区域和图形。保留资源预算，用 3,000 × 10 表格验收导出成功、首尾行完整，另测跨页合并、绘图和分页处边框。记录实际生成的单元格数。[分页及预算](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/export/src/pdf_calc.rs#L92) · [分页表面](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/export/src/pdf_calc.rs#L140) · [行列循环](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/export/src/pdf_calc.rs#L164)

## 检索、性能与可访问性

**11 · P2　用户无法通过文件界面找到排在第 51 位的条目。** 文件页只请求默认第一页，服务端默认返回 50 项。本地筛选只检查这批结果中的名字。顶部搜索框提交时跳到 `/files`，没有传入查询词，服务端已有的正文搜索也没有接入这个操作。**修复与验收** 给目录加分页或“加载更多”，区分当前目录筛选和全局搜索，保留查询词、页码及返回位置。使用至少 51 项的目录，验证能找到第 51 项、其他目录的同名项以及仅命中正文的文档。[文件页请求](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/pages/file_manager.rs#L29) · [筛选范围](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/pages/file_manager.rs#L183) · [服务端分页](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/files.rs#L137) · [顶部搜索提交](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/components/navbar.rs#L55)

**12 · P2　正文搜索匹配和展示的是序列化 JSON。** 相邻文字片段 `quarter` 和加粗的 `ly` 在 Writer 中读作一个词。SQLite 样例中，搜索 `quarterly` 返回 0 项，搜索仅作为格式字段出现的 `bold` 返回 1 项。摘要也从原始 JSON 截取。带类型与不带类型的分支各写了计数和取页两套查询，同一可见性条件共出现四次。计数失败还会以 0 继续返回。**修复与验收** 在保存、导入、恢复时事务性更新可搜索的可见文本，可从 Writer 现有纯文本提取开始，并为存量文档回填。复用同一套可见性与过滤条件。以跨样式词、中文子串、格式字段、分页总数、回收和共享范围作为回归样例。根据相同负载的执行计划选择索引策略。[JSON 持久化](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/documents.rs#L578) · [计数与分页查询](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/search.rs#L70) · [摘要](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/search.rs#L200) · [可复用的纯文本提取](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/doc-engine/src/writer.rs#L722)

**13 · P2　空闲协作连接仍反复读取和解析全文。** 每个连接每两秒重新验证资格并读取快照，快照读取正文后执行 JSON 解析，最后才比较版本。50 个稳定的空闲连接按代码推算每秒约产生 25 次全文读取和解析，即使文档无人编辑。**修复与验收** 保留资格复查和跨进程更新检测，先查版本，发生变化才取全文。若共享同文档的版本探测，仍须逐连接授权后发送。记录稳定连接的全文加载和解析次数，验证空闲时趋近于零，另一进程提交时仍能同步。[定时轮询](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/ws.rs#L256) · [读取及解析快照](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/services/collaboration.rs#L20)

**14 · P2　文件列表逐行补查关联数据，并会隐藏补查错误。** 文件主查询结束后，每一项依次查询文档 ID 和有效分享数。100 项的一页产生 1 次列表查询加 200 次补查，鉴权另计。补查遇到数据库错误时还可能显示成“没有关联文档”或分享数为零。**修复与验收** 按当前页的文件 ID 批量查询或聚合关联信息，沿用原有分享有效期条件，并传播数据库故障。分别请求 1、50、100 项，验证查询数保持常数，故障响应能与没有关联数据区分。[文档查询与响应构造](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/files.rs#L44) · [逐项等待](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/files.rs#L213) · [分享计数](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/handlers/access.rs#L16)

**15 · P3　中文界面的文档语言和部分操作名称仍是英文。** HTML 根元素固定为 `en`，前端检测、保存语言和切换后的重载没有同步这个属性。Writer 的查找、替换等命令还使用英文常量。使用中文界面的读屏用户可能听到错误发音，按中文操作名也难以定位控件。**修复与验收** 初始化和切换时同时设置根元素语言，将可见标签与可访问名称接入同一词条。以中英文分别首次打开和切换，断言根语言及关键控件名称，再用键盘完成查找替换。[根元素](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/static/index.html#L2) · [语言状态](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/i18n.rs#L47) · [界面切换](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/components/navbar.rs#L59) · [Writer 控件](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/frontend/src/pages/writer.rs#L223)

## 架构与代码复用

| 建议投入的边界 | 当前有何基础 | 首个可独立交付的改动 |
|---|---|---|
| 编辑状态与工作表模型 | 服务端在事务内校验版本并提交，前端有撤销栈、保存队列和冲突状态。通用编辑器和 Calc 对导航、保存分别处理 | 将“接受远端基线”和“离开前确认保存”作为可测试的状态转换。把行列移动下沉到模型，保留现有界面和持久化协议 |
| 文档表示与下载 | 已有原件留存、原生快照和按目标格式导出的能力，单文件下载已经组合了这些步骤 | 先让单文件和批量 ZIP 复用当前文件的交付逻辑，再迁移公开下载和复制。独立保留每个入口各自的权限检查 |
| 查询与可见性 | 已有文件权限函数和数据库观测，搜索中仍有四份可见性谓词，写事务又需要同样的业务语义 | 用同一组数据验证列表、搜索、下载和写入的一致性，再抽取可复用的权限判定和查询。写入继续在事务内复查 |
| 领域代码与视图拆分 | 7 个 crate 已分离前端、文档模型与格式转换。4 个 Rust 源文件超过 2,000 行，其中 Calc 模型 4,198 行、Calc 主视图 3,966 行（含内联测试） | 先沿 01 和 08 的缺陷拆出结构编辑与查找匹配，并从真实编辑入口调用。以行为回归和减少重复实现衡量拆分效果 |

值得保留的基础包括写入时的版本比较、协作操作回执与同事务提交、外部 Office 样例，以及 CI 对浏览器和解压后发行包的验证。当前缺口集中在“另一个人”“另一种导出入口”“显示范围之外”这些跨边界条件，已有基础设施适合直接增加这些用例。[持久化事务](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/services/persistence.rs#L1140) · [回执](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/server/src/services/persistence.rs#L1250) · [外部格式样例](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/crates/export/tests/fixtures/README.md) · [发行包验证](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/.github/workflows/ci.yml#L94) · [浏览器验证](https://github.com/taidge/syntra/blob/b203f1bbafabd3fc4f69a4374c5124963b3db9a7/.github/workflows/ci.yml#L200)

## 验证范围与复测顺序

三路并行走查分别覆盖后台业务和持久化、文档引擎和格式转换、浏览器编辑及交互。主审交叉核对了关键调用链、现有测试和真实入口。本次提交含 7 个 crate，其 `src` 目录共跟踪 185 个 Rust 文件、92,226 行代码（含内联测试）。仓库另有 29 个 SQL 迁移、33 个顶层 Rust 集成测试文件和 22 个 Playwright 测试文件。

| 本轮执行 | 结果和口径 |
|---|---|
| `cargo fmt --all -- --check` | 通过 |
| `cargo check --locked -p syntra-frontend --target wasm32-unknown-unknown`、`cargo build --locked -p syntra-server`、`pwsh ./scripts/build-frontend.ps1` | WASM 检查、原生服务端与浏览器开发构建均通过 |
| `cargo test --locked -p syntra-doc-engine -p syntra-collab -p syntra-office-ui -p syntra-export --lib` | 199 项通过，分别为文档引擎 108、协作 19、共享界面 1、导出 71 |
| `cargo test --locked -p syntra-export --tests` | 134 项通过，其中 71 项单元测试与上一行重复，另有 63 项集成测试。两次共 262 项不同测试 |
| 已有 Playwright 回归，隔离实例 | 3 项 API 和 2 项 Chromium UI 用例均通过，涵盖定向分享创建、按名搜索、搜索分页、Writer 等待自动保存后重开、Calc 保存并导出 CSV。创建分享与等待保存的正常流程均能通过，04 和 03 分别补测了收件人以及在自动保存前离开的情形 |
| 隔离服务实例，两个新账号，实际 HTTP 请求（04、07） | A 给 B 建立只读分享返回 201。A 打开文档返回 200，B 打开同一文档返回 404。B 事先关闭了分享通知，请求成功，分享后 B 的通知列表仍出现 `share / New share`。此项观察的是通知历史，实时推送另经源码核对 |
| 三种 Office 格式的实际 HTTP 交付（05） | 编辑并保存 DOCX、XLSX、PPTX 后，三个普通下载均为 ZIP 包，三个原件下载均与上传字节完全一致。对每种格式，公开分享、批量 ZIP 内的文件、副本的单文件下载，三路都能解析为带修改后标题的内部 JSON。另用 openpyxl 生成的工作簿核对，普通下载含 `xl/workbook.xml`，公开链接响应头仍声明 XLSX MIME |
| Chromium 编辑真实 XLSX（01） | 上传仅 A1 和 AA60 有值的样例，在工具栏点击插行并等自动保存完成。服务端从 A1、AA60 两个条目变为仅有 A2，AA61 没有对应条目 |
| Chromium 与独立 API 写入的交错操作（02、03） | Writer 先保存本地文字。另一次 API 提交添加独立段落，等浏览器显示该段落后点撤销。服务端接受更新，重读正文为空。随后在干净的版本 4 输入新文字并立即刷新，重开仍为版本 4，输入内容消失。此项实测主 Writer，Slides、Whiteboard 和 Calc 的适用范围按各自调用链判断 |
| Chromium 修订并检查实际导出的 DOCX（06） | 两段文本分别为 `Alpha`、`Beta`，开启修订后删除第二段末尾的 a。服务端记录第 0 块的 `Insert("Alpha\nBet")`。读取导出的标准 `word/document.xml`，三个段落依次是 `Alpha`、带插入修订的 `Alpha\nBet`、`Bet` |
| 实际导入 XLSX 后导出 CSV（08） | 输入 0、10、20 三档。精确命中 10 得到中档。查 15 时，默认、显式 TRUE 和显式 FALSE 依次得到 `#N/A`、`#N/A`、`#N/A`。前两项应为中档 |
| 标准 DOCX 部件重命名对照（09） | 复制仓库 `render-audit.docx`，同步更新默认页眉页脚的文件名、关系目标和内容类型声明。python-docx 从两份文件读到相同的中英文文本。Syntra 实际上传后，原样例有页眉和页脚，改名样例的两个字段均为空字符串 |
| 实际上传、打印 3,000 × 10 工作表（10） | openpyxl 生成 30,000 个数值单元格。上传成功，PDF 导出返回 HTTP 400，服务端错误为 `PDF repeated-page cell budget exceeded` |
| Chromium 文件筛选（11） | 在同一账号的根目录额外创建 51 份文档，用 API 从第 2 页取得名字 `check-050`。在真实文件页输入这个确切名称后，界面返回 0 项匹配 |
| Chromium 中文界面（15） | 页面重载后本地语言设置为 `zh`，读取到的根元素语言仍为 `en`。读屏实际发音未测 |
| SQLite 正文搜索样例 | Python SQLite 3.50.4 内存库应用本仓库 29 个迁移。使用与无类型筛选分支等价的查询，验证了跨样式漏检和格式字段误命中 |
| SQLite 检索成本抽样 | 单所有者，普通文档 JSON 8,244 字节，无命中词，计数加第一页查询为一轮。预热 1 轮后各测 9 轮。1,000 份文档的中位数为 21.06 ms，5,000 份为 138.30 ms。执行计划包含 `SCAN files` 和排序临时 B 树。这是本机 SQL 层样例，测试期间有编译负载，未测 HTTP 延迟或生产吞吐 |

**证据边界。** 本轮在 Windows x64、Rust 1.100.0 和 Node 24.3.0 上运行，服务使用独立回环端口、SQLite 数据库与本地存储。01–12 和 15 有上表所列的运行样例，独立样例只覆盖其中注明的格式、入口和用户动作。13、14 的工作量由源码推算。本轮未执行全量 workspace 测试、全量 E2E、Docker、真实 S3 或生产负载测试。仓库历史评审的通过记录未计入本轮结果。

先为 01–03 建立“编辑、保存、他人更新、重开”的内容断言，为 04–06 建立“收件人或外部阅读器实际能看到什么”的交付断言，再处理计算、搜索和通知。性能复测分别记录 PDF 生成的格子数、空闲协作的全文解析数、文件列表的 SQL 次数和同负载检索耗时，避免仅凭端到端总耗时判断改动效果。
