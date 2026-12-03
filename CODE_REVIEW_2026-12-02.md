# Syntra Office 代码评审待办

更新于 2026-12-03。

## Calc 公式与命名区域

**优先修复行列编辑后的引用。** 原生工作簿中，`A1=7`、`B1=A1+1`，命名区域 `Input` 指向 `A1`。在首行插入一行后，数值移到 A2，B2 的公式仍引用 A1，重算结果从 8 变为 1。`Input` 也仍指向 A1。[结构编辑](crates/doc-engine/src/calc/structure.rs) · [工作簿模型](crates/doc-engine/src/calc.rs)

验收时应从编辑器分别插入和删除行、列，保存重开并检查标准 XLSX 中的公式、缓存值和名称定义。上述插行样例应得到 `B2=A2+1`、结果 8，`Input` 指向 A2。另需覆盖区域部分删除和被引用单元格全部删除。

## Writer 修订

| 待处理事项 | 验收条件 |
|---|---|
| 表格单元格与嵌套列表的文字修订缺少位置标识。编辑后新文字保留下来，但导出的表格和列表中均无修订标记。同一样例的顶层段落有一处插入和一处删除。 | 在同一张表的两个单元格和二级列表项中分别增删文字。保存、重开并导出 DOCX 后，各处修订仍指向原位置。分别接受、拒绝后，全文与对应预期一致。 |
| 导入标准 DOCX 会丢失已有待审修订。一份含一处插入、一处删除的样例经导入后，待审数从 2 变为 0。 | 导入带作者信息的 `w:ins` 和 `w:del`，保存、重开并再次导出。两处修订的作者、位置与内容应保留，分别接受、拒绝后得到新旧两版正文。 |

相关实现见 [Writer 修订模型](crates/doc-engine/src/writer/revisions.rs)、[编辑入口](crates/frontend/src/pages/writer.rs) 和 [DOCX 转换](crates/export/src/docx.rs)。

## 需单独运行的验收

| 待验证项 | 验收方式 |
|---|---|
| Microsoft Word 桌面版修订互操作 | 用 Microsoft Word 打开两份相同的导出文件，分别接受和拒绝全部修订，保存重开后核对正文，并确认待审数为零。本机可用 LibreOffice 和 WPS，缺少 Microsoft Word。 |
| 当前版本的 release 性能数据 | 在空闲且配置固定的机器上运行 [容量基准](crates/server/tests/capacity_benchmarks.rs)，保存五种负载的原始结果，按相同采样口径与[仓库基线](tests/benchmark/baselines/windows-engine-release-2026-11-10.json)比较。 |
| 当前版本的真实 S3 兼容性 | 在专用测试桶运行[存储接口](crates/server/tests/real_s3_acceptance.rs)和[维护流程](crates/server/tests/maintenance_regressions.rs)中的真实 S3 测试，保存四项用例结果与所测服务版本。 |
