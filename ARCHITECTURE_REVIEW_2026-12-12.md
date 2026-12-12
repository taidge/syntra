# Syntra 子项目架构与精简审查

2026-12-12 · `main@84ac415` · 允许破坏兼容性的目标设计

## 结论与处置顺序

**建议先修复白板导出包含隐藏图层的问题（F5）。** 在 800×600 的白板上只放一个隐藏文字图层，编辑视图的可见列表为空，生成的 SVG 却包含该文字。PNG 也从这份 SVG 绘制。修复前应暂停分享含隐藏内容的白板图片。

架构上，**保存成功应保证同一版本可由引擎读取**。现有 API 测试接受缺少必要字段的 Writer，Calc 的透视表命令也能生成引擎无法读取的工作表。继续扩展格式或增加编辑命令，会把这些差异传递给更多调用者。

本轮共 33 项，P0 有 7 项、P1 有 20 项、P2 有 6 项。第 9 节列出 3,284 行候选精简范围，第 10 节给出测试结果和复现样例。以下均为审查建议，未改动产品实现。

| 优先决策 | 直接后果 | 首个可合入的改动 |
|---|---|---|
| F5 统一可见图层规则 | 分享图片可能包含编辑器里看不到的内容 | 下载时过滤隐藏层，验证 SVG 源码和 PNG 像素 |
| S1、F1、E1 统一模型和引用规则 | REST 保存后，类型化导出或后续协作编辑才发现格式不对。插行后透视表也可能引用错误区域 | 在同一组测试中串起创建、修改、保存、读取、导出。先修现有生产者，再对所有入口启用严格校验 |
| F2、X1 让导出绑定版本 | Calc 可能下载旧数据，其他编辑器可能为一次下载多写一个版本 | 共用按版本导出流程，去掉 ODS 入口和无修改的 PUT |
| F3、F4 限定编辑影响范围 | 平移丢压感，改备注会改动其他幻灯片 | 按对象 ID 修改字段，给未编辑对象加相等性断言 |
| S2、C1、U1 删除兼容分支 | 一个版本能读出不同内容，一项能力存在多套处理路径 | 固化单一快照，移除旧格式读取补偿、内存提交栈和未接入菜单 |
| T1、C2 稳定验收及资源占用 | 本机默认并发两轮都有红灯，慢连接可能保留很多份文档 | 测试准备和超时断言分离，广播改成只保留最新快照 |

### 范围和方法

按 `cargo metadata --no-deps --format-version 1` 的 7 个成员划分责任，同时检查两个 Node 包、SQLite 迁移、静态资源、基准脚本、CI 和发布链。重点追踪保存、冲突、导出、图形编辑和启动迁移，未逐行审计整个仓库。下表统计 `src/**/*.rs` 物理行，含内联测试，不含独立测试、JS、CSS 和生成物。规模用于定位审查范围。

| 子项目 | Rust 文件 / 行 | 工作区内直接依赖 | 首要评审点 |
|---|---:|---|---|
| core | 6 / 3,414 | 无 | 协议类型、错误分类 |
| doc-engine | 12 / 10,415 | 无 | 编辑不变量、引用迁移 |
| collab | 4 / 1,567 | 无 | 提交所有权、订阅与在场状态 |
| export | 27 / 16,027 | doc-engine | 格式能力、保真、内存 |
| server | 96 / 45,759 | core、collab、doc-engine、export | 事务、快照、策略、事件 |
| frontend | 51 / 19,635 | doc-engine、office-ui | 四类原生编辑器、PDF 与浏览器资源 |
| office-ui | 2 / 250 | 无 | Writer 编辑面、菜单和嵌入资源 |
| 合计 | 198 / 97,067 | 依赖无环 | 工作区以外的消费者未调查 |

每项只指定一个主维度，便于按原因安排修复。**契约**关注输入、返回和版本的含义，**正确性**关注操作前后应保持的事实，**边界**关注规则归属及删除机会，**容量**关注资源随数据和并发增长的方式，**验证**关注错误能否被测试或交付过程发现。P0 为会导致错误内容、无法导出或静默丢失的主流程问题，P1 为下一轮架构调整，P2 为局部简化或能力边界。标注“实测”表示运行了对应函数或测试，其他项为代码路径审查。涉及负载的结论只描述增长机制。

## 1. core 及公共接口

### K1 · P1 · 边界 · 共享协议被数据库依赖隔开

[core 清单](crates/core/Cargo.toml#L10) 将 Diesel 设为必需依赖，只有 server 依赖 core。[服务端 DTO](crates/core/src/dto.rs#L95) 与 [浏览器类型](crates/frontend/src/state.rs#L34) 重复定义登录、文件和响应结构。文件时间一边是 DateTime，一边是 String，前端还单独有 accessed_at。字段子集可能合理，但接口演进没有共同的编译检查。

**建议与验收**　把 core 收窄为可编译到 WASM 的协议层。数据库实体、schema、连接错误、部署配置移至 server，前端保留独有的视图状态。以一份文件和认证响应同时跑服务端序列化、前端解码，检查 WASM 依赖树不引入 Diesel。无需再建通用的基础库。

### K2 · P1 · 契约 · 未识别的文档类型会被解释成白板

[DocumentType::parse_lossy](crates/core/src/models.rs#L154) 对所有剩余字符串返回 Whiteboard。[文档读取](crates/server/src/handlers/documents.rs#L413) 和 [格式分派](crates/server/src/handlers/convert.rs#L101) 都使用它，前端 [Slides 会话](crates/frontend/src/pages/slides.rs#L862) 又用 presentation 表示内部类型。新增类型或错误记录可能进入错误的编辑器。

**建议与验收**　只保留 writer、calc、slides、whiteboard 四个原生标识。存储与传输都用可失败的转换，PDF 沿用文件身份。未知存储类型返回可诊断的读取错误，未知请求类型在入口拒绝。添加新枚举项时让所有未覆盖的分派编译失败。

### K3 · P1 · 契约 · 服务可重试性由错误文案决定

[AppError](crates/core/src/error.rs#L71) 先把 Diesel/Horme 错误转成字符串，再匹配英文内容决定 503 或 500。[WS 关闭策略](crates/server/src/handlers/ws.rs#L169) 也取决于这一判断。增加日志上下文就可能改变调用者看到的语义。

**建议与验收**　在数据库适配器创建明确的 Busy、CheckoutTimeout、Capacity、Unexpected 等原因，保留原始错误链供日志使用。仅在缺少结构化信息的驱动边界解析文本。测试同一原因增加上下文后 HTTP 状态和 WS 关闭码不变，未知 SQL 错误仍失败。

## 2. server 与 SQLite

### S1 · P0 · 契约 · 保存入口没有共同的文档不变量　部分实测

[更新 DTO](crates/core/src/dto.rs#L127) 接受 Value。[REST](crates/server/src/handlers/documents.rs#L503) 经 [序列化](crates/server/src/handlers/model_request.rs#L9) 检查字节数，[WOPI](crates/server/src/handlers/wopi.rs#L400) 只在这里检查 UTF-8 与 JSON。[持久化](crates/server/src/services/persistence.rs#L1234) 有版本比较和事务，但正文仍是字符串。反观 [WS 提交](crates/server/src/services/collaboration.rs#L610) 要求能解码成引擎模型，[HTML 导出](crates/server/src/handlers/convert.rs#L110) 同样要求 WriterDocument。

[API 测试](e2e/tests/documents.api.spec.ts#L77) 明确期望只含 blocks 的对象写入、读回成功。把这份对象传给 [WriterDocument](crates/doc-engine/src/writer.rs#L10) 实测报 `missing field id`。这说明当前成功标准只能证明 JSON 可回显。另有模型上限 20 MiB 和 [协作结果上限 8 MiB](crates/server/src/services/collaboration.rs#L11)，后者检查的是[操作后的整个正文](crates/server/src/services/collaboration.rs#L184)，使较大的合法快照无法继续用小操作编辑。

**建议与验收**　由 doc-engine 的文档枚举提供解码、规范化和语义校验，返回已验证的正文及字节。提交服务按持久化类型调用它，写入事务重核类型、版本和权限。覆盖创建、模板、导入、REST、WS、WOPI、恢复。分开定义帧大小和最终模型大小。用同一错误模型验证所有入口都不改变版本、历史、配额与通知，再验证 8–20 MiB 的合法正文可继续小步编辑。保留各格式自己的导出限制。

### S2 · P1 · 正确性 · 同一版本的内容取决于读取路径和可用资源

[GET 文档](crates/server/src/handlers/documents.rs#L418) 和 [PDF 准备](crates/server/src/services/pdf_resources.rs#L20) 可能从原始 Office 文件补回布局。[Writer 补偿](crates/server/src/services/legacy_writer_layout.rs#L17) 只针对早期 v1，许可耗尽或源读取失败就退回已存内容。[GET content](crates/server/src/handlers/documents.rs#L685)、[WS](crates/server/src/services/collaboration.rs#L41) 和 [其他导出](crates/server/src/handlers/documents.rs#L789) 读取原始存储模型。两个 HTTP 读取还把解析失败转成 null，而 WS 对损坏的 JSON 报错。

**建议与验收**　删除三个运行时 legacy 布局恢复器。导入时生成唯一原生模型，旧原件若仍有价值，显式重新导入并产生新版本。统一快照读取函数，错误不可转成空白文档。相同 ID 与版本通过三个读取入口对比规范化哈希，原件离线、并发读、恢复后均须一致。PDF 只在排版阶段解析资源。

### S3 · P1 · 边界 · 提交后事件由入口决定

[REST 保存](crates/server/src/handlers/documents.rs#L526) 在完成信号后发布快照并触发 document.updated，[恢复](crates/server/src/handlers/documents.rs#L1023) 和 [WS 提交](crates/server/src/services/collaboration.rs#L206) 发布快照，[WOPI](crates/server/src/handlers/wopi.rs#L407) 直接返回版本。[Webhook](crates/server/src/services/webhook.rs#L29) 明确为尽力投递，需要查询全部活跃订阅并逐条写投递记录。订阅者无法仅依赖该事件判断所有文档更新。

**建议与验收**　用统一的提交结果产生 DocumentCommitted，携带来源、文档、版本和操作者。若保留尽力语义，集中一个分发函数即可。若承诺失败可补发，再将事件与版本同事务写入待投递表，按订阅、文档、版本去重。验证四条写路径各产生一次逻辑事件，冲突、重放不重复派发，投递故障不改变提交结果。

### S4 · P1 · 边界 · 房间角色判断被同步和异步代码分别实现

[异步读取](crates/server/src/handlers/access.rs#L39) 显式匹配 viewer、editor、admin，其他要求返回 false。[事务路径](crates/server/src/services/persistence.rs#L151) 用默认分支代表管理员级要求。当前已知等级基本相同，扩充角色时默认行为不同。[定向分享](crates/server/src/services/persistence.rs#L64) 另行按数字比较。

**建议与验收**　把所需动作与授权来源表示为枚举，由纯函数判定。读端及事务端各自读取最新事实，保留事务内复验。沿用 [ACL 矩阵](crates/server/tests/acl_matrix_regressions.rs#L1)，对同一组事实比较两端结果，覆盖房间、私人文件、定向授权、回收站及撤权。保留文件授权与命名空间授权的区别。

### S5 · P1 · 边界 · 每次启动都执行整套迁移

[启动逻辑](crates/server/src/main.rs#L191) 逐一读取清单中的 31 份 SQL。[执行器](crates/server/src/migrations.rs#L147) 拆分 SQL、根据 incomplete input 拼接片段、忽略重复 ADD COLUMN。单文件已有事务保护，但同名列的实际定义和已执行脚本内容都没有校验。[搜索视图和触发器](migrations/031_document_search.sql#L13) 使用 IF NOT EXISTS，直接修改定义会使新旧库产生不同结果。

**建议与验收**　重置到当前 schema 的单份基线，后续使用递增版本及校验和，事务内登记执行结果。采用 SQLite 整批执行并删除自写拆句器和错误文案特判。构建时嵌入迁移，去掉发布包对工作目录中 SQL 文件的依赖。验证第二次启动零迁移、校验和改变拒绝启动、失败无部分登记、双实例启动只应用一次。旧库保留可读备份，显式导入新库。

## 3. doc-engine

### E1 · P0 · 正确性 · 插行移动了数据，关联规则仍留在旧坐标　实测

[Workbook::apply_axis_edit](crates/doc-engine/src/calc.rs#L84) 更新跨表公式和命名范围，[Sheet::apply_axis_edit](crates/doc-engine/src/calc/structure.rs#L186) 处理单元格、尺寸、合并和绘图，遗漏[条件格式](crates/doc-engine/src/calc.rs#L666)、[数据校验](crates/doc-engine/src/calc.rs#L751)及透视表范围、字段列、输出锚点。[前端实现](crates/frontend/src/pages/calc/structure.rs#L138) 也自行更新多个集合。实测在第 1 行之前插入一行后，原数据 A2 移到 A3，透视表源仍从 A2 开始。

**建议与验收**　由引擎生成一次轴编辑计划，所有引用按点、范围、字段列三类变换。定义删除整个引用、删除字段列的失效行为，校验完再应用。前端提交命令并接收变更集，删除本地 JSON 坐标重写。对插入、部分删除、完全删除、撤销和跨表导出做表驱动测试。

### E2 · P1 · 正确性 · 透视表刷新无法清除旧结果　实测

[refresh_pivot](crates/doc-engine/src/calc.rs#L134) 只写当前分组，[PivotTable](crates/doc-engine/src/calc.rs#L1127) 没有上次输出区域。A、B 各 7，第一次刷新后将 B 改成 A，再刷新实际输出仍为两行 `A,14` 和 `B,7`。直接清空整列又可能误删无关单元格。

**建议与验收**　透视表拥有明确的结果区域，刷新先计算新结果、检查目标冲突，再替换自己拥有的区域。若允许直接编辑结果，先定义解除绑定的行为。测试 2→1→0 组，旧尾部消失，周围用户数据和格式不变。

### E3 · P1 · 契约 · 常量与公式缓存共享写接口　实测

[set_cell 和 set_formula](crates/doc-engine/src/calc.rs#L298) 分别只改 value 和 formula。先写 `=2+3`，再用 set_cell 写入 99，重算得到 5。这个行为可以用于填充公式缓存，却不满足“改成常量”的语义。[透视表刷新](crates/doc-engine/src/calc.rs#L177) 也用 set_cell。本次复现针对引擎 API，未据此判定所有 UI 输入都会回退。

**建议与验收**　用 Literal 和 Formula 两种内容表达互斥状态，缓存从输入分离。限制缓存写入仅由重算和导入路径使用。测试公式改常量后重算仍为 99，修改公式使旧缓存失效，导入带缓存公式能够重算。

### E4 · P2 · 正确性 · 空路径给出反向极值边界　实测

[Whiteboard::bounding_box](crates/doc-engine/src/whiteboard.rs#L58) 给每条路径分配 x、y 两个向量，空路径也设置 found。只有一条空路径时，返回的最小坐标为 f64::MAX，最大坐标为 f64::MIN。文本又按固定 100×20 计算，无法作为精确裁切范围。

**建议与验收**　单次遍历累积可选矩形，无有效点时返回画布边界。明确区分几何估计和包含字体、旋转、描边的视觉边界。测试空路径、单点、负坐标、混合图层，保证边界有序且有限。

## 4. collab 与持久化协作

### C1 · P1 · 边界 · 同时维护两套提交和撤销模型

[CollabManager](crates/collab/src/manager.rs#L84) 暴露内存 apply、undo、redo，[会话](crates/collab/src/session.rs#L194) 保存日志、去重和撤销栈。但 [WS](crates/server/src/handlers/ws.rs#L292) 走服务端持久化提交，客户端 Undo/Redo 落到不支持分支，提交后 [publish_snapshot](crates/collab/src/manager.rs#L126) 重置内存历史。工作区内没找到生产调用者使用这套内存提交。服务端仍在 [rebase_operation](crates/server/src/services/collaboration.rs#L372) 使用 Operation::transform，不能整包删除。

**建议与验收**　移除内存提交、逆操作栈、重复的去重逻辑与无人处理的消息。collab 保留协议、纯操作变换、订阅和在场状态，把服务端纯路径变换及分段删除迁回同一实现。server 独占持久化提交、回执和历史。保留并发删除和插入收敛、重复回执、延迟旧快照、会话回收测试。浏览器现有整份保存和外部操作客户端继续使用同一版本序列。

### C2 · P1 · 容量 · 快照队列按条计费，轮询按连接增长

[会话](crates/collab/src/session.rs#L124) 用容量 1024 的广播队列混装整个 JSON 快照和光标事件。[每个 WS](crates/server/src/handlers/ws.rs#L249) 每两秒复验并调用 snapshot_after，收到广播还会复验和序列化。[SQL](crates/server/src/services/collaboration.rs#L26) 已按版本过滤，空闲连接不会反序列化全文，但同文档 N 个连接仍有约 N/2 次每秒版本查询。慢订阅者可让多份旧快照驻留。没有实测峰值内存。

**建议与验收**　文档快照用 watch 只保留最新的共享不可变值，光标按用户合并，ACK 走独立可靠的发送路径。按文档共享跨实例版本探测，逐连接保留授权复验。用同一文档 1、10、100 个连接加慢读者比较查询数、队列字节、RSS 和收敛版本。撤权后不得发送新正文。

### C3 · P1 · 正确性 · 新加入和重连没有完整成员基线

[join](crates/collab/src/session.rs#L145) 先通知已有订阅者，再给新连接订阅。首帧和落后重同步只发 [DocumentState](crates/server/src/handlers/ws.rs#L199)。[前端](crates/frontend/src/pages/document_editor.rs#L215) 从空列表增删，CursorUpdate 仅更新已知人，[标题栏](crates/frontend/src/pages/document_editor.rs#L532) 直接显示该列表。A 先进入、B 后进入时，B 缺少 A。断线期间离开的人也可能继续显示。

**建议与验收**　订阅和抓取参与者基线在同一个会话锁内完成，首连、重连、落后时整体替换。按用户第一条和最后一条连接发加入和离开。验证 A/B 两端、同账号双标签页、断线中离开及重连。若部署多实例，要明确参与者范围或增加跨实例租约，当前文档版本轮询不会同步人员名单。

## 5. frontend 与浏览器资源

### F1 · P0 · 契约 · Calc 新建透视表存在两个独立的导出阻断点　部分实测

[Pivot summary](crates/frontend/src/pages/calc/glory_calc.rs#L2179) 写入仅含 id、name、cells 的目标表。由于对象已存在，[serialize_raw](crates/frontend/src/pages/calc/glory_calc.rs#L241) 跳过默认构造，后来仅补 name、cells、merged_cells。按此形状交给 [Sheet](crates/doc-engine/src/calc.rs#L213) 实测缺 column_widths，此外还有行高、冻结和条件格式等必填字段。

即便补齐工作表，UI 把 Group/Sum 写在第 0 行、数据从第 1 行开始，却把 target.row 记成 0。[XLSX 构建器](crates/export/src/xlsx_pivots.rs#L49) 需要源和目标的首条数据之前有表头。使用完整表、有效源起点和该目标坐标实测仍被拒绝。另有 [UI](crates/frontend/src/pages/calc/glory_calc.rs#L418) 把数字文本按数值求和、[引擎](crates/doc-engine/src/calc.rs#L148) 只累加 Number 的差异。

**建议与验收**　引擎提供创建透视表命令，调用 Sheet::new，显式区分表头与数据区，并复用 E2 的聚合规则。UI 只传选择范围和字段。没有表头时明确提示或生成表头。用浏览器建立透视表、保存、重开、刷新、导出 XLSX，由外部读取器验证字段、范围和合计。覆盖第 0 行起选和数字文本。

### F2 · P0 · 正确性 · 导出可能早于保存，也可能无修改就创建版本

[Calc 导出](crates/frontend/src/pages/calc/glory_calc.rs#L1924) 直接请求服务器，[自动保存](crates/frontend/src/pages/calc/glory_calc.rs#L1561) 延迟 1500 ms，且可能等计算完成。编辑后立刻导出可读到旧版本。其他三种编辑器的 [export](crates/frontend/src/pages/document_editor.rs#L479) 无条件调 save，[取快照](crates/frontend/src/pages/document_editor.rs#L363) 不检查 dirty。干净文档也会 PUT 并[增加版本](crates/server/src/services/persistence.rs#L1249)，只读用户还可能先遇到写权限错误。两边的[下载请求](crates/frontend/src/state.rs#L437) 都不携带版本，[服务端](crates/server/src/handlers/documents.rs#L750) 只读取当前行，保存与下载之间再有远端提交也会串版。

**建议与验收**　统一“导出当前编辑结果”流程。干净文档直接导出，脏文档等待计算与保存确认，冲突或结果未确认时停止。携带目标版本，服务端读取指定快照或明确返回版本冲突。测试只读下载、连续下载零新增版本、延迟 PUT 后导出包含新值、第三方抢先提交时不静默换版。用同一状态机处理保存确认，Calc 保留独有的三方合并。

### F3 · P0 · 正确性 · 白板平移笔迹会丢失压感　实测

[投影](crates/frontend/src/pages/whiteboard.rs#L14) 把点降为 x/y 数组，[反向转换](crates/frontend/src/pages/whiteboard.rs#L65) 把 pressure 填 null。[合并](crates/frontend/src/pages/whiteboard.rs#L118) 仅保留未变字段，所以静止笔迹可保持原值，[拖动](crates/frontend/src/pages/whiteboard.rs#L817) 后整组点被覆盖。两点压感 0.7、0.5 平移一单位后均为 null。该合并还对每个元素查找和删除数组成员，最坏为平方级。

**建议与验收**　直接对指定图层、笔迹 ID 执行 Translate，原地更新坐标并保留点属性，预览只持有位移。将保存后除坐标外的对象相等性作为断言。补充锁定、隐藏、复制和撤销用例。

### F4 · P0 · 正确性 · Slides 修改备注会污染其他页面　实测

[edit_slide](crates/frontend/src/pages/slides.rs#L488) 每次投影整套幻灯片，按[前两个文本框](crates/frontend/src/pages/slides.rs#L116) 推断标题和正文，再对[每一张](crates/frontend/src/pages/slides.rs#L219) 补齐两个文本框。两张 Blank 仅改第一页备注，第二页元素实测由 0 变为 2。导入的页脚或标注也不一定是标题。逐页按 ID 线性查找还会随页数平方增长。

**建议与验收**　按 slide_id 更新 notes。标题和正文绑定显式占位符或 element_id，只在用户执行插入时创建对象。删除简化 DTO 到完整页面的全量回写。断言改备注前后除目标字段及修改时间外模型完全一致，覆盖空白页、纯图片页、多个文本框和重排。

### F5 · P0 · 正确性 · 白板 SVG 包含隐藏图层，PNG 使用相同输入　实测 SVG

[编辑视图](crates/frontend/src/pages/whiteboard.rs#L724) 使用 board_visible_elements，[SVG 与 PNG 按钮](crates/frontend/src/pages/whiteboard.rs#L1073) 却调用 [board_elements](crates/frontend/src/pages/whiteboard.rs#L575) 展开全部图层。实测 800×600 画布只放一条隐藏文字 HIDDEN_LABEL，可见元素数为 0，生成的 SVG 中仍找到该文字。[SVG](crates/frontend/src/pages/whiteboard.rs#L353) 和 [PNG 画布](crates/frontend/src/pages/whiteboard.rs#L514) 还固定使用 1920×1080，展平时丢失图层 opacity。[PDF](crates/export/src/pdf_canvas.rs#L325) 已单独读取尺寸、过滤隐藏层并应用透明度。

**建议与验收**　先让下载只取可见元素。随后把画布尺寸和可见图层组保留到渲染结束，预览、SVG、PNG、PDF 共用图层筛选和变换。隐藏标记连 SVG 源码中也不能出现。用可见、隐藏、半透明且重叠的三层，检查 SVG 内容、PNG 像素和尺寸、PDF 输出。PNG 尚未在浏览器中做像素验证。

### F6 · P1 · 容量 · Calc 将可见窗口当作操作上限

[网格常量](crates/frontend/src/pages/calc.rs#L890) 是 26 列、50 行，[跳转](crates/frontend/src/pages/calc/glory_calc.rs#L2210) 以此拒绝越界地址，[网格构建](crates/frontend/src/pages/calc/glory_calc.rs#L2754) 逐行生成控件。与引擎能保存和导出的范围不同。这里的风险是无法定位和编辑远端单元格，不能推断加载时已丢失这些数据。

**建议与验收**　用引擎坐标定义数据范围，窗口只负责虚拟滚动、冻结和命中测试。复用 [CellRef](crates/doc-engine/src/calc.rs#L445) 处理多字符列名。打开 AA60 和远端稀疏坐标，能跳转、修改、撤销并重开，活跃控件数量只随视口变化。

### F7 · P2 · 容量 · PDF 转换重复扫描文本

[转换入口](crates/frontend/assets/pdf-editor.js#L494) 逐页取文本，遇到首个无文本页再调用 [recognizePdfPages](crates/frontend/assets/pdf-ocr.js#L37)，后者从第一页开始重新读取。若最后一页才需 OCR，前面的文本页会经过两遍读取和判断。取消按钮和 OCR 取消信号也只在首次扫描结束后启用。

**建议与验收**　合并为一次可取消的页迭代，复用已抽取文本，遇到空页再惰性初始化 OCR。保留纯文本文件的服务端转换语义，以及现有页数和字节预算。用一个只有末页需 OCR 的文件对 getTextContent 计数，并验证首次扫描可取消、纯文本不启动 OCR。

## 6. office-ui 与 Writer

### U1 · P1 · 边界 · 菜单测试验证了未挂载的实现

[office-ui](crates/office-ui/src/lib.rs#L190) 提供 menus、embedded_menus，后者从本地化键末段推导命令而忽略 cmd。[Menubar](crates/frontend/src/components/menubar.rs#L5) 引用 menus，但仓库内没有找到对该组件的调用。实际走 [editor_menus](crates/frontend/src/pages/document_editor.rs#L620) 和 [Calc 菜单](crates/frontend/src/pages/calc/glory_calc.rs#L1945)。[内嵌菜单测试](crates/office-ui/src/lib.rs#L223) 通过仍发现了 X1 的失配。

**建议与验收**　按本仓库交付范围删除未挂载的 Menubar、旧菜单定义、嵌入命令栏和 reader 资源。保留 [Writer WASM 绑定](crates/office-ui/src/writer.rs#L3) 和真实 writer-surface.js。若无独立消费者，将这两项移入 frontend 并撤销 office-ui crate。用实际渲染的命令和对应处理器做契约测试，命令 ID 不再依赖翻译键。上述删除会中断仓库外旧嵌入接口。

### U2 · P1 · 容量 · Writer 每次输入跨边界传递整份文档

[JS emit](crates/office-ui/assets/writer-surface.js#L558) 读取全量 outerHTML、克隆模型、遍历正文并计算签名。未变块已有复用判断，但仍做整份序列化。[Rust 桥](crates/frontend/src/pages/writer_surface.rs#L58) 解析后又把整份模型写回 JS。[通用历史](crates/frontend/src/pages/document_editor.rs#L315) 保留 32 份快照，replace 的 _previous 参数未使用。[Calc](crates/frontend/src/pages/calc/glory_calc.rs#L219) 最多保留 100 组 snapshot 和 content。条数上限无法保证字节上限。

**建议与验收**　先删无用参数和额外 clone，增加历史字节预算、合并连续输入。再用块 ID 和基线版本传递局部变更，仅首载、整体替换与基线失配时全量同步。保留 IME 合成期间保护、全文替换的非文本块保留和修订行为。对等量输入记录跨桥字节、输入延迟、历史峰值，测试撤销后与原模型相等。

### U3 · P2 · 边界 · 两套行高计算要同步维护

[JS officeLineBox](crates/office-ui/assets/writer-surface.js#L74) 和 [Rust office_line_box](crates/doc-engine/src/writer.rs#L338) 各自完成字体名归一、字号裁剪、CJK 系数、twip 取整和基线选择。[PDF](crates/export/src/pdf_writer.rs#L214) 使用 Rust 结果。两边分别用 JS Number 和 Rust 浮点参数，边界取整有漂移风险，本次未测得具体像素差。

**建议与验收**　让 Rust 批量计算变更段落的排版指标，JS 专注 DOM、选区、字体加载和测量。先共享中文、混排、精确行高、缺字体和临界舍入的测试向量，再删除第二份计算逻辑。避免为每个 run 单独跨 WASM 边界。

## 7. export

### X1 · P1 · 契约 · 工具栏列出了不可执行的 ODS 导出

[Calc](crates/frontend/src/pages/calc/glory_calc.rs#L1924) 把 ods 和 xlsx、csv、pdf 一并绑定到下载动作并[渲染](crates/frontend/src/pages/calc/glory_calc.rs#L2478)。[扩展名解析](crates/export/src/format.rs#L62) 没有 ods，[服务器](crates/server/src/handlers/documents.rs#L730) 会拒绝。反方向，Png/Svg 是可识别扩展名，但未由[文档服务端分派器](crates/server/src/handlers/convert.rs#L105) 执行，当前实际由白板浏览器端生成。

**建议与验收**　删除 ODS 按钮。定义按文档类型、格式、执行位置区分的能力表，前端据此列出动作，服务端仅注册能执行的组合。浏览器测试遍历全部启用的按钮，检查文件签名、MIME 和正文。识别扩展名本身不构成导出能力。

### X2 · P1 · 容量 · XLSX 和 PPTX 为私有模型缓存重打整个包

[XLSX](crates/export/src/xlsx.rs#L190) 先构造 NativeWorkbook 做预算检查，[写入时](crates/export/src/xlsx.rs#L521) 再构造一次。[seal](crates/export/src/native_package.rs#L18) 将第一次压缩的包完全解出、保留各部件、计算哈希、再压缩。[PPTX](crates/export/src/pptx.rs#L240) 同用此路径。缓存让未改动文件可以还原更多原生字段，[校验哈希](crates/export/src/native_package.rs#L77) 对外部修改回退有价值。

**建议与验收**　保留缓存语义，改成顺序写部件时同时更新哈希，最后写模型及摘要清单，只 finish 一次。模型只构造一次，写入器统一计量。对大图、稀疏表比较 CPU、峰值 RSS、压缩次数。必须同时通过缓存命中、外部修改回退、移除私有部件后外部读取三类验证。

### X3 · P2 · 契约 · CSV 导入的自动推断不可关闭　实测

[csv_lines](crates/export/src/csv.rs#L112) 去掉引号，[parse_cell_value](crates/export/src/csv.rs#L169) 再无条件 trim 和猜测类型。输入 `"00123","   ","true"` 经 csv_to_sheet 和 sheet_to_csv 实测变成 `123,,TRUE`。仓库里只找到测试直接调用 csv_to_sheet，这条结论限于库接口。[服务端](crates/server/src/handlers/convert.rs#L137) 为 CSV 导出设置 500 万稠密格上限，而 [sheet_to_csv](crates/export/src/csv.rs#L11) 本身没有该约束。

**建议与验收**　若不交付 CSV 导入，直接删除未接入的解析器并修正能力说明。保留时默认按文本读，类型推断由明确选项开启，区分空字段和空白字符串。导出改为带预算的流式写入，将面积限制放在格式层。用前导零、空白、换行、稀疏远端单元格验收。

## 8. E2E、基准与交付

### T1 · P1 · 验证 · 功能测试受数据库初始化时间影响　实测

[协作测试](crates/server/src/services/collaboration.rs#L1006) 用单连接池和 100 ms checkout 超时。默认并发两轮都在 1017 行建表时收到 database checkout timed out，尚未执行快照断言。首轮另有 [过期预留](crates/server/src/services/maintenance.rs#L733) 和 [跨实例 GC](crates/server/src/services/maintenance.rs#L1329) 两项失败，第二轮未复现这两项。串行及 4 线程均通过。现有证据无法判断两项维护测试的根因，也不能证明生产连接池有相同故障。

**建议与验收**　功能测试用统一 fixture 完成连接预热和建表，再开始测行为。专测超时的用例使用同步栅栏制造确定的等待，保留生产超时配置。记录失败发生在准备、争用还是断言阶段。默认并发重复运行 10 次，另跑受控并发的背压测试。临时降低并发可用于诊断，不能作为唯一修复。

### T2 · P1 · 验证 · 浏览器测试缺少贯穿操作的结果断言

[文档 API 测试](e2e/tests/documents.api.spec.ts#L77) 写入简化 JSON 后只对比回显，[导出测试](e2e/tests/documents.api.spec.ts#L138) 又另建文档。[文件夹测试](e2e/tests/folders.api.spec.ts#L104) 同时接受 200 和 404，父目录删除后仅验证子列表为空，未验证子对象确实在回收站且可恢复。[Playwright](e2e/playwright.config.ts#L9) 全局单 worker，CI 最多重试两次。

**建议与验收**　基于创建响应编辑真实模型，用同一个 ID 验证保存、重开、导出并读取正文。回收站断言绑定明确产品契约，检查子项 ID 与还原后的父子关系。加入 F1–F5 场景，至少包含两个独立浏览器上下文和人为延迟的保存响应。升级关键路径以首轮结果为准，测试数据按用例隔离后再开放并发。

### T3 · P2 · 验证 · 现有基准未测到协作和重型导出的成本

[HTTP 基准说明](tests/benchmark/README.md#L22) 的写入为独立 Writer，热点使用 [export/json](scripts/benchmark-http.py#L243)。这能测 HTTP 和存储压力，但 JSON 导出直接返回原字符串，不经过 X2 的打包，也没有 C2 的多人订阅与慢消费者。

**建议与验收**　保留现有对照组，新增同文档多连接和 XLSX/PPTX 含媒体两组。固定输入摘要、并发、预热、样本数、构建模式，输出成功与失败数、p95、RSS、广播滞后和版本收敛。用同机同构建的前后对照决定是否进一步拆分工作进程。没有本轮实测前不设绝对性能目标。

### T4 · P1 · 正确性 · 静态缓存没有绑定发布版本

[Service Worker](static/service-worker.js#L1) 固定 shell-v2，根页与 index.html 缓存优先。[实际页面](static/index.html#L14) 引用 /assets/ 下的 CSS 及 /bootstrap.js，[引导脚本](static/bootstrap.js#L1) 再导入 WASM glue，这些路径均未进入该 shell 缓存规则。仅更新 HTML 或应用资源时，已安装的 worker 可以继续返回旧 HTML，离线也没有完整启动依赖。[若干界面测试](e2e/tests/layout.ui.spec.ts#L4) 阻止了 worker。

**建议与验收**　若不要求离线启动，移除这套缓存策略，给已有注册提供一次清理版本。若要求离线，构建产出带哈希的资源清单，按版本原子切换，导航在线优先。用同一浏览器配置从 A 升到 B，验证不清缓存也能启动，离线时符合所选能力承诺。

### T5 · P2 · 边界 · CI 与 Release 复制打包任务，目录内容可跨构建残留

[CI 第 63–112 行](.github/workflows/ci.yml#L63) 与 [Release 第 32–81 行](.github/workflows/release.yml#L32) 有连续 50 行相同的构建、解压验证及产物处理。[前端构建](scripts/build-frontend.ps1#L28) 向既有目录覆盖复制，[打包](scripts/package.ps1#L18) 检查少数必需文件后复制整个目录。复用输出目录时，已从源码删除的资源可能继续进入 ZIP。

**建议与验收**　抽取一个可复用构建任务，发布只消费已验证归档。每次在项目正常产物目录下建立独立的本次输出，按构建清单装包，检查 PDF/OCR、WASM 及动态加载片段。对照干净构建与增量构建的归档路径集，在第二次构建前删一个测试资源，确认归档中消失。保留两个平台的解压启动和浏览器冒烟测试。

## 9. 可以直接安排的精简工作

| 处置范围 | 可审阅规模与依据 | 必须保留的能力 |
|---|---|---|
| S2 移除三个旧导入恢复器 | [Writer](crates/server/src/services/legacy_writer_layout.rs#L1) 946 行、[Slides](crates/server/src/services/legacy_slides_layout.rs#L1) 897 行、[Calc](crates/server/src/services/legacy_calc_layout.rs#L1) 486 行。共 2,329 行，其中首个测试模块前合计 1,638 行 | 当前导入器、不可变原件下载、显式重新导入、PDF 资源解析 |
| U1 删除旧嵌入资产 | [命令栏 JS](crates/office-ui/assets/command-bar.js#L1) 332 行、[CSS](crates/office-ui/assets/command-bar.css#L1) 241 行、[嵌入 Writer](crates/office-ui/assets/embedded-writer.js#L1) 185 行、[Reader](crates/office-ui/assets/reader.js#L1) 163 行，共 921 行 | 实际使用的 Writer 编辑面、绑定及生命周期清理 |
| U1 删除旧菜单 | [旧前端组件](crates/frontend/src/components/menubar.rs#L1) 34 行，另有 office-ui 中的菜单和导出常量，后者未计入数量 | 当前编辑器命令和键盘行为，补真实菜单测试 |
| C1 收回第二套提交权 | 只删除内存历史、undo/redo、无调用的发送与接收分支，不按整个 crate 计量 | [纯操作变换](crates/collab/src/operation.rs#L91)、[持久化消息回归](crates/server/tests/messaging_regressions.rs#L1)、重同步、幂等回执 |
| S5、T5 合并重复基础设施 | 删除旧 SQL 拆句和重复执行逻辑，归并两套归档流程 | 事务原子性、启动失败定位、发布验收覆盖 |

前三行合计 **3,284 行候选范围**，含旧恢复器内联测试。这个数未扣替代实现，不能当作净删行数、性能提升或安装包缩小量。范围以仓库内调用和交付路径为准。引擎测试中的旧格式样本可转成新入口拒绝旧格式或显式重新导入的用例。

### 推荐实施顺序

1. **把错误固定成测试**。先补 F5 的隐藏文字断言并修复，再覆盖 F3/F4、F1/E1、F2。同步处理 T1，让红灯能指向真实失败。
2. **收紧写入和导出契约**。先修正 UI、模板、测试数据等生产者，再引入 K1/K2、S1 和 X1。持久化保留现有版本比较、事务内复验、配额、原件和回收机制。无须双写新旧模型。
3. **删除重复路径**。执行 S2、U1、C1、S5。先对原生模型和外部格式分别做回归，再删除旧路径。外部 Office 文件兼容仍是产品能力，删除的是内部历史表示。
4. **按实测优化**。用 T3 建立基线，依次验证 C2、U2、X2。在现有单体和 SQLite 内先消除重复计算与复制。仅当剩余瓶颈有数据支持时再改变进程或存储拓扑。

目标依赖关系保持简单。core 承载传输契约，doc-engine 拥有文档语义和编辑命令，export 只读取经过校验的模型，collab 只处理协议、变换和会话，server 负责事务、事件与权限，frontend 保存交互状态和待提交的局部变更。PDF 继续使用二进制与 ETag，避免为了统一原生文档而引入另一层转换。

## 10. 验证记录与复核方式

环境为 Windows，沿用仓库锁文件、调用者环境和 Cargo 正常配置。以下命令在工作区根目录执行，重复运行的同一测试只按一项统计。

| 测试 | 结果 |
|---|---|
| collab、doc-engine、export、office-ui 库测试 | 19、133、74、1，合计 227 通过 |
| core、frontend SSR、server 库测试 | core 1、frontend 91 均通过。server 默认并发两次分别为 147 通过 / 3 失败 / 1 忽略及 149 通过 / 1 失败 / 1 忽略。串行与 4 线程各 150 通过、1 忽略 |
| export 集成测试 | 79 通过。另有 74 个已包含在首行的库测试 |
| 合计 | 受控并发下共 548 个不同测试通过，1 个[显式忽略的诊断](crates/server/src/database.rs#L1420)。默认并发仍有失败 |

```powershell
cargo metadata --no-deps --format-version 1
cargo test --locked -p syntra-collab -p syntra-doc-engine -p syntra-office-ui -p syntra-export --lib --quiet
cargo test --locked -p syntra-core -p syntra-frontend -p syntra-server --features syntra-frontend/ssr --lib --quiet
cargo test --locked -p syntra-core -p syntra-frontend -p syntra-server --features syntra-frontend/ssr --lib --quiet -- --test-threads=1
cargo test --locked -p syntra-core -p syntra-frontend -p syntra-server --features syntra-frontend/ssr --lib --quiet -- --test-threads=4
cargo test --locked -p syntra-export --tests --quiet
```

另通过一次性 Rust 测试调用公开模型和导出 API，并从当前源码提取前端纯函数单独执行。临时测试已经清理，未改变业务代码。下列输入和观察值可直接转成回归用例，观察值是当前行为，不代表正确预期。

| 对应项 | 最小重现步骤 | 本轮观察 |
|---|---|---|
| S1 / F1 | 对 blocks 样例执行 from_value::<WriterDocument>。对含 id、name、cells、merged_cells 的表执行 from_value::<Sheet> | 分别缺 id 和 column_widths |
| F1 | 用两个完整 Sheet，源为 A2:B3，目标 A1，调用 workbook_to_xlsx | 要求源表头和目标标题行位于数据之前 |
| E1 / E2 | Sheet1 的 A2:B3 填 A/7、B/7。另一张表从 A1 汇总，B 改 A 后刷新，再在源第 1 行前插入一行 | 刷新后残留 B/7，插行后源起点仍为 A2 |
| E3 / E4 / X3 | 按各项给出的输入执行 set_formula→set_cell→recalculate、bounding_box、csv_to_sheet→sheet_to_csv | 5、反向极值、前导零消失 |
| F3 | canonical_to_ui→move_element(+1,0)→merge_whiteboard | 两点 x 都增加 1，压感均变 null |
| F4 | 两张空白页，hydrate_presentation 后仅修改首张 notes，再 merge_presentation | 第二张元素数 0→2 |
| F5 | 800×600 白板，唯一图层 visible=false，含文字标记。比较 board_visible_elements 与 build_svg_string(board_elements(...)) | 可见数 0，SVG 含标记且尺寸不匹配 |

未运行完整 workspace 集成套件、WASM 浏览器 E2E、独立 Office 程序、Docker 构建、真实 S3 和容量压测。没有以既有基准代替本轮性能测量。源码链接和行号均以审查提交为准。
