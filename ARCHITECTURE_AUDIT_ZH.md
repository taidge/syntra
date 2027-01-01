# Syntra 架构审查剩余事项

定位以初审提交 `d4f3338` 为准。表内路径相对于各项目的 src，重构后请按函数名或功能查找。P1 在继续扩展相关模块前处理，P2 与局部重构一起处理。验收列为待补检查，性能影响以实测为准。

优先复测 Calc 发布构建的交互耗时。跨应用验收见[格式验证计划](OFFICE_VERIFICATION_ZH.md)。

## 1 · crates/server

|维度|问题与影响|改进及验收|
|---|---|---|
|P2 SQLite 并发写入|[链接高峰复测](tests/benchmark/README.md#writer-saves-during-windows-linking)期间，Chromium 出现预留和收尾排队超时、上传超时和保存无响应。另一次 Firefox 在预留队列等待 3.010 秒后返回 503。历史记录缺少元数据提交结束时间及 11.14 秒文件创建对应的请求 ID。|在低可用内存、高并行链接时复现，用[请求与事务记录](tests/benchmark/README.md#matching-sqlite-writes-to-http-requests)的线程号和时间区间核对 Windows 文件 I/O 与调度事件，定位等待来源。|
|P2 SQLite 冷启动延迟|Windows 高负载下，首次借用在 WAL 设置阶段耗尽 3 秒，当时只有一个初始化任务，尚未交出连接。另有 4 项 API 注册时取连接超时，1 项在打开 SQLite、3 项在设置 WAL 时超过 15 秒。并行编译时又有 4 项 `gc_backlog_regressions` 在 WAL 设置阶段耗时 14.923 至 14.960 秒，首次借用总耗时超过 15 秒。单独复测均通过，仍缺失败时的线程记录。|[同一程序的对照](tests/benchmark/README.md#sqlite-cold-checkout)显示，WAL 设置最慢耗时从空闲时的 4.208 毫秒增至编译时的 9.023 秒。[工作线程采样](tests/benchmark/README.md#windows-sqlite-worker-tracing)在四次无锁 WAL 设置中均采到 `Wait.Executive`，线程有待处理的 I/O，耗时 36.365 至 39.313 毫秒，均未超时。加上双端计数后，240 次无锁借用均未采到完整的慢阶段。自然复现时将同一线程的慢阶段与文件 I/O 和调度事件对齐，区分存储等待与调度延迟。|

## 2 · e2e、脚本与发布

|维度|问题与影响|改进及验收|
|---|---|---|
|P1 交互性能|[本机复测](tests/benchmark/README.md#compiler-activity-during-calc-workloads)四组运行期间均有编译活动。仍缺独立机器的发布构建数据和慢保存现场的内核跟踪。[上次 CI](https://github.com/taidge/syntra/actions/runs/51608580494) 缺四份交互性能报告。Firefox 的 [31.04 毫秒保存](tests/benchmark/README.md#driver-thread-activity-during-a-save)慢在发出请求前，[21.890 毫秒保存](tests/benchmark/README.md#local-file-writes-during-a-calc-save)慢在响应通知。本机启动内核跟踪被拒绝。|在独立空闲机器按[性能验收](tests/benchmark/README.md#calc-sheet-switching-saves-and-filter-history)只开请求汇总，复测七项操作、逐轮交集和启动前及运行期间的负载。在获授权的 Windows 环境用[同批调度记录](tests/benchmark/README.md#aligning-a-calc-save-with-windows-scheduler-events)核对 ETW 导出的时间误差、事件字段、线程归属和切换次数，区分两个慢阶段的执行、就绪与等待时间。|
|P1 Firefox 启动|历史两次默认启动的触发条件仍不明。[继承重启标记的对照](tests/benchmark/README.md#firefox-troubleshoot-mode-control)在 146 同时复现了编译器拒绝和关闭上下文失败。历史现场没有记录启动环境和实际运行模式。|若在已隔离重启标记和启动快捷键的测试中再次发生，保留首次跟踪，核对同一进程的运行模式、基线编译器可用性与调试观察状态。单凭缓存失效标记无法确定安全模式。|
|P2 Windows 并行测试|运行工作区测试和 135 项浏览器回归期间，`upload_transport_regressions` 的并发预留用例在注册请求的本地 TCP 绑定阶段遇到 WinSock 10055，尚未到达上传断言。上传用例单独和多轮并行复测均未重现。另一次工作区回归中，`api_tests::test_health_check` 请求也在本地绑定阶段报 10055。该次未记录请求时间和端口状态，无法判定触发条件。工作区与 Writer 浏览器回归并行时，236 次采样中分别有 14 次和 2 次观察到 API、上传测试与服务进程重叠，端口峰值 868，未发生绑定失败。|按[并行运行记录](tests/benchmark/README.md#windows-loopback-failures)自然复现时用[采样核对脚本](scripts/inspect-loopback.py)查找请求期间及相邻的连接状态、端口探测和系统资源记录，确认进程身份并定位触发条件，按原负载复测。|
|P2 镜像交付|当前工作树缺生产镜像构建和离线验收结果。WSL 仍登记了 D 盘的 OfficeContainerValidation20261111，但对应的 ext4.vhdx 已不存在。旧提交 `a3135c56` 的 [container-smoke](https://github.com/taidge/syntra/actions/runs/51608580494) 只有启动、重启持久化等早期检查，缺少离线清单和两份浏览器首轮报告。|在远端或数据盘位于 D 盘的构建器上，运行 `test-package.ps1 -Image` 配合 `-BrowserTests`。按[交付验收](tests/benchmark/README.md#release-package-evidence)核对 `image_id`、清单、文件数、缺件负对照及两份浏览器首轮报告，复核公式、中文批注和扫描页 OCR。|

## 后续次序

1. 核对独立机器上的发布构建交互耗时与并行测试结果。
2. 按[格式验证计划 P04](OFFICE_VERIFICATION_ZH.md)在 PowerPoint 核对嵌套子对象与整组目标的播放差异。
3. 在符合存储要求的构建器上验收生产镜像。
