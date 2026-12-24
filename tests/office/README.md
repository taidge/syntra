# Office 互操作测试

前端测试 `xlsx_axis_history` 也会导入两份规则样本，对 C1:C3 逐行输入等于 A 列的值和大 1 的值。规则 `C1>A1` 应拒绝前者、接受后者。单元测试 `custom_validation_checks_proposed_batch_and_relative_references` 另查跨表绝对引用、候选值同时修改、公式错误及失败后的撤销栈。

`rules.xlsx` 和 `rules-roundtrip.xlsx` 用 15、25、5 验证单条命中、两条命中和无命中。A2 应为绿色，A1 应为橙色。引擎核对生效颜色和列表输入，openpyxl 检查优先级、差异样式、验证范围及公式，LibreOffice 逐一读取规则顺序、背景色、验证表达式和错误提示开关。输入是否被 Excel 拦截需要单独实测。

CSV 用例在 Rust 中按文本读入后导出为 UTF-8。独立验证器使用 Python 标准库的严格 CSV 解析，保留字段内原始换行。负对照分别修改前导零、引号、字段内换行和空字段。另可运行 `cargo test --locked -p syntra-server --test maintenance_regressions csv_sheet_selection`，检查默认工作表的警告、无效 ID 拒绝、第二张表的跨表计算及直接下载与后台任务的字节一致性。

XLSX 字符串检查比较 `external-rich.xlsx` 的内联文本、导出后的共享字符串表和两张工作表中的引用。负对照分别替换文本和指向另一个合法索引，避免只检查计数而漏掉错位。

`layout-swapped.xlsx` 交换前两张表的物理文件名并修正关系，显示顺序不变。Syntra 导入后将 Source 改名为 Sales FY 并移至首位，导出 `layout-edited.xlsx`。独立读取器核对 A1:C1 合并、B3 冻结、D5000 稀疏数据、XFD1048576 边界、工作簿名称 SalesArea、跨表公式和缓存。LibreOffice 对两份样本分别修改 D5000，确认 Summary!A1 从 43 重算为 86。

`values.xlsx` 是首次导出，`values-roundtrip.xlsx` 经过 Syntra 重新导入和导出。openpyxl 对两份文件的 A1:H1 核对空单元格、空字符串、前导零、真假值、错误、百分比与科学计数。每项负对照从变更后的压缩包重新读取。LibreOffice 另行记录单元格类型和实际显示，并检查另存文件的 XML。`empty_string_after_save` 为 `blank` 表示另存后 B1 丢失了空字符串类型，不能据此判定原文件丢失了空串。

在仓库根目录执行。Python 环境需安装 `openpyxl==3.1.5` 和 `python-pptx==1.0.2`。LibreOffice 使用自带 UNO 的 Python，Linux CI 使用系统 Python 和 python3-uno。运行期间请保持 Python 断言开启。

```powershell
$metadata = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'metadata failed' }
$out = Join-Path $metadata.target_directory ("office-" + [guid]::NewGuid())
cargo run --locked -p syntra-export --example office_fixture_smoke -- $out
if ($LASTEXITCODE) { throw 'generation failed' }
$previousOutput = $env:SYNTRA_OFFICE_OUTPUT
try {
    $env:SYNTRA_OFFICE_OUTPUT = $out
    cargo test --locked -p syntra-frontend --features ssr --lib xlsx_axis_history -- --ignored
    if ($LASTEXITCODE) { throw 'Calc history export failed' }
} finally {
    $env:SYNTRA_OFFICE_OUTPUT = $previousOutput
}
python crates/export/tests/verify_office_readers.py $out
if ($LASTEXITCODE) { throw 'reader verification failed' }
$lo = Join-Path $env:ProgramFiles 'LibreOffice/program'
& "$lo/python.exe" e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$out/fields.csv" calc
if ($LASTEXITCODE) { throw 'Calc verification failed' }
& "$lo/python.exe" e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$out/tracked-standard.docx" smoke
if ($LASTEXITCODE) { throw 'LibreOffice verification failed' }
```

`xlsx_axis_history` 使用前端真实的编辑和历史命令，从 `layout-edited.xlsx` 开始，先在表头各插入两行、两列，再各删除一行、一列。分别生成 `layout-axis.xlsx`、四次撤销后的 `layout-undo.xlsx` 和四次重做后的 `layout-redo.xlsx`。冻结线跟随最后一个冻结单元格。检查 B3 与 C4、A1:C1 与 B2:D2、D5000 与 E5001 之间的往返，以及名称、公式、缓存和实际重算。

每次使用新目录，避免误读上一次的文件。CI 会归档生成的文档和独立读者的 `evidence.json`。其中 `check: reader` 是独立应用库读取检查，其余用例均要求检出指定损坏。单个失败不会中断后续样本，失败原因和耗时按用例保存，最终进程以非零状态退出。

`calc-evidence.json` 记录 LibreOffice 版本、实际导入文件的摘要和读取值。四种 CSV 导入均关闭公式执行。显式指定 UTF-8 时，推断模式会将 `001` 读成 1，文本模式应保留前导零。另两种模式留空编码字段，分别检查带与不带 UTF-8 BOM 的中文样本。

XLSX 在 1900 和 1904 日期系统中修改 A5 的值与格式，重算后另存。直接读取压缩包中的日期系统、A1:B7 序号、公式和缓存，再用 LibreOffice 重开并检查显示与重算结果。`display_differences` 单列 1900 年早期日期的显示偏差，即使原始序号验收通过也须复核这些差异。发布前仍需在目标 Microsoft Office 版本上检查修复提示和保真度。

浏览器资源和服务端构建后，执行 `./scripts/test-e2e.ps1 -SkipBuild -Project firefox-smoke` 验证选区和保存中切换工作表的 CSV 下载。用 `-Project ui-tests -Grep 'Calc CSV keeps|Calc export commits|Calc saves and downloads recalculated CSV|Shift-click extends a range'` 运行 Chromium 对照。每个隔离实例在 `playwright/first-run.json` 中保留结果，不自动重试。

在没有其他文档打开的 Windows 测试桌面上，可对同一批生成文件执行以下检查。脚本只打开测试副本，检查三组动画的目标、触发方式、时长、延迟和行为数，修改单元格后重算，并读取第二节的奇偶页眉和起始页码。

```powershell
powershell.exe -NoProfile -NonInteractive -File e2e/tests/check-office-native.ps1 -Folder $out
if ($LASTEXITCODE) { throw 'Office COM verification failed' }
```

COM 注册名可能由 WPS 提供。按日志中的实际提供方分别记录结果。读取时间线不能证明放映时的点击、依赖和逐帧位置正确。

## Impress 实际放映

在 Windows 交互测试桌面运行以下命令。三组测试共全屏放映八次。请保持桌面解锁并避免遮挡放映窗口。脚本只采样隔离实例窗口里的红、蓝矩形边界，保存坐标和时间，不保存桌面截图。

```powershell
& "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$out/playback.pptx" playback
if ($LASTEXITCODE) { throw 'Impress playback failed' }
& "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$out/dependency.pptx" playback
if ($LASTEXITCODE) { throw 'Impress event dependency failed' }
& "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$out/cascade.pptx" playback
if ($LASTEXITCODE) { throw 'Impress cascade failed' }
```

放映控制器逐次推进，先向右移动页面宽度的 40%，再以中心为基准将宽度放大至两倍、高度放大至 1.5 倍。每步标称 1.2 秒，必须观测到中间帧，并在 0.85 至 1.55 秒内达到至少 94% 进度。反例交换完整点击组，必须观察到先缩放的轨迹才算检出。启动失败、画面缺失或超时都算测试失败。查看 `playback-evidence.json` 和 `reversed-evidence.json` 中的版本、文件摘要、时间和边界。

依赖组只推进一次。样本输入为 `onEnd`。当来源为 `p:tn` 时，导出器写出 `end`，保留节点引用与 350 毫秒延迟。形状、页面事件不改写。检查位移、缩放的中间帧和终点，以及从位移达到 94% 到缩放达到 8% 的时间差。对照组仅将位移从 1.2 秒延长到 2.2 秒，三处时间点都应推迟 1 秒，容差 0.32 秒。反例将 `end` 换成 `begin`，必须观测到移动与缩放重叠。证据分别写入 `dependency-evidence.json`、`stretched-evidence.json` 和 `early-evidence.json`。同组的应用版本、文件摘要和结果须匹配本次运行。

三级依赖组使用重新导入并导出的 `cascade.pptx`。单次推进后，红色矩形先移动再缩放。缩放结束 250 毫秒后，蓝色标记在 800 毫秒内向右移动页面宽度的 10%。`long_scale` 仅将中间的缩放延长 1 秒，位移终点和缩放起点应保持不变，缩放终点和蓝色标记的起止时间都应推迟 1 秒，容差 0.32 秒。`bypass` 将末级引用由 60 改为 50，必须观测到蓝色标记在缩放期间提前移动。独立部件检查还会分别破坏末级节点引用、延迟、目标形状和持续时间。

## Microsoft PowerPoint 实际放映

在装有 Microsoft PowerPoint 和 Python `pywin32` 的 Windows 交互测试桌面运行。关闭已有 PowerPoint 窗口，放映期间保持窗口处于前台。该入口使用与 Impress 相同的八个场景和采样判据。通过 [SlideShowSettings.Run](https://learn.microsoft.com/en-us/office/vba/api/powerpoint.slideshowsettings.run) 启动放映，核对前台窗口所属进程为 `POWERPNT.EXE` 后发送空格键。测试只对生成的本地样本副本执行。

```powershell
python -B e2e/tests/check-powerpoint-playback.py "$out"
if ($LASTEXITCODE) { throw 'Microsoft PowerPoint playback unverified' }
```

结果写入 `powerpoint/run.json` 和同目录的逐帧记录。未注册 PowerPoint、只有 WPS 或放映失败均返回非零状态。验收以本轮 `run.json` 的 `passed` 和完整八项记录为准。

## 增加用例

1. 在 `crates/export/examples/office_fixture_smoke.rs` 生成最小样本，或导入独立样本、编辑后导出。避免读取私人文档。
2. 在 [capabilities.json](capabilities.json) 登记唯一 ID、文件名、检查器和人工确认的预期。`mutation` 依次指定包内路径、原始片段、替换片段。`swap_effects` 指定幻灯片路径和两个同级触发类型，交换完整子树。只在内存里改变一项，要求同一检查器准确发现错误。
3. 在 `verify_office_readers.py` 添加缺少的独立读者断言。需要实际计算、编辑或重开时，在 UNO 测试中增加行为断言。确保输出仍能由 Syntra 从标准部件读回。
4. 针对已发现的问题，优先补 Rust 回归用例。日期系统边界在 `xlsx_render_fidelity.rs`，旧私有部件与标准值冲突在 `external_features.rs`。

清单只表示独立读者已登记的场景。所有用例通过也不能推算整个格式的功能覆盖率。
