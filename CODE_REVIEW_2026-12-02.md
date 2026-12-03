# Syntra Office 代码评审待办

更新于 2026-12-03。

## 需单独运行的验收

| 待验证项 | 验收方式 |
|---|---|
| Microsoft Word 桌面版修订互操作 | 用 Microsoft Word 打开两份相同的导出文件，分别接受和拒绝全部修订，保存重开后核对正文，并确认待审数为零。本机可用 LibreOffice 和 WPS，缺少 Microsoft Word。 |
| 当前版本的 release 性能数据 | 在空闲且配置固定的机器上运行 [容量基准](crates/server/tests/capacity_benchmarks.rs)，保存五种负载的原始结果，按相同采样口径与[仓库基线](tests/benchmark/baselines/windows-engine-release-2026-11-10.json)比较。 |
| 当前版本的真实 S3 兼容性 | 在专用测试桶运行[存储接口](crates/server/tests/real_s3_acceptance.rs)和[维护流程](crates/server/tests/maintenance_regressions.rs)中的真实 S3 测试，保存四项用例结果与所测服务版本。 |
