# Office 互操作测试

## 上传与转换诊断

运行 `cargo test --locked -p syntra-export --test external_features`，检查 DOCX、XLSX、PPTX 互换扩展名、主部件类型与根关系冲突、XML 截断、页眉缺件、图片断链及重复引用大图。主部件由包根关系选定，类型先查 `Override`，再查扩展名的 `Default`。三种格式都从声明的主部件解析相对路径。重复、外部或缺失的工作表目标必须报错。无关联的默认路径文件不能替代关系指定的部件。

运行 `cargo test --locked -p syntra-server --test maintenance_regressions`，检查上传、原件下载、直接导出和后台转换。以同一份可导入的 Word 包测试以下 22 种扩展名的只存原件策略，避免把解析失败误判为策略生效。每次核对诊断、无可编辑文档和原件字节一致。真实格式样本需单独验收。

- 旧版文档和二进制工作簿为 `doc xls ppt xlsb`。
- 含宏文档、模板和放映文件为 `docm xlsm pptm dot dotx dotm xlt xltx xltm pot potx potm pps ppsx ppsm`。
- OpenDocument 为 `odt ods odp`。

上传结果和后台任务的 `data.diagnostics`、转换错误的 `error.diagnostics` 使用相同的字段。按 `category` 判断原因，用 `part` 和 `location` 定位部件、字节偏移或对象，用 `message` 展示详情。成功下载有损失提示时，按标准 Base64 解码 `X-Syntra-Diagnostics` 并读取 UTF-8 JSON 数组。直接和后台导出共用有大小限制的诊断列表，超限时末条提示截断。

## 文本导出和原生副本

运行 `cargo test --locked -p syntra-export --test writer_text`，对照原始和最终修订视图，检查段落标记、单元格和列表边界以及失效修订。用 `./scripts/test-e2e.ps1 -Release -SkipBuild -Grep 'Writer text formats|Whiteboard long paths'` 检查两个浏览器的实际下载。

- Writer 使用 `review-boundaries.docx`，追加至第 100 项的三级列表、链接、代码和跨列单元格。三种格式均核对直接下载和后台转换的字节、修订损失提示及导出前后的版本。TXT 按 UTF-8 字节核对。CommonMark.js 和浏览器 DOM 核对段落、样式、层级和目标地址。`writer_text.py` 用 markdown-it-py 和 lxml 重新解析首轮附件。负对照将最终视图换成原始视图、删除子项或替换链接，并同步更新文件摘要。
- 白板使用 4,099 个顶点的闭合路径和单点笔迹。Skia 分别栅格化 SVG 和读取 PNG，对比理论描边范围和透明度，避开抗锯齿边缘。对照组去掉闭合边、替换背景或改变图层透明度。汇总时从 XML 重读全部顶点，再用 PyMuPDF 检查 PNG 的边界和透明度。浏览器专属的两种格式经服务端直接导出都应返回 400，后台任务应失败且没有输出文件，下载失败任务时应返回同一诊断。JSON 直接导出与后台转换应逐字节相等。
- `cargo test --locked -p syntra-server --test api_tests native_json_roundtrips` 用四类 JSON 创建独立副本、修改并再导出。逐项检查根 ID 更新、内部 ID 和引用保留、原件不变。错误类型、空值、重复对象、命名区域和动画目标断链应拒绝。

## 发布包与浏览器

PPTX 页面和四类 PDF 浏览器测试使用下方列出的三个 Python 包。Windows 调用 `python`，Linux 调用 `python3`。在可用 Chrome 的环境中运行 `./scripts/test-e2e.ps1 -Release -Project ui-tests -PdfBrowser google-chrome -Grep 'all four editors'`，Windows 将浏览器参数换成 Chrome 的可执行文件路径。

Playwright 保留 Writer、Calc、Slides、Whiteboard 导出的四份 PDF 和 `pdf-evidence.json`。PyMuPDF 按页独立检查文本、尺寸、首词坐标、文字边界和可见像素，并复核两张幻灯片的背景与图片位置。四份 PDF 共六页，逐份回传后检查转回 Writer 的中文内容。四个负对照分别换序、删页、旋转和遮住首段文字，最后一种仍可提取原文。复查下载件时，将四个原名文件放在同一目录，运行 `python e2e/tests/verify_pdf_exports.py <目录>`。

用 `./scripts/test-e2e.ps1 -Project ui-tests -Grep 'Office upload displays|external PPTX import displays|PPTX import retains'` 验证文件管理器。第一项将 XLSX 样本按原字节写成 `wrong.docx`，从文件选择器上传，断言页面指出 `[Content_Types].xml` 和 `/xl/workbook.xml`，再点击下载核对文件名和字节。另两项检查 PPTX 外部媒体提示、原件下载、重复背景和换行文本。

`./scripts/test-package.ps1 -BrowserTests` 在解压后的发布包上复核清单、重启恢复和浏览器行为。带 `@package` 的用例仅允许浏览器直连本机服务，外部请求经不可用的代理，禁用 Service Worker。Writer 保存及 Calc Worker 计算和重开沿用恢复测试后的服务。PDF 用例单独启动一次服务，保留默认限流，核对两次中文批注、原件下载、扫描页 OCR 取消和重试、转换后的 Writer 文字。分别查看 `browser-package` 与 `browser-pdf` 下的报告。

`editors.ui.spec.ts` 的 `Whiteboard downloads` 用例将同一画布送入文档引擎合并图层，分别下载合并前后的 SVG、PNG。独立栅格化后，对同格式的 800 × 600 像素逐字节比较。负坐标裁剪、隐藏层及两个透明组另按源覆盖公式逐像素核对，SVG 和 PNG 的 RGB 通道容差分别为 2 和 1，白底上的 alpha 必须为 255。拆开红色透明组的负对照必须恰好检出 120,000 个异常像素。

`review.ui.spec.ts` 的双会话恢复测试会断开协作连接并等待重连，下载恢复文件，将共同基线、本地和远端三个版本分别导入为独立文档。原文档继续保存两次后，测试重新读取三个副本并通过服务器导出 XLSX。Python 直接读取工作表 XML 与共享字符串，核对 A1 依次为空、本地值和远端值。

用 `cargo test --locked -p syntra-frontend --features ssr --lib split_axis -- --nocapture` 检查四行的全部 24 种排列与 10 种连续删除区间。100 步交错删除用例要求恰好回放 100 条历史命令，同时输出本次合并的耗时。时间不作为跨机器验收阈值。

`fixed-undo.xlsx` 和 `fixed-redo.xlsx` 覆盖排序时位置不变、远端删除后相对位置变化的记录。撤销后 A 列依次为 10、20、40、60，重做后为 40、10、60。远端写入的 9876 始终与 40 同行。独立读取器检查行序、远端值、公式和缓存，并分别注入错误。LibreOffice 将末行的 60 改为 75，确认 C1 从 62 重算为 77。

`split-{row,col}-{undo,redo}.xlsx` 在本地一次插入的四行或四列之间分别插入三条远端记录。一次撤销后，远端值 3、5、7 应连续排列。一次重做后，它们应回到交错位置。独立读取器核对全部非空单元格以及 A1 的公式与缓存，四个反例篡改引用、记录或缓存。LibreOffice 再将各文件的前驱值从 40 改为 80，确认 A1 从 42 变为 82。

`sorted-undo.xlsx` 和 `sorted-redo.xlsx` 覆盖插行、排序后远端删行并写入 9876 的历史。检查撤销和重做后的行序、已删除的 111 未恢复、远端值仍跟随原行、求和范围在 B2:B3 和 B3:B4 之间移动且缓存为 555。独立读取器分别检测顺序、远端值、范围和缓存四类篡改。LibreOffice 修改前驱后再核对计算结果。

`layout-peer-undo.xlsx` 和 `layout-peer-redo.xlsx` 在四次行列操作提交后，模拟另一端先插入第 21 行、再删除第 22 行，并向 C21 写入 9876。前端接收版本后撤销、重做本地四步。独立读取器和 LibreOffice 检查该值在 B20 与 C21 之间移动，同时验证跨表引用、合并区域和重算结果。两份文件分别篡改一次远端数值，检查读取器能否报错。

前端测试 `relative_validation_after_roundtrip` 也会导入两份规则样本，对 C1:C3 逐行输入等于 A 列的值和大 1 的值。规则 `C1>A1` 应拒绝前者、接受后者。单元测试 `custom_validation_checks_proposed_batch_and_relative_references` 另查跨表绝对引用、候选值同时修改、公式错误及失败后的撤销栈。

`rules.xlsx` 和 `rules-roundtrip.xlsx` 用 15、25、5 验证单条命中、两条命中和无命中。A2 应为绿色，A1 应为橙色。引擎核对生效颜色和列表输入，openpyxl 检查优先级、差异样式、验证范围及公式，LibreOffice 逐一读取规则顺序、背景色、验证表达式和错误提示开关。输入是否被 Excel 拦截需要单独实测。

CSV 用例在 Rust 中按文本读入后导出为 UTF-8。独立验证器使用 Python 标准库的严格 CSV 解析，保留字段内原始换行。负对照分别修改前导零、引号、字段内换行和空字段。另可运行 `cargo test --locked -p syntra-server --test maintenance_regressions csv_sheet_selection`，检查默认导出首张可见表、隐藏表参与跨表计算、无效 ID 拒绝及直接下载与后台任务的字节一致性。

`visibility.xlsx` 的 Inputs 为隐藏表，Internal 为深度隐藏表。编辑后在 Internal 顶部插入一行，并将 Notes 移到 Overview 之前。openpyxl 核对隐藏级别、活动标签、命名区域和公式缓存。四个反例分别显示 Inputs、降级 Internal、选中隐藏表和破坏区域地址。LibreOffice 通过修改 Internal 的输入将 Overview 的合计从 18 改为 28，然后导出整个工作簿。PDF 中只能出现两张可见表的内容，顺序必须随移动而改变。LibreOffice 的可见性检查不区分两种隐藏级别，Excel 脚本另查 Visible 的数值和实际打开的标签。

Windows 上的 LibreOffice 26.8.3.1 使用独立配置直接执行 `--convert-to pdf:calc_pdf_Export` 时，原件 PDF 显示故意写入的错误缓存 −1，编辑件显示 18。此路径只能检查打开时的显示结果。计算验收要求 UNO 显式调用 `calculateAll()` 并核对修改前后的数值。

`filtered.xlsx` 在 B2:D9 中选择 East 或空白，分数要求大于等于 10 且小于 30。筛选排除第 4、5、9 行，手工隐藏第 6、11 行。插入一行一列后，`filtered-edited.xlsx` 的筛选范围为 B3:E10，分数列的相对序号由 1 变为 2。`filtered-cleared.xlsx` 重新导入编辑件再清除筛选，只保留第 7、12 行隐藏。三份文件的合计均为 133。openpyxl 和 XML 检查范围、条件、保留名称与可见性。浏览器检查导航、打印、清除、撤销、重做和重开。

LibreOffice 先打开并重算，导出 PDF 后再通过 UNO 原位刷新工作表的数据库区域、改分重筛、清除。读出再写回筛选描述符会改变复合条件，因此只用描述符检查条件和清除筛选。按原件行号，分数从 5 改为 15 后第 5 行应重新显示，清除后应只隐藏第 6、11 行。Windows 上 LibreOffice 26.8.3.1 打开和打印时可见行正确，直接刷新和改分刷新后均只隐藏第 4、11 行，清除后只隐藏第 11 行。原件和编辑件有相同偏差。`print-evidence.json` 的 `result` 只判定打印和样本对照，另查 `filter_execution_result` 及逐步行号，遇到 `differences` 不能认定该应用重筛通过。严格验收结果另存为 `print-evidence-strict.json`。

原生文档分开保存手工隐藏和筛选条件。XLSX 的行隐藏标记无法区分同一行的两种隐藏原因。导出接口报告重叠数量、首个工作表和行号。重新导入时，未通过筛选的隐藏行按筛选处理。无法解析的筛选条件会触发导入警告，已保存的隐藏行按手工隐藏保留。

`cargo test --locked -p syntra-server --lib xlsx_reports_only_rows_hidden_both_manually_and_by_filter` 对照有无重叠的两个原生文档。导出的文件重新导入后均隐藏第 4、5、6、9、11 行。清除后只隐藏第 6、11 行。重叠样本相对原生文档多显示第 4、9 行，必须报告两处重叠并定位到首个受影响行。

在 `ui-tests` 和 `firefox-smoke` 上使用 `-Grep 'Calc separates'`，分别指定 `-Workers 1` 和 `-Workers 2`。历史用例在清除、撤销、重做后检查可见行和 B3 原始节点是否仍挂载。`first-run.json` 的三个步骤时长包括操作及断言。重开用例等待保存请求成功，再检查替换分组条件后空白行消失、分数上下界仍然有效。带筛选的整页打印另由 `Calc prints all worksheet pages with manual hiding and filters` 验证。

#### 颜色筛选

选区工具的 Column filter 可输入六位 RGB，例如 `#22CC66`。Filter fill 还接受 `none`，Filter font 还接受 `auto`，分别选择无填充和自动字体颜色。未存储的空白格也参与这两个条件。显式白底、显式黑字单独判定。执行 [colorFilter](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.spreadsheet.colorfilter) 时，条件格式未指定的属性沿用基础样式，任意一段文字的字体颜色匹配即可选中整行。Excel 实机脚本按 [XlAutoFilterOperator](https://learn.microsoft.com/en-us/office/vba/api/excel.xlautofilteroperator) 检查显式颜色的筛选类型，默认色通过重筛结果检验。主题调色的精确转换和 Excel 实机结果待核对。

`colored.xlsx` 的 Fill 表选绿色，包含有底色的空白 B5。Font 表选蓝字。两表分数大于 50 时覆盖成红底。编辑件把 Fill 表 B2、B6 改为 90、45，在 Font 表把 B2 改为蓝字。重新导入并替换条件后，两张表分别选择红底、绿底。`colored-defaults.xlsx` 在 Fill 的 B3 设置白底，在 Font 的 B2 设置黑字。选择无填充和自动字体颜色后分别显示第 8 行和第 5、6、8 行。把 B8 设为红底黑字后两表都应排除第 8 行。独立读取器检查十二个反例。用 `-Grep 'Calc filters colors'` 在两个浏览器中检查打印、改值、重筛、撤销重做和保存重开。

LibreOffice 26.8.3.1 打开和打印这四份文件时行号均正确。原件用独立的差异样式，刷新后 Fill 表未显示数据，Font 表显示第 2、5、6、8 行。把 B4 改为红底黑字后两表仍有偏差。Syntra 为显式字体颜色同时写入同色的实心填充色样。编辑、替换条件、默认色三份导出件均通过重筛、改色和清除检查。另存后由 Syntra 重新导入、再导出和重开，检查每张表的筛选条件和行号。

`rich-colors.xlsx` 用共享和内联文本区分整格颜色、继承色、局部显式颜色及自动色。第 2、3、7 行文字相同，只有第 2、7 行的中间一段为蓝色。第 4 行末段为蓝色，第 5、6 行的蓝色基础样式被所有文字段覆盖。独立读取器用五个反例检查文字、空格、局部颜色、自动色和隐藏行。整格替换文字、公式或改变整格字体颜色会清除局部颜色。其他局部样式暂不支持，导入时提示。

LibreOffice 打开原件和 `rich-roundtrip.xlsx` 都显示第 2、4、7 行。核对两份 PDF 中的蓝字和红字。原位刷新后均只显示第 5、6 行，把 B4 改为黑字后仍显示这两行，预期第 2、7 行。查看 `color_execution` 和 `filter_differences` 逐表核对。普通检查要求两份文件的结果一致，严格检查要求符合独立预期。

#### 日期分组筛选

选区工具的 Column filter 接受逗号分隔的日期前缀。输入 `2024-02-01, 2025` 后点击 Filter dates，选中当天或次年的日期。精度从年到秒，时间与日期之间用空格或 T。导入时按 [Office 的日期组规则](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/94154f47-b251-489f-be16-0bbf4bd183dd) 补齐缺省字段。不能解析的日历或条件保留原始行可见性并报告警告。

`grouped-1900.xlsx` 和 `grouped-1904.xlsx` 同时选择 2024 年 2 月、2025 年 1 月 1 日 09:30 这一分钟、空白及 Later。第 10 行文本虽然看起来像日期，也必须排除。原件应显示第 3、4、6、8、9 行。调整 B2 和 B4 后，编辑件应显示第 2、3、6、8、9 行。重新分组后应显示第 3、6、7 行。通过 `-Grep 'Calc groups dates'` 在两种浏览器验证打印、导航、非法日期、撤销重做和保存重开。独立读取器另用九种负对照检查两种日期系统和混合条件。

LibreOffice 26.8.3.1 打开和打印六份文件时均正确。原位刷新后，1900 系统多显示第 10 行。1904 系统的原件和编辑件只显示第 3、8、9、10 行，重新分组后只显示第 3、10 行。把 B3 的日期提前一天后，六份文件都去掉第 3 行。清除后全部显示。按 `date_execution` 核对每步结果，严格检查要求行号完全一致。

#### 排名筛选

`ranked.xlsx` 的前两项包括第 4、5、6 行，两项并列 70 分。`ranked-low.xlsx` 的后 25% 包括第 8、9、10 行，两项并列 10 分。Syntra 将 C3 从 40 改为 80 后，前两项变为第 3、5 行，临界值升至 80，后 25% 的临界值仍为 10。六个独立反例覆盖条数、方向、百分比、临界值、分数和并列行。通过 `-Grep 'Calc ranks numeric'` 检查选择、无效百分比、重开、改分和撤销。

在选区工具的 Column filter 输入整数或带 % 的整数，再选 Top N or % 或 Bottom N or %。排名基于范围内全部有限数值，跨列条件在计算临界值之后取交集。按条数接受 1 到 500，百分比接受 1 到 100，非整数名次取整时向下取整且最少一项。并列项全部保留。百分比的取整方式仍需 Excel 实机验证。字段含义见 [SpreadsheetML top10](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.spreadsheet.top10) 和 [Office 对 val 的限制](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/2961ac37-0f8e-47a8-89f9-981403e619b6)。

LibreOffice 26.8.3.1 打开、重新应用和清除四份文件时可见行正确。前两项在改分后也正确。后 25% 的原件与编辑件都在 C3 改为 0 后多显示两项 10 分，实际显示第 3、8、9、10 行，预期仅显示第 3、8 行。`rank_execution` 保留逐步结果和差异，严格模式据此失败。若两份文件出现不同偏差，普通检查也会失败。

#### 重筛差异的单因素对照

[采集脚本](../../e2e/tests/filter_probe.py)从六份独立工作簿生成 22 份输入，共 27 张表。每个变体只改变一项条件、数据或基础样式，联动更新受影响的行隐藏标记。先读出数据库区域的 `getFilterFields3()` 和可见行，再原位刷新、改值重筛、清除。改值时读回数据或颜色，关档后确认原始字节不变。只读开档会静默忽略改色，故每次都使用新的可写副本。

Excel 实机检查使用同一批工作簿和相同的编辑顺序。在已安装 Microsoft Excel 的独立 Windows 桌面关闭 Excel，确保 `$out` 是已有输出目录。运行下面的命令会生成独立的输入目录，逐份打开副本，退出时自动核对本轮 JSONL。

```powershell
pwsh -NoProfile -File e2e/tests/check-office-native.ps1 -Folder $out -ExcelFilters
if ($LASTEXITCODE) { throw "Excel filter checks failed" }
```

将脚本输出的 `Native evidence` 路径赋给 `$report`，可用 `python -B tests/office/verify_filters.py $report --excel` 离线复验。每份记录的 `passed` 只说明本次开档、采集和清理成功。整批验收要求命令返回 0、22 份文件和 27 张表齐全且 `differences` 为空。复验核对 Excel 来源与版本、原件和副本摘要、筛选范围、打开时的可见行、改值读回、每次重筛与清除后的可见行。Excel 的区域和行号统一换算到与 Calc 相同的坐标。此项不检查 Excel 内部条件对象，仍需运行原有逐项检查。

离线模拟覆盖错行、改值未生效、缺表、应用来源错误、缺文件及误用模拟报告。生成的 ZIP 条目固定来源系统，六份原件保持原字节。分别模拟 Windows 和 Unix 的 ZIP 默认值，22 份筛选工作簿、13 份图表作用域工作簿和两份注释域文档逐字节一致。

LibreOffice 可单独采集并严格复验。

```powershell
$probe = Join-Path $out ("filters-" + [guid]::NewGuid())
& "$lo/python.exe" -B e2e/tests/filter_probe.py "$lo/soffice.exe" $probe
if ($LASTEXITCODE) { throw "Incomplete Calc observations in $probe" }
python -B tests/office/verify_filters.py $probe --strict
if ($LASTEXITCODE) { throw "Inspect filters.jsonl and the per-stage differences" }
```

回放可以同时传入多个采集目录。核对脚本、输入、进程退出记录的摘要，逐份核对初始可见行、改值和每一步的筛选结果。不加 `--strict` 仍报告差异，但只在记录无效时失败。Windows LibreOffice 26.2.7.3 与 26.8.3.1 的 27 张表均按预期打开。两版各有 23 张表在后续操作或读入的条件中存在差异，合计每版 61 处，严格检查返回 1。日期候选集合另算一项，逐个核对两个日期组中的三个时间值，忽略返回顺序，保留重复次数。即使显示行相同，漏掉时间或多出日期样文本也算差异。两版各有 4 张表出现此类导入差异。

|对照|两版实际表现|
|---|---|
|复合条件|选择 East 和空白时，首次刷新前已只读到第 0 列的两个条件，缺少第 1 列分数上下界。只去掉空白选项或单独保留分数时，两个界限都读得到且改分后生效。|
|手工隐藏|即使只按分数筛选，原本手工隐藏且满足条件的第 6 行也在刷新时出现，清除后仍显示。范围外第 11 行始终隐藏。|
|日期与文本|1900 系统去掉 B10 的日期样文本后，重筛不再误选。1904 系统原件的条件里只看到 Later 和同一段日期文本。把文本换成普通文字后，连第 3 行也不再匹配，只显示空白和 Later。|
|历元|在 1904 系统把 B11 从 43496 改为 45323，导入的候选值新增 2024-02-01 00:00:00。这个序号只在 1900 系统表示该日，提示候选生成阶段可能使用了错误的历元。|
|排名|去掉 `filterVal` 无变化。C3 改成 0、C9 和 C10 分别改成 17 和 18 消除并列后，24%、25%、37%、38% 分别留下 2、3、3、4 行。显式后两项只留下 2 行。八条数值的结果与向下取整后再多取一项相符，仍须在 Excel 核对。|
|底色和字体|绿色差异样式只补前景色后，底色重筛及改色正确。只显式指定按底色筛选或只加实心图案仍无匹配。蓝字差异样式只补同色填充色样后，字体重筛及改色正确。|
|局部字体色|B4 全部文字段都有显式颜色，单独把底层字体设成蓝色后，B4 从漏选变为命中。第 5、6 行仍被误选，与读取单元格基础字体的表现一致。|

`run_checks.py --phase calc` 同时运行上述外部重筛实验。每次采集单独写入 `filter-reader-<随机编号>`，失败时保留已写入的记录。查看 `checks-calc.json` 的 `filters` 字段定位采集目录、应用版本、逐表差异以及采集和退出记录摘要。跨阶段汇总在 `browser-comparison.json` 的 `filter_readback` 字段中列出复验结果。先核对 Rust 用例中的工作簿与行号清单，逐字节比对外部输入，并要求与本批 Calc 读回版本相同。汇总时分别替换工作簿、行号清单、版本、退出记录、结束标记及报告摘要，六种改动都必须检出。Windows 上用 26.8.3.1 完成整个 Calc 阶段后，六项反例全部检出。单独用 26.2.7.3 对同一组筛选输入重新采集，两版的逐项差异相同。

自动采集阶段允许记录有效但读回有差异，此时 `filters.result` 为 `differences`。缺件、进程退出异常和输入不符直接导致测试失败。要验收外部应用是否已修复，仍须对该目录运行 `verify_filters.py --strict`。

[回放反例](test_filter_readback.py)独立验证两套日期系统下的丢失、重复、分钟错位及日期样文本，检查字段类型、改值记录和行顺序。运行 `python -B tests/office/test_filter_readback.py`。条件读入差异与观察记录损坏分别测试。

`--phase calc` 同时生成 `filter-fixtures/rows.json` 和 22 份工作簿，供 Rust 验证。也可运行 `python -B tests/office/verify_filters.py $out --fixtures`，设置 `$env:SYNTRA_OFFICE_OUTPUT=$out` 后运行 `cargo test --locked -p syntra-export --test external_features calc_filter_probes -- --ignored`。本次 Syntra 在全部 27 张表的初始筛选、逐步改值、清除和每步导出重开中满足行号预期。外部读者差异单独保留。

XLSX 字符串检查比较 `external-rich.xlsx` 的内联文本、导出后的共享字符串表和两张工作表中的引用。负对照分别替换文本和指向另一个合法索引，避免只检查计数而漏掉错位。

`layout-swapped.xlsx` 交换前两张表的物理文件名并修正关系，显示顺序不变。Syntra 导入后将 Source 改名为 Sales FY 并移至首位，导出 `layout-edited.xlsx`。独立读取器核对 A1:C1 合并、B3 冻结、D5000 稀疏数据、XFD1048576 边界、工作簿名称 SalesArea、跨表公式和缓存。LibreOffice 对两份样本分别修改 D5000，确认 Summary!A1 从 43 重算为 86。

`scopes.xlsx` 在工作簿、West 和 East 中各定义一次 Rates。三张表使用相同的 `SUM(Rates)`，缓存均为 −1。West 的局部名称 OffsetValue 指向 East!A1。生成 `scopes-edited.xlsx` 时将 East 移至首位并在表头插入一行。openpyxl 核对名称归属、引用目标、公式和缓存，分别篡改 localSheetId、区域终点和缓存作为反例。LibreOffice 对原件及编辑件重算，按 West、East、Report、West 跨表公式的顺序应得 5、18、72、8。把 East 的第一个输入由 7 改为 17 后应得 5、28、72、18。

`values.xlsx` 是首次导出，`values-roundtrip.xlsx` 经过 Syntra 重新导入和导出。openpyxl 对两份文件的 A1:H1 核对空单元格、空字符串、前导零、真假值、错误、百分比与科学计数。每项负对照从变更后的压缩包重新读取。LibreOffice 另行记录单元格类型和实际显示，并检查另存文件的 XML。`empty_string_after_save` 为 `blank` 表示另存后 B1 丢失了空字符串类型，不能据此判定原文件丢失了空串。

## XLSX 单元格批注

[独立生成器](../../crates/export/tests/make_sparse_structure.py) 用 openpyxl 生成 `sparse-structure.xlsx`。Sparse 的 A1、空白 B2 和 AA60 包含批注，A1 与 AA60 共用一个作者。Unchanged 的 AA60 有另一位作者。B2 的中文批注包含换行和首尾空格。支持传统批注的作者与纯文本，导出重新生成隐藏批注框。富文本样式和自定义框位置仍需保留原件。

- `cargo test --locked -p syntra-export --test external_features xlsx_notes` 核对换表、行列插删、去重后的作者索引、空格、换行、注音、图片和图表共存。无批注表不写 VML。无效作者、重复地址和越界地址必须报告出错部件与目标。
- 生成 `notes-edited.xlsx` 时在表头插入一行和一列，三个地址变为 B2、C3 和 AB61，第二张表的 AA60 不动。四个读取器反例分别篡改作者、地址、空白格正文及第二张表的正文。LibreOffice 对原件和编辑件按表检查每个批注的地址、作者和 `AnnotationShape.String`，另存后关闭重开。再由 openpyxl 读取另存件，并在 `schema.note_resaves` 记录四组 SDK 校验结果。`calc_resaved_notes_reimport` 将两份另存件重新导入 Syntra，修改 G7 后再次保存重开，复核四条批注与 G7。当前 LibreOffice 26.8.3.1 的 `annotation.String` 可为空，直接读取它会漏掉实际正文。
- 运行 `./scripts/test-e2e.ps1 -Release -Grep 'Writer inline note|XLSX sparse structural edit'`。Chromium 和 Firefox 各执行四次独立操作，插入或删除首行、首列，保存、刷新、导出并重传。删除操作应只减少 A1 的批注。`browser-notes.json` 记录重传后的坐标、作者和正文。跨应用汇总的 `notes` 核对原件、两个 Rust 用例、LibreOffice 和浏览器下载件。缺操作、作者错误和用未编辑原件替代下载件均须失败。

## XLSX 线程批注

[生成器](../../crates/export/tests/make_threads.py) 从上述稀疏表生成 `threads.xlsx`，采用非默认部件名。Sparse 的空白 B2 有根消息、直接回复和嵌套回复，另一个工作表的 AA60 有独立会话。两个作者同名且身份不同。子消息排在父消息之前，两条回复都省略单元格引用。原件的传统占位正文刻意只写 `Legacy preview`，可识别误读预览的实现。

- Syntra 按单元格保存消息，用工作簿内的人物 ID 关联作者和提及。导出保留消息和提及的 ID、父子关系、时间、已解决状态、提及范围、换行及首尾空格。界面暂不提供回复编辑或提及通知。字段与占位关系见 [MS-XLSX 线程批注](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-xlsx/42f9b03d-9662-4204-9783-dbeb324a691c)和[传统批注占位](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-xlsx/6383f002-c90b-401c-a1d7-66b97b14cb3e)。
- 运行 `cargo test --locked -p syntra-export --test external_features xlsx_threads`。验证换表、插删列、删除最后一条会话后清理人物与关系，以及循环、孤立、重复 ID、跨单元格回复和越界提及的拒绝。独立读取器的 12 个破坏对照见 `XLSX.THREAD.*`。
- `threads-edited.xlsx` 在首行插入后把 B2 移到 B3。`threads-direct.xlsx` 仅改变末条消息的父 ID，使两条回复都直属根消息。汇总时逐部件核对这一条件。用 `-Grep 'XLSX threaded replies'` 在两种浏览器各执行一次上传、插行、保存、刷新、下载和重传。汇总的 `threads` 同时核对下载包、重传数据、人物表和消息树。缺浏览器、父 ID 错误或换用另一份下载件均须失败。
- LibreOffice 26.8.3.1 另存并重开三份文件，预览正文和作者均不变。另存件都丢失了提及标记，原件和插行件还丢失了嵌套回复。改成直接回复后，两条回复都保留。`print-evidence.json` 的 `threads` 分开记录预览和实际缺失项。使用 `python crates/export/tests/verify_calc_print.py $out --require-thread-preservation` 可将这些差异设为失败条件，另写 `threads-evidence-strict.json`。`calc_resaved_notes_reimport` 在 Syntra 重新导入这三份另存件，写入 G7、导出、再重开，核对剩余消息。
- 同一批文件交给 26.2.7.3 时，三份另存件均只保留旧式批注。两张表的作者分别成为 `tc=` 加根消息 10 或 20 的 GUID，人物表和线程部件全部消失。检查器逐项核对原预览及重开后的坐标、作者、换行和正文，再查另存包内的关系及内容类型，拒绝部分残留。Rust 重新导入这些另存件，编辑 G7 再导出，要求预览仍是普通批注，且不凭预览补造消息。两版的 `--require-thread-preservation` 和 `--require-formula-execution` 都按实际损失返回失败。
- 装有 Microsoft Excel 和 Python 的独立 Windows 桌面可运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'threads*.xlsx'`。也可逐份指定文件名，保留每次输出的 `excel-*.xlsx`。脚本向 G7 写入 17，另存副本并重开，按作者和正文核对回复。Excel 的 [Replies 集合](https://learn.microsoft.com/en-us/office/vba/api/excel.commentthreaded.replies)不提供子回复的下级集合，另用 [包检查](../../crates/export/tests/check_excel_threads.py)核对父消息 ID 和提及。可对保留的副本单独运行 `python crates/export/tests/check_excel_threads.py threads-edited <副本路径>`，第一个参数应对应样本名。尚未取得 Microsoft Excel 的执行结果。

## 包路径与 XML 等价性

运行 `cargo test --locked -p syntra-export --test office_package_paths`。测试逐份读入 [清单](schema/inputs.txt) 中的 DOCX、XLSX、PPTX，再同时改变四项包结构后重新导入。

- 逆序写入 ZIP，将内容移入 `repacked/`，将 XML 及对应的关系部件改名。同步更新内容类型和关系目标，保留相对或绝对路径形式。
- 给关系 ID 和引用加前缀，保留视频动作所需的空 ID。改写 `w`、`a`、`p`、`r` 命名空间前缀。
- 逐字段比较导入模型。导入时间、随机对象 ID、基于 XML 摘要的 Writer 修订 ID 和诊断中的实际路径允许变化。按首次出现顺序映射 ID，保留引用对应关系。任一差异报告文件名和首个变化字段。

`run_rust_tests.py` 将每个变体写到输出目录的 `repacked/`，记录原件和变体的摘要。`schema/verify.py` 用 lxml 按展开的命名空间逐项核对元素、属性、空白和次序，二进制部件逐字节比对。四组 SDK 结果必须与原件相符，仅允许错误中的部件路径和 XPath 前缀随预定改名变化。汇总核对 `schema.repacked` 和 Rust 记录。用 `schema.repacked_controls` 确认三个反例分别命中 Word 正文中的额外空格、缓存不变的 Excel 公式改写、指向母版的幻灯片引用。变体不重复计入独立原件数。

运行 `tests/office/repacked_pages.py` 在独立的 LibreOffice 配置目录里将 16 对文件转成 PDF。Strict 输入包括三份 DOCX、两份 XLSX 和两份 PPTX，Transitional 输入包括五份 DOCX、两份 XLSX 和两份 PPTX。逐页比较尺寸、抽取文字和 72 dpi 像素摘要，空白页或页数变化直接失败。汇总时重新读取 32 份 PDF，核对版本、输入和 PDF 摘要及每页结果。Windows 上 LibreOffice 26.8.3.1 的 26 对页面均匹配。PyMuPDF 对 `external-rich-reordered.pptx` 第 2 页和 `paint-limits.pptx` 第 1 页的两组 PDF 都报告结构树缺少共同祖先，见 `repacked-pages.json` 中的 `warnings`。页面等价性仅覆盖同机可见内容及文字，不能证明 PDF 标签结构正确。

XLSX 从同一份工作表 XML 读出稀疏单元格、样式、合并范围和公式，仅在共享公式展开时使用 Calamine。运行 `cargo test --locked -p syntra-export --test external_features sparse`，核对省略行列地址、跨行共享公式、数组和 UTF-16 转义后富文本颜色边界。共享字符串表按关系读取，按实际引用扣减展开预算。

## Strict 与包结构验证

独立生成器 [strict.py](../../crates/export/tests/fixtures/strict.py) 用 Strict 的命名空间、根关系和一致性标志直接生成三份基础输入、三份带单位的输入和一份双向段落输入。DOCX 修改加粗的中文文字，XLSX 将 A1 从 7 改为 11，B1 保持公式 `A1*3` 并重算为 33。PPTX 通过母版、版式和主题读取文本框，修改后保留加粗。重新导入及独立解包均检查结果。服务端测试 `strict_upload_preserves_original_and_discloses_transitional_export` 核对原件字节、可编辑副本以及上传和直接下载时的转换提示。导出件是 Transitional，样本只覆盖上述操作。

[输入清单](schema/inputs.txt) 覆盖仓库中 20 份 DOCX、32 份 XLSX 和 25 份 PPTX。新增输入需同步更新清单，缺件或重名会使检查失败。[导出清单](schema/exports.txt) 包含 35 份 DOCX、62 份 XLSX 和 70 份 PPTX。逐一核对同轮 `rust-tests.json` 的产物名称与摘要，原样复制的输入按原件验收。漏登导出件或沿用旧文件会导致检查失败。先执行下节的样本生成与 Calc 历史测试，再运行 `python tests/office/schema/verify.py $out`。需要 .NET 8 SDK、curl、Python 和 lxml。可用 `--dotnet` 指定 SDK 入口。首次从 NuGet 获取 DocumentFormat.OpenXml 3.5.1，下载 [ECMA-376 第五版第一、四部分](https://ecma-international.org/publications-and-standards/standards/ecma-376/)和 [W3C XML 命名空间架构](https://www.w3.org/2001/xml.xsd)，用固定 SHA-256 校验。`--standards` 可指定含 `ecma-1.zip`、`ecma-4.zip`、`xml.xsd` 的本地目录。

- [OpenXmlValidator](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.validation.openxmlvalidator?view=openxml-3.0.1) 分别按 Office 2016、2019、2021 和 Microsoft 365 四组规则检查每个包。`schema-results.json` 记录 SDK 版本、文件摘要、Strict 关系，以及每个目标的错误编号、部件与 XPath。任一目标缺席、文件摘要不匹配或出现未登记的错误都会失败。版本指 SDK 的校验规则，实际应用执行结果另列。
- [跨部件检查](schema/links.py) 从包根关系解析工作簿、工作表、绘图、幻灯片和正文。对清单内 60 份含图表、批注或脚尾注的文件，跟踪 43 个图表、70 条批注（含线程占位）和两份文档各自的脚注、尾注。按所属部件解析关系 ID、目标、内容类型及嵌入工作簿。Word 批注正文、范围两端和引用必须逐一匹配。XLSX 对照每张表的作者索引、单元格地址与 VML 的零基行列，并校验工作簿人物表及每张表的线程部件归属。`schema.links` 列出目标部件与 18 个定向破坏对照。唯一所有者、完整配对范围等断言针对这批样本。下载件沿用同一检查。
- Strict 的 21 个 XML 内容部件另用第一部分的 XML Schema 验证。为加载 Strict Word 架构，给无地址的 XML 命名空间导入绑定本地 W3C 架构，并仅在临时架构中把 `beforeAutospacing`、`afterAutospacing`、`nlCheck` 三处不符合布尔类型的默认值 `off` 改为 `false`。不改样本和允许的属性值。该项记录为经上述处理的架构检查，不能据此推断整套 Strict 规范符合性。
- 45 个负对照包括 30 份临时生成的破坏包、4 次日期筛选错序检查、9 次 Strict 架构定向变异和 2 次表格样式文字方向变异。每份破坏包均要求四组规则检出。覆盖表格缺属性、尾注起始编号越界、脚注字体与正文底纹错序、图表标题缺正文属性、负轴编号、透视缓存断链、工作表多余的透视列表、母版、主题、备注和形状缺件、运动坐标写成百分数字符串、非法一致性声明及悬空关系。悬空关系须定位到对应部件并返回 `Sem_InvalidRelationshipId`。
- 77 份输入里 72 份直接通过 SDK，192 份导出件里 190 份直接通过。两种日期系统的 `grouped-*.xlsx` 原件和编辑件的整张工作表通过第四部分的原始架构。`CT_Filters` 要求先文本后日期，反向排列会失败。SDK 对合法混合条件报错，见[上游问题 2128](https://github.com/dotnet/Open-XML-SDK/issues/2128)。仅当文件名、唯一错误、部件、路径及出错元素全匹配且独立检查通过时，汇总列为 `sdk_difference`。加 `--require-sdk` 要求 SDK 零错误，当前返回 2。

### Strict 扩展属性

三份基础原件都通过包根关系指向 `metadata/properties.xml`。编辑公司名称后另存为 Transitional，改用 `docProps/app.xml`。按 ECMA-376 第一部分的扩展属性部件定义检查 Strict 的 `extendedProperties` 关系和命名空间，第四部分另查 Transitional 的 `extended-properties`。检查每份包的内容类型、关系和实际 XML。用页数、幻灯片数和标题向量长度三个非法值分别验证 SDK 与 Strict 架构的拒绝位置。[独立读取器](schema/properties.py)另测 19 个符合架构却改变属性值的反例。

三种格式共用 `metadata.extended_properties`。保留公司、经理、模板名、演示格式和超链接基址，区分空字符串与未设置。写出时应用程序标为 Syntra，工作表名与数量、幻灯片数与含备注的幻灯片数按编辑结果生成。未复制源应用版本、旧页数、签名或其他未建模的统计量。原始上传件单独保留。未带扩展属性部件的文件不新增该部件。

在主验证目录生成后，可以单独检查 LibreOffice 对属性的处理。最后一个参数指定全新的目录。

```powershell
$lo = Join-Path $env:ProgramFiles 'LibreOffice/program'
& "$lo/python.exe" -B tests/office/probe_properties.py "$lo/soffice.com" $out "$out/properties-lo"
```

[读回对照](probe_properties.py)用 LibreOffice 26.8.3.1 实测 12 份文件。原件和编辑件各用两种部件路径，打开及另存后重开的正文、A1 数值或幻灯片文字均符合预期。移动部件没有改变以下结果。

- 六份 Strict 原件在 UNO 中均未读到公司、经理和超链接基址，另存后对应元素缺失。Word 模板名变空，演示格式丢失。
- 六份 Transitional 编辑件均保留公司、经理和超链接基址。DOCX 还保留模板名。PPTX 在 UNO 中能读到演示格式，另存后该字段缺失。
- `properties.json` 的 `mixed_controls` 单列九份诊断样本。保持主文档为 Strict，只改扩展属性关系或只改属性 XML 命名空间，三种格式都仍丢失公司和经理。同时改成 Transitional 关系和命名空间后，两项均保留。混合样本不计入标准文件通过数。报告的 `differences` 保留另存前后的字段值。任一正式样本丢失字段时，整体结果为 `differences`。

### Strict 长度与百分比

三份 `strict-units.*` 用毫米、厘米、英寸、磅和两种派卡写法（`pc`、`pi`）表示长度。无单位的整数按所在字段解释。Rust 核对编辑前后的模型，[独立解包检查](schema/measures.py)对照原文和另存件的原生整数，[独立读取器](../../crates/export/tests/verify_office_readers.py)还在保留合法 XML 的前提下逐个改错 15 个值。

|样本|核对内容|
|---|---|
|DOCX|纸张宽高，负上边距，页眉页脚距离，`start/end` 缩进转为本例从左到右段落的左右缩进，悬挂、段距、行距、制表位和半磅字号|
|XLSX|修改 A1 并重算，图片仍锚定 C4，偏移为 228600、76200 EMU，左、上裁剪为 12.5%、5%|
|PPTX|文本框位置 952500、476250 EMU，四边内距分别换算，段落行距为 125%|

`schema.unit_controls` 记录非法单位、指数、负无符号长度、Strict 不允许的 `w:left`、将坐标写成百分比、将百分比或仅接收整数的字段写成长度等 9 个错误的实际 XPath。SDK 3.5.1 在四组规则下都把部分带单位值当成整数，DOCX、XLSX、PPTX 原件分别有 9、4、7 条诊断。原件需通过第一部分架构，并逐条匹配 SDK 的部件、路径、类型、原值与完整诊断。重打包件除预定部件迁移和命名空间前缀改名外必须相符，三份编辑件均要求零错误。汇总另测遗漏反例、篡改路径、保留旧前缀、增加伪报及抹掉整组诊断。`--require-sdk` 仍将原件差异视为失败。

### Strict 双向段落缩进

[ECMA-376](https://ecma-international.org/publications-and-standards/standards/ecma-376/) 第一部分 §17.3.1.12 规定缩进逐属性继承。同侧同时提供长度与字符数时，按百分之一字符表示的值优先。第四部分 §14.3.1.2 将 Transitional 的 left、right 分别对应到 Strict 的 start、end，字符属性遵循同一映射。从右到左段落的起始边在右侧。导出保留两个值，布局时才选择方向及单位。字符在浏览器与 PDF 中按段落字号的 em 换算，尚需与 Word 在文档网格及混合字号下对照。

[独立样本](../../crates/export/tests/fixtures/strict.py) 以两段无缩进文字标定页面边缘，另六段覆盖双向起始对齐、末端对齐、显式零、负值和字符悬挂。将 LeadR 改为 LeadREdit 后另存并重开。[读取检查](../../crates/export/tests/writer_logical.py)逐段核对转换后的方向、长度、对齐和字符数，8 个合法 XML 变异分别改错一项。[浏览器核验](logical_indents.py)重算编辑器、重开页面、导出 HTML 的段落框和字形边缘，再从 PDF 读取文字位置。两个浏览器导出的 PDF 中，左右起始 2.5 字符距基线分别为 27.49、27.48 磅，末端 1.25 字符分别为 13.75、13.74 磅，零缩进为 0，3 字符减去 0.75 字符悬挂后为 24.74 磅。两个基准段落源文件中的 `w:ind` 没有属性，也未继承缩进。重开件应省略该节点，不能擅自写入 `w:left="0"`。Zero 段明确设置了 `w:leftChars="0"`，必须连同固定值一起保留。七份反例覆盖基准段落意外重置、显式零丢失、缩进换边、段落框位移、旧 HTML 记录、字符值改成固定值及 PDF 文字缺失。

LibreOffice 26.8.3.1 的原件及编辑件有两处差异。下面是相对无缩进基准的距离，单位为磅。每个对照只改原件的一项属性，并重查其余段落是否保持原位。

|段落|原件与编辑件|单项改动与实测|
|---|---|---|
|Zero|均为 44.96|去掉 45 磅固定缩进为 −0.04，去掉零字符值仍为 44.96，改成一字符为 10.46|
|First|均为 31.43|去掉 0.75 字符悬挂仍为 31.43，改为 7.5 磅悬挂后为 23.93|

原件和改名重打包件逐页相同。记录见 `logical-native/results.json` 和 `browser-comparison.json` 的 `logical_indents`。这组观测只用于区分消费者行为，不能据此将字符值改写为固定磅数。

### 混合日期筛选与下载件复核

日期筛选另用 [XLibur.DocumentFormat.OpenXml 3.5.102](https://github.com/XLibur/Open-XML-SDK/releases/tag/v3.5.102) 复核[混合条件顺序修复](https://github.com/XLibur/Open-XML-SDK/pull/4)。同一校验程序在单独目录构建，结果写入 `schema.filter_comparison`。四组规则分别要求两种日期系统的原件、编辑件和原件重打包件共 6 份通过。反转 4 份原件和编辑件的条件顺序后，错误必须落在筛选器的文本条件上。汇总重算文件摘要，另检查篡改摘要、替换 SDK 版本和隐去一组错序错误都能被拒绝。官方 SDK 的差异记录和 `--require-sdk` 仍独立生效。

浏览器汇总也需要 .NET 8 SDK，可给 `tests/office/verify_browser_evidence.py` 传 `--dotnet`。检查 `browser-comparison.json` 中的 `schema.downloads`。排除与独立输入逐字节一致的附件后，按浏览器、报告、文件名和摘要逐件核对 Chromium 和 Firefox 的下载件。`browser_inputs.package_names()` 从重新上传清单和仅供外部读取的样本生成每个文件的预期次数。每个项目应有 77 份 DOCX、31 份 PPTX、14 份 XLSX。其中一份 DOCX 是换主题输入，另列在 `font_switches`。两个项目合计核对 242 份下载件和 2 份换主题输入。额外用三个反例在两款浏览器中同时替换同一份 DOCX、XLSX 或 PPTX，使各格式总数不变，仍须报出缺件和多出的件。注释表格与注释域的两份原件也分别做四组验证并核对上传摘要，见 `schema.note_tables_source` 和 `schema.note_fields_source`。另查两份由下载件生成的换主题输入件，计入 `schema.font_switches`。

加入正文总页数后，首批并行回归通过 148/151 项。Chromium 在隐藏工作表与跨表名称测试中，等待按钮稳定时达到 30 秒的用例上限。Firefox 刷新后，`index-series` 的图表断言达到 5 秒上限。每个浏览器使用一个工作进程复测，通过 150/151 项，Firefox 在刷新 `linked-series` 后等待图表时超时。两批均保留失败记录。

统一 Calc 打开和刷新的就绪检查后，两个新服务实例各用一个工作进程，151 项通过。增加多段页眉页脚后，首批通过 150/151 项。Chromium 的旧用例从页脚容器读取到默认对齐值 `start`。实际对齐已移到每个段落，改为检查两页的页脚段落均为 `right`。这次失败的首轮报告单独保留。

加入竖线和混排页眉后，首批通过 150/151 项。Firefox 在稀疏表插行后刷新，5 秒内没有找到 A2。跟踪记录中随后一帧的 A2 已显示 Origin。Office 用例改用[共用启动检查](../../e2e/tests/calc-navigation.ts)，先等待网格或启动错误，再按原断言检查内容。两种浏览器的 32 项定向测试均通过，含 20 项启动故障对照、2 次冷启动和 10 项插删与批注操作。

首次全量运行通过 182/183 项。Firefox 里把正文的 17 改成 127 后立即打开脚注，引用标记已更新，编辑器仍显示问号。改在脚注挂载后、首次分页前打开视图，旧构建在两种浏览器中均有六个字段未更新。分页结束时按注释、段落和行内位置更新只读字段，保留草稿。两种浏览器均核对初次打开的编辑器、正文改值、表格编辑、导出重开后的预览和 PDF。

Windows 发布构建在分离浏览器运行与回收名额后，Chromium 100 项和 Firefox 83 项在同一份首轮报告中通过，无跳过或用例重试。此前的失败见[PDF 冷启动](#pdf-冷启动)。198 份 Office 下载件均通过四组 SDK 规则，另核对了 125 份 PDF 的字体。工作区 1,279 项通过、23 项忽略，忽略项不计入通过数。联合核对覆盖 676 项登记读取检查，检出 433 个联合验证反例。独立分页检查覆盖 63 份 PDF 和 174 个反例，61 份分页 DOCX 通过四组 SDK 规则。另见[分页测试的首次超时记录](#pdf-冷启动)。

加入注释图片负偏移后，扩展回归首次通过 314/316 项。修正模板复制用例对文档标识的预期和 PDF 输入层的挂载时机后，Windows 发布构建重新运行整套用例。Chromium 208 项、Firefox 108 项均在首轮通过，无跳过或重试。其中 Office 联合核验覆盖 Chromium 100 个流程和 Firefox 83 个流程。每个浏览器各有 55 份 DOCX、31 份 PPTX 和 14 份 XLSX，共 200 份下载件通过四组 SDK 规则，另验 2 份字体切换 DOCX 和 127 份 PDF 的字体。重新采集 LibreOffice 读回记录后，使用以上浏览器首轮报告离线联合核对，通过 676 项登记读取检查，检出 448 个反例，其中 7 个检查进程关闭记录。独立分页核对 63 份 PDF、174 个反例和 61 份 DOCX。两种浏览器的负偏移样本在 LibreOffice 26.8.3.1 重开后均通过布局取样。

首次联合检查发现上传顺序与清单不符，随后检出旧读取结果、过期的 Impress 和 Calc 记录，以及未计入新增 DOCX 的下载清单。重新采集后，用同批浏览器附件和 LibreOffice 重开记录离线复核通过。现在先按注释变体清单逐个检查下载件，再核对其余文件数量和两种浏览器的文件名及重复次数，最后启动重开检查。

重新生成 `evidence.json` 后，若摘要变化，需按顺序重跑 `--phase calc` 和 `--phase impress`。联合检查在读取浏览器附件前核对四处引用，分别为 Calc 采集、Calc 打印和 Impress 采集使用的读取结果，以及 Calc 打印使用的采集结果。错误信息列出全部失效引用和应重跑的阶段。`reader-link-*` 四个反例分别替换一处摘要。

新增地区编号时，SDK 文件检查完成后调整了下载清单的计数。联合验收拒绝了旧版脚本生成的证据。保留首轮失败并用同批输入重新运行 SDK 校验后，通过了离线重放。现在先核对 SDK 校验脚本和输入清单，再读浏览器附件和启动 LibreOffice。反例 `schema-validator` 单独替换校验器摘要。

首次验收因 Impress 的 67 个取样点漏掉细线而中止，扩大[图案背景](#图案背景)取样区域后重新采集。联合核对还发现 Writer 正文页码测试改名后仍关联旧名称，现按新用例核对总页数、节页数和两种页码格式。两次失败都保留原始记录。汇总对照只说明这些样本及其检查结果，SDK 和外部应用分歧仍分项列出。

`schema.transitional_sources` 列出 70 份 Transitional 输入，另外 7 份 Strict 输入按部件验证。动态生成的表格样式样本单列在 `schema.rotated_text_source`。`schema.differences` 按目标版本列出分歧。13 份作用域实验工作簿也须通过所有版本的 SDK 检查。

`schema.semantic_controls` 复用[能力清单](capabilities.json)中的五处变更，先核对独立读取报告和文件摘要，再读取变更后的包。`DOCX.NOTES.FOOT_LINK` 将脚注链接改成尾注地址，两者都是有效地址。`DOCX.NOTES.IMAGE.SCOPE` 让尾注引用脚注的图片，两条关系均合法，独立读取器仍须检出图片字节不符。`XLSX.DRAWING_AREA.ANCHOR` 把图片从第 43 行移到第 42 行。两种日期系统下的 `XLSX.FUNCTIONS.*.REFERENCE` 都把 D2 的求和起点从 A2 截到 A3，缓存仍为 12，按引用范围独立求和为 8。这五份变更件必须通过四组 SDK 检查，同时被独立读取器判为语义错误。

## 生成样本与外部读者验收

在仓库根目录执行。用 `python -m pip install -r tests/office/requirements.txt` 安装与 CI 一致的[读取器和架构验证依赖](requirements.txt)。LibreOffice 使用自带 UNO 的 Python，Linux CI 使用系统 Python 和 python3-uno。运行期间请保持 Python 断言开启。每轮使用新的空目录。工作区测试在各自的子目录内生成文件，收集时拒绝缺失或未登记的用例以及重名文件，避免误用旧的撤销和重做结果。

```powershell
$metadata = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
if ($LASTEXITCODE) { throw 'metadata failed' }
$out = Join-Path $metadata.target_directory ("office-" + [guid]::NewGuid())
python -B tests/office/run_rust_tests.py $out
if ($LASTEXITCODE) { throw 'workspace tests or Office generation failed' }
python -B tests/office/run_checks.py $out
if ($LASTEXITCODE) { throw 'Office verification failed' }
```

[统一入口](run_checks.py)与 CI 使用同一组检查。生成 Rust 证据、启动各阶段以及回读原始日志时均按[必需用例](rust_requirements.py)核对 34 组共 243 个不同的测试。分栏组覆盖不等宽栏的完整网格、连续分节的同页条件、下一栏分节、混合栏宽的实测折行、行内与独立换栏、保留强制换栏点、续注与跨页栏高传递及剩余栏平衡。PDF 组还核对写出回执、单次重印、清理名额和排队顺序。每个用例都要且只能有一次通过记录。缺失、忽略和重复会在运行外部程序前一起报出。汇总时从原始日志重算，并分别用三种损坏记录验证。预检通过后按顺序运行六个阶段。每个阶段在开始子命令前写入 `checks-阶段名.json`，记录命令、退出码、耗时和首个错误，失败即停。记录中的 `passed` 代表该组检查执行成功，各消费者的实际差异仍以分项验收和联合报告为准。进程中断后保留 `running`。若要核对首次失败，请保存该轮完整目录，另开新目录重跑。

|可选参数 `--phase`|检查内容|
|---|---|
|`files`|独立读取器、逐项核对能力清单与七个报告反例、转场反例、打印进程观测、Writer 自然分页、四组 SDK 与标准架构|
|`calc`|UNO 隔离、跨格式重开、超时与关闭异常、Calc 数据与打印、另存件读回|
|`writer`|修订、段落边界及批注|
|`impress`|幻灯片继承、图形和导出的 PDF|
|`pages`|重打包后的分页、缩进、编号、制表位和奇偶分节|
|`variants`|变体导出、重开及原件下载|

Windows 默认使用 Program Files 中 LibreOffice 的 `python.exe` 与 `soffice.com`。Linux 默认使用 `/usr/bin/python3` 和 PATH 下的 `soffice`。可以用 `--uno-python`、`--soffice` 和 `--dotnet` 指定程序，用 `--standards` 指向已有标准压缩包目录。打印浏览器沿用 `SYNTRA_PDF_BROWSER`。单独指定阶段时须先备齐前序产物。浏览器联合检查见[跨应用对照](#跨应用对照)。

### 外部变体与原件保留

LibreOffice 为每份源文件建立单独的进程和用户配置，XLSB 也独立检查。先前共用一个进程时，Impress 在导出第八个副本后关闭原件时出现过 UNO 连接中断。现在每次导出后先处理待执行事件，遇到异常即停止该进程。`variants/sources.json` 在操作开始前记录 `pending`，包括源文件、摘要、步骤和当前文件。只有全部重开成功才清除该字段。`check-office-watchdog.py` 分别模拟导出和关闭时断开连接，要求保留最早的错误，生成与上传结果保持未完成。

LibreOffice 分别只读打开三份源文件各一次，用 `storeToURL` 导出该原件的所有变体，关闭原件后再逐份重开副本。共生成 20 份文件，包括 DOC、DOT、XLS、XLT、PPT、POT、PPS，ODT、ODS、ODP，带打开密码的 DOCX、XLSX、PPTX，模板 DOTX、XLTX、POTX，放映文件 PPSX 和宏容器 DOCM、XLSM、PPTM。另用 SheetJS 0.18.5 生成 [binary.xlsb](../../crates/export/tests/fixtures/binary.xlsb)，用 LibreOffice 核对整行 A1:C1。Calamine 0.39 能读取 A1，漏读另外两项 BrtShortRk 记录，只用它核对 A1。生成该固定样本时在空工作簿加入名为 Data 的工作表，用 `aoa_to_sheet([[12,23,35]])` 填充首行，调用 `writeFile` 时启用 `compression`。日常验收直接读取仓库中的样本。

逐份核对签名或主部件内容类型，再用 LibreOffice 禁用宏执行和外部链接更新后重开，核对首段文字、C1 和幻灯片标题。七份旧格式和 XLSB 还须命中各自的导入筛选器。检查宏容器和 XLSB 不含 `vbaProject.bin`。这组测试只验证原件保留与拒绝编辑，实际宏执行和外部访问还需单独监测。

另有三份[公开加密原件](../../crates/export/tests/fixtures/native-encrypted/README.md)，分别来自 Word、Mac Excel 和 PowerPoint。读者先核对固定 SHA-256，再用公开测试密码只读重开原件副本。检查 Word 两段文字（含末尾空段）、Excel 首表 A1 和 B1、PowerPoint 唯一一页的标题及正文，逐件核对生成应用和导入筛选器。服务器不接收密码。普通回归 `uploads_check_explicit_mime_and_inspect_generic_containers` 使用标准 MIME 上传这三份文件。外部变体验收另用通用 MIME 上传原名和更换普通 Office 扩展名的文件，均须在容器层拒绝编辑，下载字节不变。这些文件的应用信息来自文档元数据，未在本机运行 Microsoft Office。

`variants/sources.json` 记录 LibreOffice 版本、筛选器、主部件类型、源文件和样本摘要。服务器上传 24 份原件，另将七份旧格式、七份未加密的 OOXML 变体、XLSB 和三份加密原件改名上传。42 次上传均须无编辑副本，下载与原件逐字节一致。原名按格式或加密容器拒绝，改名后按复合容器或 `[Content_Types].xml` 拒绝，XLSB 应定位到 `/xl/workbook.bin`。用 `variants/uploads.json` 绑定读者记录。汇总时核对七次进程启动与回收，分别删除 PPS、PPSX、XLSB 和三份加密原件的改名证据，六次都必须检出缺失。再分别替换三份加密样本的生成应用和读回内容，六次均须拒绝。两个阶段使用[同一份检查](variant_evidence.py)，浏览器汇总重读证据并与变体阶段的结果比较。

[三份带 VBA 项目的 Apache POI 原件](../../crates/export/tests/fixtures/vba/README.md)单独走服务器验收。保留 DOCM、XLSM、PPTM 原件，仅修改主部件内容类型派生 DOTM、XLTM、POTM、PPSM。磁盘样本追加 `.bin`，不交给 Office 打开。七种文件各按原名上传一次，再改为普通编辑扩展名上传一次，另计 14 次上传。原名按格式拒绝，改名后必须指向相应的 `vbaProject.bin` 和精确 ZIP 条目序号，均不得生成编辑副本，下载必须与上传逐字节相同。

独立读者以固定摘要绑定上游样本，核对主部件与 VBA 项目的内容类型、关系和全部解包字节。`variants/uploads.json` 的 `vba` 字段单独记录结果。逐份模拟拒绝位置错误、项目缺失和项目截短一字节，共 21 项负对照。静态检查不覆盖运行时宏调用。

#### 外链图片、模板与数据连接访问监测

`run_checks.py --phase variants` 用[独立监听器](external_requests.py)在 Python 进程中绑定临时回环端口。以 `writer-pictures.docx`、`drawing-areas.xlsx`、`external-rich.pptx` 为基础，将各自一幅图片改为外部 `r:link`。DOCX 的设置部件另引用 `/template.dotx`，XLSX 的连接部件声明打开时刷新的网页查询 `/query.html`。样本不含宏，关系和内容类型部件使用默认命名空间。LibreOffice 26.8.3.1 无法打开将这两个部件改用 `ns0` 前缀的 DOCX。

先从样本读取五个地址并实际请求，再单独测试一次仅建立 TCP 连接，两轮都必须触发失败。正式监听覆盖服务器测试与随后独立启动的 LibreOffice 进程，直至该进程退出并回收。只允许开始、切换读者、结束三个探针。服务器另计三次上传，要求创建可编辑副本、逐字节下载原件并返回五条对应的导入提示。Word 同时存在内嵌预览与链接时优先预览。

桌面读者禁用宏和链接更新，只读重开同一批文件。检查 Writer 的两段文字、Calc 的工作表名与七个绘图对象、Impress 单页标题。`variants/external-requests.json` 绑定端口、请求路径、连接数、阳性对照及上传、读回、进程记录的摘要。汇总时重建三个包逐部件核对，分别清空三份读回内容和移除五条提示，八项负对照均须命中。

监测只覆盖指向指定回环端口的访问。尚未验证其他连接类型、Microsoft Office 桌面应用或宏调用。

### Calc 结构历史与读者报告

`xlsx_axis_history` 使用前端真实的编辑和历史命令，从 `layout-edited.xlsx` 开始，先在表头各插入两行、两列，再各删除一行、一列。分别生成 `layout-axis.xlsx`、四次撤销后的 `layout-undo.xlsx` 和四次重做后的 `layout-redo.xlsx`。冻结线跟随最后一个冻结单元格。检查 B3 与 C4、A1:C1 与 B2:D2、D5000 与 E5001 之间的往返，以及名称、公式、缓存和实际重算。

每次使用新目录，避免误读上一次的文件。CI 会归档生成的文档和独立读者的 `evidence.json`。其中 `check: reader` 是独立应用库读取检查，其余用例均要求检出指定损坏。单个失败不会中断后续样本，失败原因和耗时按用例保存，最终进程以非零状态退出。

在关闭 Excel 的独立桌面运行 `./e2e/tests/check-office-native.ps1 -Folder $out -ExcelCsv`。仅对 Rust 测试写出的固定样本执行推断，逐字节限制公式为算术示例 `=1+2`。四轮均记录原件和导入件摘要、六格值与显示文本、实际公式和转换清单。每轮检查两行三列、带逗号、引号及换行的字段、行末空字段和末列文字。

|模式|打开方式|验收|
|---|---|---|
|Text|相同 UTF-8 内容的 .txt 副本，三列指定文本|保留 `001`、字面量 `=1+2` 和中文|
|General|相同 .txt 副本，三列指定常规|记录前导零丢失和公式求值，中文须正确|
|AutoBom|增加 UTF-8 BOM，直接打开 .csv|记录推断，中文须正确|
|Auto|直接打开无 BOM 的 .csv|记录推断和中文是否误解码|

显式导入使用 [Workbooks.OpenText](https://learn.microsoft.com/en-us/office/vba/api/excel.workbooks.opentext) 的代码页 65001 和逐列类型。对照 `office-native-*.jsonl` 的 `changes` 和 `cells`。执行成功表示观测完成，自动模式出现 `encoding`、`leading-zeros` 或 `formula` 时仍须复核相应转换和用户损失提示。WPS 注册或模拟测试均不能代替 Excel 实机结果。

`calc-evidence.json` 记录 LibreOffice 版本、可用字体、检查耗时、实际导入文件的摘要和读取值。四种 CSV 导入均关闭公式执行。显式指定 UTF-8 时，推断模式会将 `001` 读成 1，文本模式应保留前导零。另两种模式留空编码字段，分别检查带与不带 UTF-8 BOM 的中文样本。

`verify_calc_print.py` 先核对验证脚本、函数样例、能力清单、读者报告和实际输入的 SHA-256，再将各 Calc 操作关联到清单中的用例。负对照覆盖批注串表、另存重开后丢批注、另存件摘要不符、旧报告、缺项、重复项、失败项、错误输入、数组表达式被替换、成员未更新、修复后循环未解除、修改前驱后公式未重算、局部名称重算未更新、日期系统错位、日期与颜色分组未随编辑更新、打印区域未随插入移动、排名未随分数更新、富文本颜色漏选、手工隐藏行丢失和隐藏表外露。拒绝全部反例后才读取 LibreOffice 导出的 PDF。查验时须确认三份报告的 `result` 均为 `passed`。若发布范围承诺 LibreOffice 能重新执行筛选，还须运行 `python crates/export/tests/verify_calc_print.py $out --require-filter-execution`，任何重筛、改值、改色或清除偏差都会使检查失败。

UNO 使用每次启动独有的本地命名管道。LibreOffice 启动和每次开档分别限时 120 秒，包含该次操作和关闭。连接失败会在启动时限内重试。旧入口固定重试 250 次，命名管道在第 25.144 秒就结束重试，短于同机实测的约 29 至 30 秒启动时间。超时后停止本次 Office 进程，保留文件名和已执行的步骤。如果 UNO 调用再过 15 秒仍未返回，Python 的原生计时器会向标准错误输出线程栈并以失败状态退出。每次开档都重置两个时限。强制退出可能留下临时配置目录。导出先写入独立临时目录，成功后再复制到输出目录。

#### LibreOffice 开档与关闭记录

Windows 上每个会话使用独立的 [Job Object](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects)。启动器在创建子进程前加入该组。关闭时只处理这一组进程。批量转 PDF 也使用这个边界。UNO 桌面必须通过配置目录核验且未超时，才会收到正常关闭请求。若拒绝、断开或调用超过 5 秒，停止该会话。即使成功回收这些进程，独立脚本也必须返回失败。已有操作异常时保留原错误。接受请求后取消调用计时器，等待启动器返回和组内进程退出。第 14 秒仍未完成会记录超时并停止进程组，另有 15 秒原生计时器保护控制进程。配置目录释放有延迟时重试清理。

在 Windows 的 LibreOffice 26.8.3.1 上，批量放映十份样本后多次出现关闭调用阻塞。切换命名管道后，开始关闭和桥超时分别在第 80.038、85.053 秒，进程退出码 1。此时可观察到 `UpdateCheckThread`。原测试配置只关闭了更新器，本机安装的 `onlineupdate.xcd` 还在 `Jobs/UpdateCheck/Arguments` 里启用了自动检查。上游的[检查任务初始化](https://github.com/LibreOffice/core/blob/master/extensions/source/update/check/updatecheckjob.cxx#L112-L122)和[更新检查线程](https://github.com/LibreOffice/core/blob/master/extensions/source/update/check/updatecheck.cxx#L394-L405)均包含启动后的延迟等待。

测试仅在其新建的临时配置内关闭这项后台任务。需指定带类型的 Job 路径和布尔属性。首次仅用普通节点名时，回读 `registrymodifications.xcu` 仍为 true，关闭再次超时。修正后回读为 false，默认渲染下同样十份文稿在第 80.481 秒请求关闭，2 毫秒后接受，再过 233 毫秒进程组清空。禁用 OpenGL 的另一组在第 80.153 秒请求关闭，2 毫秒后接受，182 毫秒后进程组清空。两个无界面冒烟会话也正常退出，从接受到清空分别为 258 和 156 毫秒。这些结果只覆盖收尾等待，不能据此解释切页期间崩溃或其他机器上的启动延迟。

`checks-<phase>.json` 指向 `uno-<action>.jsonl`。每次采样记录自启动以来的毫秒数、启动器 PID 和退出状态。Windows 还记录组内 PID、已观察到的应用和辅助进程名称、退出码与退出信号。退出码先变化时仍需等到退出信号。按 `connected`、`shutdown`、`accepted`、`waiting` 和 `reaped` 复核顺序。快速退出可能没有中间等待记录。时间点是观察上界，连接成功时间和关闭请求返回时间不能代替底层连接断开时间。联合验证重查 Calc、Writer 和 Impress 记录，拒绝缺失会话、计时回退、启动器替换、强制退出和未清空的进程组。

用 LibreOffice 的 Python 运行 `e2e/tests/check-uno-profile.py`。覆盖正常释放、拒绝、断开、未确认配置、关闭调用卡住、接受后等待超时及文件锁重试。Windows 另用两个隔离实例验证启动器退出后仍有子进程、两组互不影响、关闭时只回收所属进程。再启动一个持有配置文件锁的子进程，等待其启动器退出。关闭函数返回后须能立即删除该文件。用 `e2e/tests/check-office-watchdog.py SOFFICE 路径/fields.csv` 验证第三次开档超时、阻塞时输出调用栈和非零退出。输入目录还需包含 `nested-geometry.pptx`。

本次 Windows LibreOffice 26.8.3.1 的两个冒烟会话、Calc、Writer 修订与段落边界、Impress 共 6 个会话，从接受关闭到进程组清空为 204 至 255 毫秒。Calc 的 87 项检查中，关闭请求在第 59,523 毫秒返回。第 59,676 毫秒已读到应用退出码 0，尚未收到退出信号。第 59,778 毫秒才观察到应用退出信号、启动器退出且进程组为空。另以真实长驻进程和模拟关闭应答复测，在 14.001 秒报告等待超时并清空进程组。

Writer 负偏移下载件在并行负载下重现了接受关闭后持续等待的情况。第 55,341 毫秒接受请求，第 56,058 毫秒读到 `soffice.bin` 退出码 0，第 69,312 毫秒仍无退出信号，启动器和 `conhost.exe` 的状态均为 259。控制程序在 14 秒的等待预算耗尽后记录状态并报告超时。即使文件内容已经读回，此次运行仍记失败。

复测时，Writer 段落分隔符下载件也在退出时达到同一限时。第 57,816 毫秒已读到 0，第 71,590 毫秒仍无信号，启动器和控制台进程的状态均为 259。两次分别来自独立的临时配置和进程组。这能排除单一文件触发的解释，尚不能确认系统等待的原因。

另用 PowerShell 的 `Measure-Command { python -B -c "pass" }` 测量同机空操作。两次分别用时 0.640 秒和 124.747 秒。这个对照包含 Python 启动、执行和退出全过程，没有分离启动与回收耗时。它表明同机其他命令也可能出现长延迟，不能由此推断与 Office 进程等待的原因相同。

单独的 Impress 表格负对照通过本地 [XBridgeFactory](https://api.libreoffice.org/docs/idl/ref/interfacecom_1_1sun_1_1star_1_1bridge_1_1XBridgeFactory.html) 获取 UNO 桥，监听释放通知。接受关闭时刻为第 43,360 毫秒，收到通知后，第 43,540 毫秒读取到应用退出码 0，尚无退出信号。第 43,668 毫秒观察到启动器返回 0 且进程组为空。该观察不能确定前一次 Writer 卡顿时连接在何时释放。

#### Calc 与 Impress 的失败定位

`calc-evidence.json` 的每个检查和 `impress-pages.json` 顶层使用相同的失败记录。开档前保存 `position`。读取时更新内存中的对象位置，捕获异常后立即把首个错误写入 `failure`，随后尝试关闭。后续错误按顺序写入 `cleanup_errors`。除文件名、摘要和步骤外，比对失败还包含 `field`、`actual`、`expected` 及相关位置。Calc 使用工作表与 A1 地址，Impress 的页码、形状序号、表格行列均从 1 开始。若控制进程硬退出，只能依靠最近一次落盘的位置和原生调用栈。另存件的 ZIP 检查及重新开档使用另存件的摘要。

真实负对照将 CSV 第二次导入的 `fields!A1` 从 `001` 改成 `002`，再强制第三次导入超时。两次失败各自保留。另一份对照改动 PPTX 第 1 页第 4 个形状的第 1 行第 3 列，核对预期 `Tall` 和实读 `Changed`。模拟同次读取失败后丢弃修改、关闭、清空事件队列均失败，检查三次清理错误不覆盖首次偏差。

离线比较写入 `print-evidence.json` 和 `page-evidence.json`。出现结构化偏差时，先读 `failure` 中的文件、阶段、字段、实际值和预期值。PDF 页码、文字片段、字符、图表序列及数据点从 1 起算。像素坐标从左上角的 (0, 0) 起算。文字片段报告包含实际字体和以磅计的边界。Calc 的缺损色块另记边界与第一个错误像素。图表的 `point` 对应数据行、`series` 对应数据列。已登记的外部应用差异仍单独报告。

用 `python -B tests/office/test_office_comparison.py <目录> calc` 和同一命令的 `impress` 参数重放六项负对照。测试在临时目录里将 Calc 的绿色色块挖掉一个像素，覆盖 Impress 首张幻灯片的背景采样点，将标题 Beta 的末字母改成 o。另改动一处跨表图表刷新值、一处 Impress 数据点和一处嵌入工作表的数值。每项均核对首次偏差的位置及两侧值。改写后的 PDF 采用新摘要，避免仅靠旧摘要报错。

Windows 上曾在并行执行浏览器与 Calc 验证时发生一次真实的启动超时。关闭 Office 后控制进程仍未返回，需手动停止。该次发生在增加强制退出保护前，未能取得卡住的调用栈。

### 公式重算

`arrays.xlsx`、`arrays-saved.xlsx` 和 `arrays-edited.xlsx` 检查固定区域的[单格及多格数组公式](https://support.microsoft.com/en-gb/excel/guidelines-and-examples-of-array-formulas)。每个区域只在左上角输出一个 [SpreadsheetML 公式节点](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.spreadsheet.cellformula)，保留 `t="array"`、`ref` 及逐格结果。原件故意省略 D3，其余公式缓存写成 −999。独立检查分别篡改区域、表达式、成员结果、依赖结果和错误值。另测共享公式和 XFD1048576 远端单元格共存、结构编辑拆分数组及不完整区域。

把 A2 从 2 改为 5，F2 与 F3 应从 82、152 变为 106、182。再把 B3 改为 10，D3、E3、G3 应为 20、30、10，F2、F3 应为 118、202，H3 保持除零错误。用 `-Grep 'Calc fixed arrays'` 复测浏览器保存和刷新。LibreOffice 逐格检查三份样本，把 B3 还原为 6 后另存，再由 Rust 重新导入并双向修改 A2。用 `e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'arrays*.xlsx'` 在 Excel 独占桌面复核区域和重算。动态溢出范围未纳入这组检查。

`formula-errors.xlsx` 和 `formula-errors-saved.xlsx` 同时包含跨表循环、依赖循环的公式、未知函数、错误回退和独立计算。Syntra 对循环保留原公式并写入 `#VALUE!` 缓存，未知函数写入 `#NAME?`。LibreOffice 26.8.3.1 重算后分别报 522 和 525，回退值为 17，独立计算结果为 6。把 Other!A1 改成 8、Tests!B1 改成 `=ABS(D1)` 后，Tests!A1:F1 应得 9、4、4、4、18、6。Excel 脚本可用 `-FixturePattern 'formula-errors*.xlsx'` 单独运行。

[独立预期](formulas.json)列出 23 个标量函数的参数类型、数量范围和 92 个用例。D 至 G 列分别检查常规输入、空值、错误与边界。两种日期系统的原件把全部公式缓存写成 −999，A2 从 4 改到 12 时，C3 应从 40 变为 120，两个查找结果也应随之更新。Rust 核对函数清单、参数数目及重新导入结果。openpyxl 分开检查公式文本和带类型的缓存。发布版浏览器回归用 `-Grep 'Calc recalculates the function catalog'`。

函数名统一使用 [AVERAGE](https://support.microsoft.com/en-au/excel/functions/average-function)，移除 AVG 别名。[TRIM](https://support.microsoft.com/en-us/excel/functions/trim-function?ui=en-us) 保留不换行空格。[NOW](https://support.microsoft.com/en-us/excel/functions/now-function) 与 [TODAY](https://support.microsoft.com/en-us/excel/functions/today-function) 返回数值序号。Syntra 在同一次求值中共享 UTC 时刻，外部应用按测试机本地时间独立核对，跨时区或午夜时不能直接比较两者的日期。

LibreOffice 打开每种日期系统的原件、重算件和编辑件，完整重算后反向切换 A2 再测。26.8.3.1 和 26.2.7.3 在六份样本的两轮重算中给出了相同的偏差，每次有 13 个地址与预期不同。D2、D3、D4、D6、F4、G3、G4、G6、G7 把引用的布尔值计入聚合，G2 对混合文本和布尔参数返回错误，G14 至 G16 对非法文本位置或长度返回 502。普通检查只允许已记录的具体偏差，且各版本样本须一致。运行 `python crates/export/tests/verify_calc_print.py $out --require-formula-execution` 要求全部符合预期，查看 `formula-evidence-strict.json` 的逐项结果。在独占的 Excel 桌面运行 `e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'functions-*.xlsx'` 复核六份文件，脚本拒绝其他 COM 提供方。

### XLSX 日期和空字符串重开

用 `dates-1900.xlsx`、`dates-1904.xlsx`、`values.xlsx` 和 `values-roundtrip.xlsx` 分别核对打开、保存包、重开三步。日期样本把 A5 改为 90.5，格式由显示毫秒改为显示到分钟。独立核对日期系统、A1:B7 数字类型、公式与缓存，确认 A5 与 A6 已使用不同数字格式。重开重算后 B5 应为 91.5，A5 应显示 `1900-03-30 12:00` 或 `1904-03-31 12:00`。保留 `calc-readback/` 中的四份另存件。汇总重新读取原始 XML 并核对文件摘要。

LibreOffice 26.8.3.1 实测四份文件可重开，日期值、缓存和新格式均通过。1900 系统序号 1、59、60 分别显示为 1899-12-31、1900-02-27、1900-02-28。两份值样本在首次打开就将 B1 读为 EMPTY，另存后 XML 和重开结果均为空白，C1 仍为 `00123`。运行 `python -B crates/export/tests/verify_calc_print.py $out --require-value-preservation` 要求完全一致，本机严格检查如期失败。详见 `values-evidence-strict.json` 的 `value_differences`。常规检查保留这些偏差，并拒绝伪造的类型、前导零、日期格式、序号和另存件摘要。另对真实另存件逐一改动 B5 缓存、B5 公式、A5 格式和 C1 文本。每项须在对应单元格检出指定错误，结果见 `changed_copies_rejected`。

在关闭 Excel 的独立桌面运行 `./e2e/tests/check-office-native.ps1 -Folder $out -ExcelValues`。只使用有 Rust 生成记录的样本，独立启动 Excel，重算并将编辑结果另存为副本，检查 XML，再用 Excel 打开副本。检查 A1 空白、B1 空文本与 C1 前导零以及早期日期的显示。报告记录失败阶段和首个差异。本机 Excel 注册指向 WPS，检查在注册阶段被阻塞。模拟检查与真实 Excel 的结果分开。

浏览器资源和服务端构建后，执行 `./scripts/test-e2e.ps1 -SkipBuild -Project firefox-smoke` 验证选区、剪贴板事件、筛选、打印和保存中切表的 CSV 下载。用 `-Project ui-tests -Grep 'Calc CSV keeps|Calc export commits|Calc prints all worksheet pages|Calc separates manual hiding|Calc clipboard events|Shift-click extends a range'` 运行 Chromium 对照。发布构建加 `-Release`，计时方法见[性能验收](../benchmark/README.md)。每个隔离实例在 `playwright/first-run.json` 中保留结果，不自动重试。

跨页用例通过 Chromium 打印接口和 Firefox WebDriver BiDi 分别生成 PDF。Firefox 每个测试进程只启动一个打印会话，每次打印都在新隔离上下文中显式创建窗口并在结束后关闭上下文。沿用窗口原有视口，纸张由工作表的 `@page` 规则指定。首次打印前等待所选工作表激活，且目标单元格实际可见。仅检查网格全文会把过滤掉的行误当成可见行。打印窗口的创建和 PDF 生成时间、实际视口保存在 `calc-print` 注解。会话或窗口创建失败与页面内的 WASM 启动错误分开记录。基础样本用 PDF.js 逐页核对 90 个行标识的顺序、末页跨表重算值及其他工作表文本的排除情况。PDF 随测试结果保存。

在 Windows 的 Firefox 162.0.1 空白页对照中，指定默认视口后新建窗口耗时约 45 秒。单独调用 `browsingContext.setViewport` 时，页面尺寸已改变，命令仍然超时。设置 `defaultViewport: null` 后，空白窗口创建约 0.28 秒。用 `-Grep 'Calc prints all worksheet pages|Calc groups dates|Calc filters colors'` 复核实际打印。最近一轮 Firefox 的 10 个窗口耗时 210 至 239 毫秒。通过打印耗时与创建窗口耗时分别判断分页和浏览器开窗问题。

颜色筛选测试在提交编辑后延迟保存请求，输入非法颜色，待保存完成再检查错误仍显示在筛选输入框旁。修改输入后错误应清除，筛选结果保持到下一次有效操作。日期和排名输入也独立于保存状态。

第二个样本 `print-settings.xlsx` 由 `generate_external_fixtures.py` 直接写入标准部件。原件的打印区域为 B3:D92，重复首行和首列，隐藏第 4 行和 C 列。D91 的公式使用区域外的 A2 和隐藏的 C4，错误缓存 −1 必须重算为 7123。浏览器只打印活动表，逐页检查 28、28、28、5 条可见记录和重复表头。Chromium 还检查隐藏行列不参与键盘导航，打印区域外的 B2 在编辑器中仍可见。

生成 `print-edited.xlsx` 时插入一行一列并把工作表移到第二位。独立读取器检查新区域 C4:E93、作用域、标题、行高、列宽、隐藏状态及公式。LibreOffice 分别重算两份文件并导出整本 PDF。运行 `verify_calc_print.py` 时核对文件摘要、工作表顺序、89 条记录的完整顺序、逐页表头和末页值，将各页行数写入 `print-evidence.json`。

`drawing-areas.xlsx` 重复首行和首列，分别打印 C4:E35、G40:I43。F36 插入一行一列后，第二块变为 H41:J44，图表移至 G41。独立读取器检查两个区域、绘图命名空间、六张图片和图表的锚点与尺寸。浏览器在编辑前和保存重开后各打印三页。PDF.js 按 CSS 像素栅格化，以每页绿色角标为原点，核对红、蓝、青色块在区域边界处的裁切，以及跨页品红色块上下两段的高度。位置和尺寸允许两像素误差。橙色位于省略区域，任何一页都不能出现。图表标题只应出现在最后一页。

这两份工作簿还用于验证同表图表。openpyxl 对编辑件逐点核对 Sales 的分类范围 A2:A4、数值范围 B2:B4、缓存和工作表内容。四个负对照分别改坏两处引用和两类缓存。LibreOffice Calc 导出 PDF 后，在两份工作簿中各把 A3 从 West 改成 South，B3 从 20 改成 −7.5。通过 UNO 重新读取图表对象，首尾两点须保持不变。参见 `calc-evidence.json` 的 `chart` 和 `changed_chart`。把刷新后的结果换回旧数据应触发 `stale_series`。Rust 的 `xlsx_cell_counts_include_chart_and_pivot_coordinate_lookups` 另查横向选区重开后修改 B2 并再次导出时的范围和缓存。

LibreOffice 使用自身的纸张和分页，样本共两页。PyMuPDF 按 72 dpi 检查裁切后的像素，比较插入前后的色块边界和面积，结果写入 `drawing_boxes`。在安装 Microsoft Excel 的独立测试桌面上，使用新的输出目录，先生成样本，再运行以下命令。Excel 侧要求打印区域、重复标题和七个对象完整，导出后单独核对两份 PDF。仅运行 LibreOffice 不能作为 Excel 的验收结果。

```powershell
./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'drawing-areas*.xlsx'
python crates/export/tests/verify_calc_print.py $out --excel-drawings
if ($LASTEXITCODE) { throw 'Excel drawing verification failed' }
```

`print-default.xlsx` 省略默认行高，执行相同编辑后应保持字体、行高和逐页行数。`print-large-edited.xlsx` 将单元格字号改为 12 磅，要求行高增加、首页记录数减少。Windows 上 LibreOffice 26.8.3.1 实测默认行高样本编辑前后均为 53、36 条，放大字号后为 45、44 条。其他环境按同机对照判定，保留实际字体和行高供复核。

Linux 系统剪贴板验收需要 Xvfb、xauth、xclip 和已安装的 Playwright Chromium、Firefox。构建后运行 `bash scripts/test-clipboard.sh`，发布构建加 `-Release`。每个浏览器独占一个虚拟显示器，外部 xclip 写入和读取剪贴板。普通 UI 测试排除这些用例，避免改写用户桌面的剪贴板。

在没有其他文档打开的 Windows 测试桌面上，可对同一批生成文件执行以下检查。脚本只打开测试副本，检查三组动画的目标、触发方式、时长、延迟和行为数，在 Excel 中完整重算 `imported-standard.xlsx` 和两份 `scopes` 样本并修改输入复测，检查 `visibility` 的隐藏级别及 `filtered` 的改分重筛和清除结果，在 Word 中读取第二节的奇偶页眉和起始页码。

```powershell
powershell.exe -NoProfile -NonInteractive -File e2e/tests/check-office-native.ps1 -Folder $out
if ($LASTEXITCODE) { throw 'Office COM verification failed' }
```

COM 注册名可能由 WPS 提供。运行前按已注册的可执行文件识别提供方，启动后再核对运行路径。读取时间线不能证明放映时的点击、依赖和逐帧位置正确。

## PPTX 页面、占位符与讲者备注

### 主题色重映射

`maps.pptx` 用一套自定义的 12 色主题，让同一颜色在母版、版式和页面上指向不同色槽。[母版映射](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.colormap?view=openxml-3.0.1)的目标是原始调色板中的色槽。检查[覆盖声明](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.colormapoverride?view=openxml-3.0.1)时，分别处理省略、显式恢复母版、自定义完整映射。不能把交换后的两个颜色再交换一次。

六页都在 (24,24) 采样背景，在 y = 360、x = 120 至 820 每隔 140 像素采样色块。下表列出所用的物理色槽。最后两块应始终为浅色 2 和固定 RGB `#20B060`。第一块来自母版，第二块来自版式，其余来自页面。最后一块的文字使用 tx1。

|页|版式和页面声明|背景 bg1|第一块 accent1|第二块 accent2|第三块 tx1|第四块 hlink|
|---|---|---|---|---|---|---|
|1|两层均省略|lt2|accent2|accent1|dk2|folHlink|
|2|第二版式覆盖，页面省略|accent4|accent3|accent1|accent2|hlink|
|3|第二版式，页面恢复母版|lt2|accent2|accent1|dk2|folHlink|
|4|第二版式，页面另行覆盖|accent6|accent1|accent5|accent3|accent2|
|5|第一版式，页面显式使用默认对应关系|lt1|accent1|accent2|dk1|hlink|
|6|第二版式，页面交换链接和强调色|lt1|accent2|accent3|hlink|accent6|

用 `PPTX page identity keeps maps` 验证编辑备注、刷新、缩略图、PDF、导出和重新上传。独立读取器沿每页的版式和母版关系核对调色板、映射、图形和文字，8 个反例包含将主题色写成等值 RGB 和把固定 RGB 换成主题色。PDF 还要逐页提取文字，单改文字颜色的反例必须在全部色块仍正确时被检出。Rust 测试还要在更换版式、修改主题、快照恢复和再次导出后检查文字与渐变色标。

Impress 26.8.3.1 中，原件和编辑件的 42 个点逐一相同。与表中预期相比，第 3 页的背景、第一、三、四块沿用第二版式。第 4 至 6 页的背景和前两块仍按所属模板着色。逐段提取 PDF 文字后，第 3 页的 tx1 也沿用版式的绿色，另五页符合预期。用 `e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'maps*.pptx'` 在 Microsoft PowerPoint 打开两份文件，保留逐页 PNG 和版本信息，复核以上 13 个采样点和第 3 页文字颜色。

### 主题色变换与换主题

用 `generate_backgrounds.py` 生成 `schemes.pptx`。在 `-Grep 'PPTX page identity keeps schemes'` 中，先切换到 Midnight，再写备注、重载、下载 PPTX 和 PDF，最后重新导入。主题引用保留最多 64 步有序变换。本组覆盖 `lumMod`、`lumOff`、`tint`、`shade`、`alpha`、`alphaMod`、`alphaOff`。独立检查器沿版式和母版的关系读取新主题，逐个比较图形、表格填充、上边框、文字、图表系列、单点及网格线的色槽与有序变换。`PPTX.SCHEME.*` 有 14 个破坏性对照。

- 第一、二块交换 [lumMod](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.luminancemodulation?view=openxml-3.0.1) 和 `lumOff`，用 HSL 亮度独立计算。换主题后分别得到 `#88D7FB` 和 `#39BDF8`。
- 第三块先将不透明度设为 80%，再乘 50%，最后加 10 个百分点。第四、五块在线性光空间分别以 75% 和 60% 的原色比例混合白色和黑色，核对 [tint](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.tint?view=openxml-3.0.1) 和 [shade](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.shade?view=openxml-3.0.1)。
- 第六、七块最初都是 `#4F81BD`。第六块引用 `accent1`，换主题后变为 `#38BDF8`，第七块和第二格的固定色保持原值。

每页取 12 个点，包含两个柱形、两个单元格和上边框。按 960 × 720 像素渲染，RGB 各通道允许相差 2。另读 PDF 文字颜色，要求 Sun 和 Ice 分别从 `#6D548B`、`#4F81BD` 变为 `#F0AE04`、`#38BDF8`。Impress 的 `pages` 检查覆盖原件和导出件，浏览器画布及 PDF 检查覆盖换主题后的结果。`check-office-native.ps1` 在 PowerPoint 导出两张 PNG 后使用同一组取样点。

### 图片背景

`tiles.pptx` 用四种颜色构造两张 PNG。颜色分界线同时标识源图和目标区域的位置。按[源矩形](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.sourcerectangle?view=openxml-3.0.1)处理带符号的边距，按[平铺参数](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.tile?view=openxml-3.0.1)先缩放、再对齐、最后平移。显式 [DPI](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.blipfill?view=openxml-3.0.1) 优先，未指定或为零时读取位图密度。没有可用密度时，编辑器按 96 DPI 计算。直接使用内嵌 PNG、JPEG、GIF，支持 PNG pHYs 和 JPEG JFIF 的密度信息。其他可转换的图片见[背景图片格式](#背景图片格式)。

|页|来源与参数|独立预期|
|---|---|---|
|1|母版从左、上各裁 25%，目标四边各留 10%|左上角为 (96,72)，颜色在横坐标 352 和纵坐标 264 处切换，页边保持白色|
|2|版式从左裁 25%，宽度放大两倍，居中后向右移 20、向上移 10 像素|首块从 (380,290) 开始，大小为 240 × 120，奇数行和奇数列分别镜像|
|3|页面向左扩展 50%，图片不透明度 50%|前 320 像素留白，下层版式不透出，另外四个区域各自与白色合成|
|4|右下对齐，按 192 DPI 横向放大三倍、纵向放大两倍，水平镜像|平移后首块起点为 (680,620)，上排方向不变|
|5|无显式 DPI，无缩放和偏移|160 × 120 图片按内嵌 192 DPI 平铺，每块 80 × 60|
|6|原图 1,920 × 1,440，显式 96 DPI，横纵缩至四分之一|存储尺寸缩至 1,024 × 768 后两个缩放值均为 46875，每块仍为 480 × 360。保留 PNG 自身的 192 DPI|

用 `python crates/export/tests/fixtures/generate_backgrounds.py` 重建主题色、图片、图案、渐变和格式转换样本，以及动画 WebP 反例。`PPTX page identity keeps tiles` 写入备注，重新载入并检查缩略图、实际 PDF 和重导入结果。`background_cases.py` 独立检查 41 个位置、图片密度、物理尺寸及每级背景关系，另有 11 项单点破坏测试。`./e2e/tests/check-office-native.ps1 -Folder $office -FixturePattern 'tiles*.pptx'` 分别从 PowerPoint 导出原件和编辑件的 PNG，按同一组坐标核对。

Windows 上 LibreOffice 26.8.3.1 对原件和编辑件的 41 个位置逐点一致。与预期对照，第 1、2、3、4、6 页分别有 2、6、1、2、3 个点超出容差。第 6 页的内嵌密度与填充指定的密度不同，丢掉 PNG 的 pHYs 后会改变其中 3 个点。脚本分别检查图片元数据和两份 PDF。第 1 页另有画布、PDF 两个损坏对照，在 (40,120) 把白色边距改成红色以复现打印越界。

### 背景图片格式

`formats.pptx` 的六页均由红、绿、蓝、黄四个象限组成。输入与导出分别测量，不能直接拿两张截图相似当作正确。按表中的物理周期，检查每个象限及横向、纵向和对角重复后的颜色。每页 7 个点，图像分界线不参与取样。

|页|原始媒体|导出和回读要求|96 DPI 画布上每块的宽 × 高|
|---|---|---|---|
|1|GIF，160 × 120|保留 GIF 和逻辑画布|160 × 120|
|2|BMP，160 × 120，横向 192、纵向 96 DPI|PNG，横向缩放 50%，纵向 100%|80 × 120|
|3|静态无损 WebP，红色象限透明度约 50%|PNG 的红色象限保留 alpha 128，在白底上呈粉色|160 × 120|
|4|SVG 只有 viewBox|从 viewBox 推导宽高|160 × 120|
|5|SVG 为 1 × 0.75 英寸|每英寸换算为 96 像素|96 × 72|
|6|SVG 为 2048 × 1536，平铺缩放 12.5%|PNG 为 1024 × 768，横纵缩放 25%|256 × 192|

SVG 仅接收带固有尺寸或 viewBox 的自包含静态图形。以禁用外部资源加载的 resvg 栅格化，原件保留矢量内容。输入上限为 512 KiB、4096 个 XML 节点和 48 层嵌套，同时受文档图像像素预算限制。文字、外链、脚本、引用、嵌套图片等内容超出该范围。动画 WebP 也会给出提示，不提取首帧充当动画。

用 `-Grep 'PPTX page identity keeps formats'` 检查浏览器编辑备注、刷新、缩略图、PDF、导出和重导入。独立读取器解码导出图像，对照内容类型、像素、透明度、DPI 和平铺周期。6 个包内反例分别测试各页参数，另有篡改缩略图、PDF 和下载文件的反例。运行 `./e2e/tests/check-office-native.ps1 -Folder $office -FixturePattern 'formats*.pptx'`，用 PowerPoint 导出逐页 PNG 并保留版本及打开提示。

Impress 26.8.3.1 在编辑件中通过全部 42 个采样点。原件第 6 页只看到红色，4 个点与预期不符。对 SVG 转出的位图，跨文件比较每个通道最多允许 1 级量化误差，单独记录第 6 页原件的已知偏差。汇总的 `formats.impress_differences` 对应原件，`formats.impress_edited_differences` 对应编辑件。PNG 的显式密度与内嵌密度不同时仍需单独测试，不能用 BMP 转换结果代替。

### 图案背景

用 `generate_backgrounds.py` 构建 58 页 `patterns.pptx`。前 54 页分别展示 [DrawingML 预设](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.presetpatternvalues?view=openxml-3.0.1)，最后四页分别省略预设、前景色、底色和三者。原件和导出件中的完整声明必须各覆盖 ECMA-376 Transitional 架构 `ST_PresetPatternVal` 的全部取值，且每个取值只出现一次。母版横线使用主题 accent1，第二页由版式覆盖为竖线，第三页由页面覆盖为半透明红色斜线。

[微软的填充规则](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/c0c046ec-a61d-405d-88fe-74d8487a37d7)给出的基础缺省值为 `pct5`、黑色前景和白色底色。显示时应用缺省值，导出保留属性与子元素的省略。独立读者比较母版、版式和页面图案，15 个破坏对照包含把省略值显式写回、交换纹理方向、替换预设、修改颜色和透明度。

用 `./tests/office/check-pattern-hatches.ps1` 重采 Windows GDI+ 原始纹理。按 96 dpi 每格 8×8 像素测量，取红色通道低于 128 的像素为前景。用 WPS 实测图案起点校准相位，球形纹理旋转 180 度。大网格与交叉线使用相同的纹理，各自保留原生名称。百分比名称表示预设，纹理的前景像素占比可能与名称中的数值不同。

在 Chromium 和 Firefox 运行 `-Grep 'PPTX page identity keeps patterns'`，改备注、刷新、导出并重开。缩略图和 PDF 各检查 3,886 个位置，每页覆盖完整的 8×8 纹理和三个跨周期点，每通道误差上限为 12。打印时将背景图案单独合成以避免浏览器平滑细线，PDF 读取器在五倍分辨率下取像素中心。分别篡改缩略图颜色、覆盖 PDF 第三页、颠倒下载件的斜线方向，两个浏览器的证据都必须拒绝这三项修改。Windows 发布构建中两个浏览器均通过全部取样和三个负对照，下载件与独立 Rust 生成的备注编辑件逐字节相同。

- 用 `./e2e/tests/check-office-native.ps1 -Folder $out -WpsPatterns` 单独对比 WPS 两份文件的 116 张 960×720 PNG。按页核对 RGB 全图摘要，另记每页偏离项目预期的点数。WPS 12.1.0.30321 的 58 页在备注编辑前后逐像素相同。仅第 55、58 页将省略的预设画成横线，两页各有 8 处差异。检查器对这两页只接受完整的缺省点阵或横线。
- LibreOffice Impress 26.8.3.1 输出的两份 PDF 在 3,886 个位置逐点相同，线段几何记录也一致。与项目纹理相比，1,657 点有差异。前 54 页只得到 42 套不同的线段与填充记录，例如第 5、10、44、45 页的斜交叉、大棋盘、实心菱形和空心菱形具有相同的记录。在第一页的取样区域外加一条线，要求颜色取样保持不变，几何检查只能报告第一页变化。第一页横线宽 0.1 磅，间距中位数 2.806 磅。第 11 页的 5% 点阵变成了 135 度斜线。第三页把 50% 透明度应用于整组。第 55、56 页只画底色，第 58 页与母版横线相同。通过 `patterns.impress_geometry` 和 `patterns.impress_differences` 分别查看 PDF 绘制指令和取样差异。
- 每页原有的 67 个取样点在 14 页上只读到一种颜色。对页面左上角距两边各 20 磅的 72 磅方块按 288 dpi 渲染，12 页能读到细线，仅第 55、56 页仍是纯蓝。原件和备注编辑件的 58 对局部像素摘要全部匹配，见 `patterns.impress_patches`。反例将第一页的细线盖成蓝底，67 个点不变，局部检查必须失败。另将第 55 页改为纯白，也必须定位到该页。
- 在 Microsoft PowerPoint 上用 `-FixturePattern 'patterns*.pptx'` 复核实际线宽、相位、透明度和缺省值。WPS 与 Impress 的结果单列，画布与 PDF 仍按近似纹理标识。

#### 两版 Impress 背景打印对照

用 [impress_versions.py](impress_versions.py) 将同一批源文件和另存件交给两个独立配置的命令行打印进程。输入目录使用当前工作区的 Office 测试产物。每份 PDF 核对生成应用、版本、输入与输出摘要，分别比较采样点、整页像素、文字和字形位置。图案还核对线段、组透明度和局部图块。报告在 `backgrounds.json` 中只保存一份完全相同的读数。

```powershell
python -B tests/office/impress_versions.py $out $pair --programs $firstSoffice $secondSoffice
python -B tests/office/impress_versions.py $out $pair --verify
```

Windows 26.8.3.1 与 26.2.7.3 对 12 对文件的取样偏差相同。四份图案打印件的 58 页局部图块和几何记录相同，前 54 页都只画出 42 种图案。第 3 页组透明度均为 50%，第 55、56 页只有蓝底，未绘制图案线段，第 58 页重复母版横线。MuPDF 对部分命令行打印件报告结构树异常，此处仅核对页面显示。

`detail` 记录原件的图表刻度、网格线、红底图块起点和 72 dpi 下不同像素的数量与包围框。两版命令行打印与连续 UNO 导出得到相同的四组差异。

|位置|26.8.3.1 与 26.2.7.3 的实测差异（坐标单位为磅）|不同像素|
|---|---|---:|
|`schemes` 第 1 页|纵轴 0 的基线都在 488.30，刻度 6 分别在 326.00、331.79。网格线同步移动，变化限制在图表区域 (72, 284) 至 (648, 462)。|8,129|
|`formats` 第 4 页|页内首块红底原点从 (0, 0) 变为 (0.37, 0.37)，下一列从 119.99 变为 121.12。|45,392|
|`formats` 第 5 页|同样的原点偏移，下一列从 72.00 变为 73.11，下一行从 54.00 变为 55.11。|98,510|
|`formats` 第 6 页|仅一个超出页面的红底图块。偏移影响上边和左边，变化像素数为 720 + 540 − 1。|1,259|

Windows 连续开档检查对两个版本各用一个独立进程运行 `--phase impress`。每版 57 次开档，导出、关档、进程退出及四项破坏性对照均通过。26.2.7.3 还对 `formats-edited.pptx` 连续完成 12 次开档、导出和关闭。隐藏加载仍会安排编辑窗口布局，26.2.7.3 的导出和放映崩溃转储均出现相同的布局调度栈。单独隐藏侧栏仍会断连。现在通过 `Frame.LayoutManager.setVisible(False)` 隐藏编辑界面，保留文档读取、事件处理、真实放映窗口和正常关档检查。

### 渐变背景

用 `python crates/export/tests/fixtures/generate_backgrounds.py` 从空白 python-pptx 包生成六页样本。用 `cargo test --locked -p syntra-export --test external_features gradient_backgrounds` 检查无效位置、颜色和过小平铺区域。色标位置保留千分之一百分点，角度保留六万分之一度，重复位置按原顺序形成颜色突变。线性方向按[缩放角度规则](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-docx/4e65100f-741e-4176-b413-b9311f91a523)区分等比方向和按页宽高缩放的方向。路径背景分别检查[路径类型](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.pathgradientfill?view=openxml-2.10.0)与[焦点区域](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-docx/34993b50-a9ea-4cc3-8588-733226a0734d)。

|页|声明位置|检查内容|
|---|---|---|
|1|母版|四个色标，30% 处从绿突变为蓝，末端黄色不透明度 60%|
|2|第 2 个版式|圆形路径，距离中心 300 像素处为绿色|
|3|页面覆盖第 2 个版式|矩形路径，焦点在 (240, 360)，检查打印交界处白缝|
|4|页面|沿形状轮廓渐变，左边界扩至页外一倍页宽|
|5|页面|未缩放的 45° 方向，与第 1 页在 (406, 72) 分别取样|
|6|页面|横纵各平铺两次，检查右侧镜像和下排颜色|

在 Chromium 和 Firefox 运行 `PPTX page identity keeps gradients`。写入备注并刷新后，采集缩略图和实际 PDF 的 22 个 RGB 样点，每通道误差上限为 12。将下载件作为新文档上传，逐层比较母版、版式和幻灯片声明。独立读取器按关系查找来源，用 8 个 XML 反例检查参数。浏览器汇总重读下载件、PDF 和采样数据，另测篡改色标、移动焦点、替换画布像素和覆盖 PDF 背景。

Impress 分别导出原件和编辑件，要求两份 PDF 对应采样值完全相同。与预期颜色的差异单列在 `browser-comparison.json` 的 `gradients.impress_differences`。用 `./e2e/tests/check-office-native.ps1 -Folder $office -FixturePattern 'gradients*.pptx'` 在安装 Microsoft PowerPoint 的隔离桌面逐页导出 960 × 720 PNG 并复核同一批样点。

Windows 上 LibreOffice 26.8.3.1 另存 PDF 后，原件与编辑件的 22 个样点逐点一致。与画布的预期对照，第 1 页的末端黄色缺少透明度，缩放后的突变位置也不同。第 3 页右侧色带偏移，第 4 页红色中心仍在页中，第 6 页未出现镜像重复。四页共 9 个点超出容差。保留这组差异供 PowerPoint 实机对照。

### 页面与节

`pages-standard.pptx` 和 `pages-portrait.pptx` 使用同一组手写部件，分别构造横版 960 × 720 和竖版 720 × 960。展示顺序为 Alpha、Beta，部件编号为 2、1，页 ID 为 913、280。没有进入主列表的第三张幻灯片不应增加页数。参照 Microsoft 的[页面标识符范围](https://learn.microsoft.com/en-us/openspecs/office_protocols/ms-pwvrsc/36eb199c-6f85-4d17-bdbf-8c6de2376fb1)和[占位符匹配规则](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/3ec954b2-37a6-41da-8973-04a592c91fb2)核对模型。

按 Microsoft 的[分节示例](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-pptx/5bd8a237-8753-4d05-b757-c5e84e5d1ba6)和[节内页号列表](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-pptx/7bde1772-1da3-4311-b7f1-dcf5f7fe96c4)检查 `p14:sectionLst`。每节保存独立标识、名称和页数，页面顺序只保存在主演示文稿中。导入时逐个比对页号，重号、漏页、错序、重复节标识和错误命名空间都要报告到 `ppt/presentation.xml` 的 `sectionLst`。导出时按当前页序和分节页数生成节内列表。

|阶段|Main|Q&A|Details|
|---|---|---|---|
|原件及直接导出|913|空|280|
|移动、复制和重命名后|空|空|280、副本新编号、913|

跨节移动后，页面归入目标节，复制沿用原页所在节，删除最后一页保留空节，追加新页使用末节。已有节标识保持不变。编辑件将末节改名为 `Details & "Q2"`。六项分节反例分别篡改页面归属、节标识、空节名称、改名结果、成员完整性和扩展 URI。用 `cargo test --locked -p syntra-export --test external_features pptx_sections` 复核异常输入和空节往返。

竖版另含名为 Alternate 的母版。它的两个版式同名同形，ID 分别为 2147483665 和 2147483666。第二个版式隐藏母版图形，始终没有页面引用。主母版标题横坐标从 70 改为 90，Alternate 仍为 125，Beta 和 Copy 的显式横坐标为 110。验证两种版式的反向链接、未引用版式、不同主题的 accent2 以及相同外观下的精确引用。

- 对 `render-audit.pptx` 修改讲者备注并重载，比较第一页全部对象。将 `render-audit-edited.pptx` 上传为新文档，逐段对照四页共 11 个普通文本框的列表、段落和字符声明，检查备注。Chromium 和 Firefox 的 `browser-local-text.json` 各自记录四页文本框数量和第一页四个文本框的默认样式及九级声明。第一页 40 组声明均使用微软雅黑和 `#16324F`。字号依次为 30、21、22.5 和 21 磅，第一、四项为粗体，第三项居中，第四项右对齐。
- `local_text_cases.py` 沿幻灯片顺序读取原件和导出件，比较每级的字号、字体、色值、粗体、斜体、对齐、段落级别、行距和字符内容。七个反例分别修改默认粗体、第九级字号、第三级对齐、段落级别、段落默认粗体、字符粗体和备注。Rust 另测组合内的第九级文字、首尾空段落、关闭粗体及手动加下划线，连续导出和重开两次。
- Impress 对原件和编辑件各导出四页 PDF，比较第一页的四个 UNO 文本框和 12 个 PDF 文字片段，复核修改后的备注。Windows 上曾在 PDF 写出后关闭原件时发生进程崩溃。导出后等待事件队列空闲再关闭。用同一套样本和独立用户配置复测，三轮各 37 次开档。运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'render-audit*.pptx'` 在 PowerPoint 复核第一页的四个文本框和备注。
- 在竖版的 Edit master → Master text style 中，将标题第一级从 30 磅调到 42 磅，把颜色从 `accent1` 改为 `#1E7145`。Alpha 随之变绿，字号仍取版式的 36 磅。Beta 和 Copy 显式指定 24 磅、`#A02050` 和非粗体。再把正文第二级从 17 磅改成 21 磅，复制 Beta 并把副本切到 Alternate。重开后 Beta 的 Detail 应为 21 磅，Copy 的 Detail 应为 17 磅。两者都继承母版的斜体和右对齐，以及版式的粗体。
- Rust 另测清除第九级后恢复默认样式、非法级别与字号不改变文档，以及文本框层级键经过 JSON 快照后仍可读。用 python-pptx 追踪各页到所属母版的关系，并读取分层 XML。六个额外反例分别改变母版文字颜色、主题字体标记、显式非粗体、段落级别、版式字号，或在页面补写与继承结果相同的粗体。最后一种情况下，渲染仍会一致，后续修改母版时才会出现差异。Impress 通过 UNO 读取字符属性，再用 PDF 核对字号、色值、对齐和边界。
- 竖版主母版有一条蓝色矩形，左边界从 40 移到 80。Beta 的版式在 120 处叠加橙色矩形。Copy 切换版式后只保留 Alternate 在 360 处的紫色矩形。它们的纵坐标为 620，尺寸为 160 × 40。Impress 的 PDF 和 PowerPoint 的 PNG 在纵坐标 640 处检查五个点，分别覆盖移动前的位置、主母版、两层重叠、版式延伸和替代母版。页面自身只能包含文字占位符。独立负对照会改动母版位置、版式填色或未使用版式的可见性。
- Beta 版式还有两层嵌套组合。外层放大两倍并水平翻转，内层旋转 90°。局部点 `(x,y)` 映射到页面 `(400 + 2y, 730 + 2x)`。用 Edit master → Template drawing 选择 `Layout Group 2 / Group 1 / Shape 1`，将局部横坐标从 10 改到 30。绿色图形中心应从 (440,770) 移到 (440,810)，紫色图形中心保持在 (505,825)。撤销和重做逐字段对照版式，换用另一个母版的 Copy 不应残留组合。重开核对两层坐标系和两个子对象的顺序及边界。分别破坏子对象位置、内层旋转和外层子坐标系尺寸，三种错误都必须检出。
- 浏览器另测隐藏与恢复模板图形，再把 Beta 版式图形移至 180。该测试从原件开始，将外层组左边界从 320 移至 330，内层旋转到 180° 并垂直翻转。两个图形的中心应为 (460,760) 和 (520,825)。汇总脚本重新读取两种浏览器的 `master-backgrounds.pdf` 附件，对照页面大小、绘制顺序、对象数量、边界、填色和重叠区像素。
- 运行 `cargo test --locked -p syntra-export --test external_features pptx_`。验证模板图表与图片的关系只属于模板，复制页不会创建重复资源。把母版标题移到和显式覆盖相同的位置，导出重开，再移动一次。仅继承者应该跟随。重复标识、无效关系、版式指向其他母版都应失败。
- 运行 `cargo test --locked -p syntra-export --test external_features pptx_pages`，检查顺序、非标准文件名、冲突 ID、错误目标和复制动画后的对象引用。复制 Beta 并换序后，副本与原页拥有不同页面 ID，各自保留两段讲者备注。备注不应出现缩略图或页码字段。
- 上述生成命令同时产生原件、直接导出件和换序复制后改标题的导出件。python-pptx 核对导出件的页序、几何、字体、颜色、布局关联、备注正文和反向关系。横版有 17 个负对照，竖版有 41 个。导出保留母版、版式的标识与归属，未设位置的文字占位符沿版式和母版继承几何。纯色、双色线性渐变、拉伸图片和无填充保留背景归属。独立检查允许页面显式颜色与母版相同，但不允许把继承值复制到页面。文字按母版的标题、正文或其他样式，母版占位符，版式占位符，文本框列表样式，段落和字符逐层解析。每层的默认段落样式先于该层的具体级别生效。导出时保留各层声明和显式关闭的属性。
- `impress-pages.json` 记录 LibreOffice 打开的六份文件中的文字、字体、位置和讲者备注。无标签 PDF 单独核对十四页的尺寸、可见文字、颜色、位置及背景，允许字体替换引起的定位偏差。此步骤不验证 PDF 辅助功能标签。`page-evidence.json` 将实际检查与清单关联，拒绝混用来源、脚本、页面或 PDF 摘要不符的结果。保持 PDF 不变，再分别篡改页数、页序、备注、字号、位置和文字颜色，六项都必须被检出。
- 在上面的 Python 环境中运行 `./scripts/test-e2e.ps1 -Release -Grep 'PPTX page identity'`。Chromium 与 Firefox 分别上传横版和竖版原件，先导出一次，再换序、复制、改节名和标题并重新导出。竖版先让 Alpha 切到第二个母版再切回，逐字段对照原页，再将 Copy 切到第二个母版的第一个版式。分别执行 17 和 41 个独立负对照，将编辑件作为新文档重新导入，核对页面尺寸、ID、分节、标题、占位符和备注。每个用例的 Playwright 附件含三个文件和带浏览器版本的 `browser-pages.json`。跨端对照以原件摘要为准。复制的页面 ID 各自独立分配，`browser-comparison.json` 的 `sections` 按页序对照 Rust 和两种浏览器导出的节标识、节名与成员。其中的 `masters` 会重新读取下载件，逐页对照母版、版式 ID、主题色、文字各层声明、非占位图形归属和可见性以及占位符边界。篡改空节名称、成员列表、未使用版式的标识或母版位置后，即使同步更新浏览器报告中的文件摘要也必须被检出。
- 打开属性面板的 Edit master，检查修改主母版的颜色和占位符边界会影响跟随它的页面。输入非法颜色时应有提示。使用 Use inherited background 清除页面覆盖。竖版编辑件的三页须按下表显示。Impress 通过 UNO 读取位置并在 PDF 左上角取色。单独的竖版浏览器测试把母版改为 `#2874B2`，对比画布、缩略图和服务端 PDF。按 8 位通道还原 PDF 矢量填色需精确一致，光栅化后的每个通道最多允许相差 1。

|竖版编辑件|背景来源|颜色|标题横坐标（像素）|
|---|---|---|---|
|Beta|主母版的第二个版式|`#E0EFFA`|110|
|Copy|页面覆盖 Alternate 的第一个版式|`#FDF0CE`|110|
|Alpha|主母版|`#DAF3DA`|90|

- 在独占的 Microsoft PowerPoint 桌面执行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'pages-*.pptx'`。核对[背景继承状态](https://learn.microsoft.com/en-us/office/vba/api/powerpoint.slide.followmasterbackground)，从[母版](https://learn.microsoft.com/en-us/office/vba/api/powerpoint.master.background)、[版式](https://learn.microsoft.com/en-us/office/vba/api/powerpoint.customlayout.background)或[页面](https://learn.microsoft.com/en-us/office/vba/api/powerpoint.slide.background)读取填色，对照导出的 PNG。六份文件按[设计序号](https://learn.microsoft.com/en-us/office/vba/api/powerpoint.design.index)、[自定义版式序号](https://learn.microsoft.com/en-us/office/vba/api/powerpoint.customlayout.index)检查每页归属，核对每个母版下的版式数量。逐节核对标识、名称、页数、[首页位置](https://learn.microsoft.com/en-us/office/vba/api/powerpoint.sectionproperties.firstslide)和每页的[分节索引](https://learn.microsoft.com/en-us/office/vba/api/powerpoint.slide.sectionindex)，空节的首页位置须为 −1。实机结果单独验收。

### PPTX 组合坐标和图片裁剪

`nested-geometry.pptx` 使用非零子坐标原点、两级旋转、横向和纵向镜像。外层的两个缩放倍数为 2 和 3。参照 Microsoft 对[组合坐标框和转角单位的说明](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oe376/9ce071a0-4053-4714-9025-1951253cab2a)，图形坐标保存在直接父组内。样本中两层合成后的坐标为 `(610 − 6x, 460 − 4y)`，移动外层后横坐标加 60，外部遮挡层不动。

- `cargo test --locked -p syntra-export --test pptx_render_fidelity` 检查 JSON 和 PPTX 重开后的子坐标、四角、裁剪和镜像，以及文字、单元格、边框、图表颜色的不透明度。另查非法组合框、越界或重叠的合并区域、丢失的续格标记和续格中的意外正文。
- 独立读取器按叶节点到根节点的顺序计算五个对象的四角，核对 4×4 表格的 11 个内容格及所有续格。16 个负对照包括交换内外层变换、删除或修改不透明度、丢失跨行跨列标记。Impress 对原件、直接导出件和移动后导出件生成无标签 PDF，检查四个矩形的矢量顶点、有效不透明度、四个表格标签的文字框和每页 38 个像素位置。裁剪后的图片只应显示绿色和蓝色。
- 紫色遮挡层的 [DrawingML 不透明度](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.alpha?view=openxml-3.0.1) 为 50000。移动后，坐标 `(583,380)` 处的底色从白色变为红色，混合色从 `#B898D0` 变为约 `#A83173`。PDF 的透明度既可能来自路径填充，也可能来自父组。两种形式都要检查最终像素和各层相乘后的不透明度。
- `-Grep 'PPTX nested geometry'` 在两种浏览器中截取实际画布，将缩略图图源按原始尺寸显示后另行截图。通过文档保存接口移动父组，再重开编辑器，分别对照两套截图和服务端 PDF。该用例需要给 `test-e2e.ps1` 传入可执行的 `-PdfBrowser`。
- 在独占的 Microsoft PowerPoint 桌面执行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'nested-geometry*.pptx'`。脚本检查三份文件的组合层级、遮挡层透明度、表格尺寸和标签，调用 [Slide.Export](https://learn.microsoft.com/en-us/office/vba/api/powerpoint.slide.export) 输出 960 × 720 的 PNG 并核对 38 个采样点。保留 PNG 供人工复核。

### PPTX 整行续格差异

`merged-bands.pptx` 保留完整的 3×3 网格。A1:B2、C1:C2 和 A3:B3 分别合并，第二行和第二列全部为续格。原件与直接保存件的列宽为 160、260、180，行高为 50、70、60。编辑件将列宽改为 160、200、240，行高改为 50、40、90。三者均应在 (120, 480) 处占据 600×180 像素，保留 Merged、Tall、Wide、End 四处文字。

Chromium 和 Firefox 的 `PPTX fully merged row` 测试重新导入两份下载件。验收时重读 PPTX、画布、缩略图与 PDF，逐图检查 38 个采样点，并核对 PDF 文字位置。编辑后两条可见分界线应从 x=540、y=600 移至 x=480、y=570。即使同时更新摘要，用旧缩略图替代编辑结果也必须失败。

Impress 测试从原件生成三份单独拆分合并区域的对照，始终保留 A1:B2。下表为 Windows 上 LibreOffice Impress 26.8.3.1 的实测结果。

|样本|表格模型与 PDF|
|---|---|
|原件、直接保存件、编辑件、只拆开 A3:B3|仅余两行，表格在页角缩至 1×1 毫米，PDF 缺少 Wide 和 End|
|只拆开 C1:C2|位置和四处文字正确，前两列合为 420 像素的一列|
|同时拆开 C1:C2 和 A3:B3|保留三行三列、原位置和四处文字|

查看 `page-evidence.json` 的 `bands` 和 `browser-comparison.json` 的 `decks.merged-bands.impress`。只有全部样本符合预期才记为 `matched`。上述丢行和折叠列分别记为 `lost-row`、`collapsed-column`，汇总为 `diverged`。出现其他偏差或原件与直接保存件不一致时验收失败。带独立行列标签的 4×4 样本单独验收。

在独占的 Microsoft PowerPoint 桌面运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'merged-bands*.pptx'`。核对三份文件的行高、列宽、四个内容格和左上角坐标，再检查 PowerPoint 导出的 960×720 PNG。`test_office_fixture.ps1` 中的模拟对象仅用于检查断言。

### PPTX 图片透明度与文本溢出

`paint-limits.pptx` 在四个位置引用同一张 PNG。四条色带的原始 alpha 分别为 255、128、64、0。按 [DrawingML 固定透明度倍率](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.alphamodulationfixed?view=openxml-3.0.1) 逐步相乘，每一步将结果限制到 0 至 1。第一张图保留原样，第二张乘 50%，第三张乘 0，第四张先乘 200% 再乘 50%。最后两步不能直接相消。前四个文本框成对比较横向、纵向的裁剪与溢出。底部另外四个文本框检查垂直省略号。

- 在 `cargo test --locked -p syntra-export --test pptx_render_fidelity` 中核对重复图片和跨页背景只写一份媒体文件。修改第二张图片的不透明度到 25%，放开左侧横向裁剪，开启右侧纵向裁剪。原始 PNG 和文字必须保持不变。超出 16 步的透明度变换要有警告。导出前把底部前三个文本框加高至 136 px。用 python-pptx 核对 `vertOverflow="ellipsis"`、换行方式、原文、段距、行高和高度。将省略模式改成裁剪或删掉被隐藏的词，都必须被检出。
- 在 `test-e2e.ps1` 使用 `-Grep 'PPTX picture alpha'` 并传入 `-PdfBrowser`。对照两种浏览器的画布、缩略图及服务端 PDF。每张画面检查 16 个图像位置、8 个裁剪区域和 12 项省略号相关结果。透明图叠白底时每个 RGB 通道容差为 4。文字比较框内外的着色像素，PDF 可搜索的文本可能处于裁剪区域之外。
- 底部第一框有两个 48 px 高的段落，只能放下一行。第二框高 80 px，第二段另有 8 px 段前空白和 40 px 行高，不允许露出半行。第三框在 176 px 宽的区域内自动换行。检查前三框中 FIRST 右侧的一行三个墨点和下方空白。第四框精确容纳 FIRST，不得出现省略号。加高后前三框必须显示 LOWER，四框都没有省略号。汇总重新读取截图和 PDF。将编辑前后的画布或缩略图连同采样记录和摘要互换，或在 PDF 上遮去省略号或恢复后的 LOWER 再更新摘要，都必须检出。
- 画布、缩略图和打印共用 `crates/print/src/slide_text.rs`。混合行高、段距或左对齐的从右到左段落由浏览器逐段测量，后续段落使用剩余高度。其余情况可直接按有效高度计算行数。混排按组预留自然高度，每组最多 24 个直接子项。用容器实际高度和剩余高度中较小的一项除以行高，向下取整。首行也无法容纳时不画字。
- 用 `-Grep 'PPTX mixed paragraph overflow'` 加 `-PdfBrowser` 验证长混排。第一框含 265 段，行高交替为 24 和 32 px，第一段占三行。第二框首段含 515 行和 514 个手动换行。两个框都在完整行之后多留 12 px，末行应分别为 `Item 258…` 和 `Line 513…`。第三和第四框都左对齐，用相同的拉丁字母、希伯来文和数字分别检查从左到右和从右到左的段落。第五框同为从右到左，三行只够显示两行。下方五个对照框恰好能放下含字面省略号的一行。
- DrawingML 的[段落方向](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.textparagraphpropertiestype.righttoleft?view=openxml-3.0.1)与对齐分别继承。用 `pptx_paragraph_direction_inherits_without_overwriting_an_explicit_ltr` 检查居中段落中缺省、显式关闭与修改母版后重开三种情况。在竖版页面测试中切换母版方向，再恢复继承。左对齐的从右到左段落只在最后一条完整可见行左侧给省略号留位。修复前 Chromium 把省略号放到框外，Firefox 则丢失了数字 42。
- `verify_text_edges.py` 用 python-pptx 核对原文、方向、对齐、行距、段数、换行和文本框几何，再用 PyMuPDF 比较原尺寸缩略图和服务端 PDF 的着色像素。每个末行和同一画面中下移 64 px 的对照行必须逐像素一致，下面不得露出半行。另查行首墨点高度和第五框上一行的位置。首轮报告的 `browser-overflow.json` 绑定浏览器版本、脚本和三个附件摘要，汇总时重读实际附件。改写包内方向，或用从左到右的图像替换第四框及其参照并更新记录，两项均须检出。
- Windows 上的 PowerPoint 自动化接口实际指向 WPS 12.0，实机脚本拒绝该提供方。另用 WPS 只读导出 1920 × 1080 图像，10 个对象齐全，第二框含 515 行及末段 footer，五组末行与参照的像素差均为零。第四、第五框的实际行和字面参照都在左侧先画数字 42，随后画省略号，未通过独立方向检查。不得据此判定 Microsoft PowerPoint 的表现。
- 在独占的 PowerPoint 测试机上，把首轮附件 `overflow.pptx` 放在单独的目录 `$out`，运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern overflow.pptx`。脚本检查原文、打开后的隐藏行及 1920 × 1080 导图，按同一组基准核对五个框。在 JSONL 中核对文件和图像摘要，保留差异原图。
- 在 Windows 用修复前的导出件做负对照，7,284 和 12,324 px 高的文本框均少了 4 EMU，后者在 PDF 上缺失第 513 行。再分别替换隐藏的第 515 行、在空白带增加墨点、遮住 PDF 末行的省略号，三项都必须被检出。页面大小限制与对象大小分开计算。单个打印对象每边不超过 100,000 px，面积不超过 100,000,000 平方像素，超过预算时报错。
- Windows 上 LibreOffice Impress 26.8.3.1 打开原件和直接导出件时，底部前三框均未显示省略号（`missing-ellipsis-1` 至 `missing-ellipsis-3`），左侧横向文字越界，第四张图片与只应用最后一步倍率的结果一致。编辑件已经放开横向裁剪，加高后三框均显示 LOWER，第四张图仍有差异。查看 `page-evidence.json` 的 `paint` 及 `browser-comparison.json` 的 `decks.paint-limits.impress`。这些差异只单列记录于 Impress，浏览器和服务端 PDF 必须符合独立预期。
- 在独占的 Microsoft PowerPoint 桌面执行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'paint-limits*.pptx'`，核对十二个对象、未截断的原始文字和三份文件的实际渲染。

### PPTX 视频海报、组合文字和图表镜像

`media-turns.pptx` 使用可独立解码的 160 × 96 无声 MP4。测试用 `ffmpeg` 的 `testsrc2` 生成四帧图案，固定输入保存在 `crates/export/tests/fixtures/motion.mp4`。按 [Microsoft 的媒体示例](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-pptx/fb4772f4-518e-467c-99ea-4ac95feedb04) 检查两种视频引用，另行解析海报图片关系。图表的旋转、镜像来自 [p:xfrm](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.transform?view=openxml-3.0.1)。

- 对原件、直接导出件和编辑件，检查两种引用落到同一媒体部件，核对视频与海报字节、裁剪、透明度、图表系列、分类、数值及标题。编辑件将视频、外层组合和上方图表改为纵向镜像，把下方标题改成 Updated。十个负对照分别改坏关系、参数或内容。
- 视频先裁掉左侧红带，再镜像并旋转 90°。画布、缩略图和服务器 PDF 均须从上到下显示黄蓝绿，编辑后为绿蓝黄。核对两层组合中 F、L 的位置与笔画朝向，用下方图表对照上方图表的四个象限，并检查上方标题 F 的方向。编辑器只显示静态海报或占位符。
- Windows 上 Impress 26.8.3.1 的三份 PDF 都用 Screen 批注嵌入了原始 MP4。用 PyMuPDF 关闭批注渲染后，页面上的图片仍与实际热区对齐，呈现未裁剪、不透明的红绿蓝黄四条竖带。以 PDF 左下角为原点，预期热区为 [111,313.5,219,493.5] 磅，原件和直接导出件约为 [219,385.5,399,493.5]，编辑件约为 [111,205.5,291,313.5]。三个结果均记为 `diverged`。原件和直接导出件的 L 旋转了 180°，编辑件中 F 的方向有差异。上方图表与镜像预期不符。复核 `page-evidence.json` 的 `media` 和 `browser-comparison.json` 的 `decks.media-turns.video`。
- 在独占的 Microsoft PowerPoint 桌面执行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'media-turns*.pptx'`，核对视频、组合、可编辑图表及导出的 PNG。另行进入放映，检查点击播放、画面方向和结束状态。静态截图和独立解码均不计入放映通过数。

### PPTX 图表数据标签

`label-positions.pptx` 为单页簇状柱图，包含两组正负值。直接保存到 `label-positions-saved.pptx`。将图表改为横条、反转数值轴并把图表默认标签从外侧末端改为内侧末端，得到 `label-positions-edited.pptx`。

- 第一组的值按固定百分比格式显示，两个负值必须带括号且为红色。第二组默认居中并关联来源单元格的百分比格式，三个点分别使用内侧末端及独立的三位小数格式、靠近基线并显示分类与分隔符、隐藏。核对八个点的七个标签，不能因隐藏标签而移动索引。
- `chart_labels_inherit_per_attribute_and_refresh_linked_formats` 修改 C2 的格式，检查重算及重开后只有关联标签变成三位小数。`label_positions_follow_points_and_pie_angles` 检查折线、面积、散点、饼图及圆环的定位、百分比和单点隐藏。`label_cases.py` 通过标准图表部件、python-pptx、openpyxl、SVG 和 PDF 检查标签、来源与柱体几何。12 项负对照覆盖正负数格式、位置、方向、链接、单点覆盖、隐藏、分隔符和缓存。
- LibreOffice Impress 的 `pages` 检查读取三个文稿的逐点位置和显示开关，另存 PDF 核对文字。Windows 的 Impress 26.8.3.1 直接打开手写原件时额外显示分类和系列名，负值括号和联动小数位也有差异。原件独立记为 `diverged`。导出时写明各层显示开关、同步关联格式码，并为负数写入单点显示开关。两份导出件必须逐项匹配，详见 `page-evidence.json` 的 `labels`。
- PowerPoint 原生检查使用小数点为英文句点的测试环境。运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'label-positions-*.pptx'`，核对两个导出件的轴方向、七个标签的位置和文字，以及隐藏点。

### PPTX 嵌入图表工作簿

`media-turns.pptx` 的两张图表原来使用字面量。直接导出件和编辑件各有两份独立的 XLSX。按 [Microsoft 图表数据关系](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oe376/d87be363-04a9-48a0-a574-80daadcecdac) 和 [数值引用](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.charts.numberreference?view=openxml-3.0.1) 检查每张图表的内部包关系、引用和缓存。

1. 运行 `cargo test --locked -p syntra-export --test pptx_render_fidelity`。覆盖柱形、折线、面积、饼图、圆环、散点六种图表，以及横向引用、含单引号的表名和缺失缓存。散点图检查负数和小数横坐标。外部链接、损坏的工作簿或不可读取的区域应给出部件级警告并使用可用缓存。
2. 独立读取器用 python-pptx 读取图表，用 openpyxl 读取其关系实际指向的表格。对照系列名 `Data!$B$1`、分类 `Data!$A$2:$A$3`、数值 `Data!$B$2:$B$3`。六个额外负对照分别改动工作簿内容、三处引用、关系目标和关系类型。
3. 运行下方的浏览器验收。测试只修改编辑件内的第一份工作簿，保存为 `worksheet-edited.pptx`，逐部件确认图表缓存等其余内容未动。上传后应提示工作表与缓存不一致。下载 `chart-refreshed.pptx`，第一张图的系列为 Net & tax，East 和 West 分别为 3.5 和 −18，第二张图仍为 Sales，A 和 B 分别为 1 和 6。核对新工作簿和刷新后的图表缓存。
4. 在 LibreOffice 的 `pages` 检查中，Impress 读取原件、直接导出件和编辑件共六个图表对象。Calc 另行打开两个导出件中的四份工作簿，核对 `Data!A1:B3`。在 `browser-comparison.json` 的 `decks.media-turns.charts` 中复核系列、分类、数值和工作簿摘要。

只有没有内嵌工作簿的图表才需要生成 Data 值表。对能读入的 XLSX，Slides 按 Calc 模型保留表格和来源绑定，导出前重新计算。图表中的系列样式和字面量仍可直接编辑，有引用的数据通过 `SlideChart::edit_workbook` 修改。工作表名称和区域按稳定 ID 解析。导入受 XLSX 功能范围、解压、计算和点数预算约束。

[嵌入公式样本](../../crates/export/tests/fixtures/embedded-formulas.pptx) 将分类放在 Inputs 的 D5:E5 和第二张表的 H5。Inputs 的 H5 是干扰项 Wrong tab，F5 是 Skipped。D6:F6 存放原值，D8 的全局名称是 Rate。第二张表的 D9:F9 用跨表公式计算净额。

|引用|判定方法|
|---|---|
|Headline|[INDEX 引用形式](https://support.microsoft.com/en-us/excel/functions/index-function) 以 Inputs 的 B2 选择第二张表的 B8:F8 或 B9:F9。两块区域均取第一行第二列。将 B2 从 2 改成 1 后，系列名应从 Net sales 变为 Adjusted net。|
|Regions、Totals|分类取跨表并集。数值取第二张表的局部名称 Totals。[OFFSET](https://support.microsoft.com/en-us/excel/functions/offset-function) 引用全局名称 SalesOrigin 指向的 C9，右移 Inputs 的 B3 指定的列数。宽度取 C9:J9 非空数减 1，排除标题。另有同名的全局范围指向未经计算的原值。|
|SelectedRow、SelectedColumn|在 D6:F7 中，INDEX 用 B2 指定一维，另一维为零。G2、H2 分别对整行和整列求和。原始缓存故意设为 −999。B2 为 2 时应得到 53、20，为 1 时应得到 14、26。|
|WindowData|I2 对两个 INDEX 端点组成的区间求和。两个端点都通过 SourceAlias 间接引用 MatrixSource，PickAxis 指向 B2。B2 为 2 时取 E7:F7，合计 30。改成 1 后取 D6:F6，合计 14。|

1. 原件的图表缓存为 10、20、5，净额公式缓存为 99。直接保存应得到 6、14、8。修改选择区域、倍率和第二项分类后应得到 9、21、12 和 Central。运行 `cargo test --locked -p syntra-export --test xlsx_render_fidelity --test pptx_render_fidelity`。检查公式与图表共用的引用在工作表移动、改名及行列插删后是否仍指向正确的数据。另检查 G9 追加和清空、越界选择、非整数参数、二维区域误作系列名、整数溢出及超额扫描。失败的编辑不能改写原工作簿或图表。
2. [独立验证器](../../crates/export/tests/embedded_cases.py) 从图表关系取出 XLSX。python-pptx 检查图表缓存，openpyxl 分别读取公式与结果，核对两张表、十二个定义、原位置、行高、列宽和图表外的合并单元格 H12:J12。30 个反例覆盖链接、名称作用域、别名、候选区域、参数引用、双端点、动态宽度、行列选择、公式、缓存和布局。
3. LibreOffice 的 `pages` 用例读取两个版本的 Impress 图表，另用 Calc 打开提取出的工作簿。将 B2 切到另一个区域并把倍率改为 5，两份净额都应为 15、35、20。检查 G2、H2、I2 的三项合计能否在 53、20、30 和 14、26、14 之间双向切换。浏览器先下载原件的导出结果，再只改内嵌表的 B2、D8 和分类文本，保留两层旧缓存后重新上传。复核画布 SVG 的文字和柱高比例、包内变动范围以及重开后的导出结果。
4. 在独立 Microsoft Office 桌面上运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'embedded-formulas-*.pptx'`。脚本在副本上调用 PowerPoint 的“编辑数据”，修改 Excel 中的区域、倍率和 H5 分类，重算后核对行列合计、图表刷新和另存重开。将筛选条件换成 `scatter-axes-edited.pptx` 可检查第二组横坐标从 4 改成 −1 后的两组坐标及反向横轴。

### DOCX 行内图与段落锚点

`python crates/export/tests/make_writer_pictures.py` 生成 [writer-pictures.docx](../../crates/export/tests/fixtures/writer-pictures.docx)。第一页的 LeftText、行内图和 RightText 共用一个 run。第二页的浮动图以列和段落为原点，向右 144 px、向下 48 px，不环绕文字。两张 PNG 的色块左右相反，四边黑框宽度不同。裁剪后色块应各占可见区域的四分之一。

用 `cargo test --locked -p syntra-export --test writer_pictures` 检查相邻文字修改、分页和两轮读写。错误范围、无效锚点和零宽度都应返回明确错误。`DOCX.PICTURE.*` 的 11 个负对照覆盖文字顺序、分页、裁剪、参考系、偏移、尺寸、层级、环绕、图片引用、链接和编辑结果。独立读取 DOCX 的标准部件，按每张图片的关系找到文件并比对原件 SHA-256。

`./scripts/test-e2e.ps1 -Release -SkipBuild -Grep 'Writer pictures'` 检查 Chrome 和 Firefox 的图片显示框与实际裁剪偏移。修改 RightText 后保存、重开、导出、重新导入，再打印 PDF。LibreOffice 的 `boundaries` 命令会分别打开原件与编辑件，确认两个图形对象并导出 PDF。核对每页链接、位置和可见尺寸，在每张图内采样 16 个点，框外再采样 4 个点。另做链接替换、偏移、错误裁剪和 PDF 遮挡对照，结果见 `browser-comparison.json` 的 `pictures` 字段。

本机两种浏览器下载的 PDF 与 LibreOffice 输出均为两页。浮动图左上角约为 (144, 72) pt，点击区域 75 × 84 pt。行内图的左边界分别为 74.25 pt 和 79.94 pt，验收要求它处于相邻文字之间且基线对齐。此样本验证列与段落相对偏移的 `wrapNone`。

### DOCX 页面锚点与文字绕排

`python crates/export/tests/make_writer_anchors.py` 生成 [writer-anchors.docx](../../crates/export/tests/fixtures/writer-anchors.docx)。页面为 432 × 360 pt，左、上、右、下边距分别为 54、36、30、48 pt。每页先写标题，再写锚点和九行文字。前 12 页图框为 75 × 84 pt，最后 4 页为 18 × 24 pt。每页使用显式分页，确保第二段的起点与页面和版心原点不同。

| 页 | 验收条件 |
|---|---|
| 1 | 纸张居中，左上角 (178.5, 138) pt |
| 2 | 版心右下对齐，左上角 (327, 228) pt |
| 3 | 简单坐标 (96, 90) pt 覆盖备用坐标 (120, 120) pt，另存时保留两者 |
| 4 | 矩形绕排，前六行从 135 pt 开始，其余三行回到 54 pt |
| 5 至 6 | 紧密型和穿越型使用同一条斜边，前六行逐行向左移动。同步检查轮廓顶点、顺序和绕排侧 |
| 7 | 上下型绕排，首行必须位于图框下方 |
| 8 | 两个重合对象的链接都在 (120, 120) pt，前景的绿色区域覆盖背景的红色区域 |
| 9、10 | 在版心内使用 inside，奇数页在 (54, 36)，偶数页在 (327, 228) |
| 11、12 | 在版心内使用 outside，奇数页在 (327, 228)，偶数页在 (54, 36) |
| 13、14 | 在 insideMargin 内居中，奇数页在 (18, 6)，偶数页在 (408, 324) |
| 15、16 | 在 outsideMargin 内居中，奇数页在 (408, 324)，偶数页在 (18, 6) |

`cargo test --locked -p syntra-export --test writer_anchors` 检查两轮另存并拒绝无起点、重复起点、缺少简单坐标、点数超限和共线轮廓。`writer_text` 验证普通 HTML 页面保留直接子元素，仅对有页面锚点的页面生成定位容器。运行 `./scripts/test-e2e.ps1 -Release -SkipBuild -Grep 'Writer anchors'`，在两种浏览器中核对编辑、保存和重导后的实际图框与文字范围。LibreOffice 运行 `boundaries` 时分别打开原件、编辑件，并记录图形对象数与 PDF 摘要。汇总中的 `anchors` 关联 16 项 DOCX 负对照、图框、每行文字的起点以及实际层级检查。七项浮图证据破坏测试中，新增三项分别将链接移到重置页码对应的一侧、互换页边距位置，以及用白块遮住仍可提取的 Row3。

Windows 实测中，两种浏览器下载的 PDF 在第 5 和第 6 页的前六行分别从 135.00、128.43、121.28、114.14、107.00、99.86 pt 开始。LibreOffice Writer 打开原件和编辑件时均按矩形绕排，六行起点均约 135.1 pt。汇总单独记录 `rectangular_contours`，浏览器结果必须符合斜边轮廓。另将第八个分页符替换成偶数页分节，重置显示页码为 1。第 9 页必须为空，原第 9 至 16 页的图框按物理页序交换内外位置。编辑器测量纸张边界，独立 HTML 以版心为原点，PDF 逐页核对图像、链接、文字、尺寸和空白页。页边距相对定位取 [horizontalRelativePosition](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.drawing.wordprocessing.horizontalrelativepositionvalues) 及对应纵轴设置。纵向内外侧按奇数页上、偶数页下的约定验收，尚需在 Word 实测。

首次加入页边距图形时，Chrome 把第一页 75 pt 宽的链接缩为 70.16 pt，第 13 页的链接消失，第 14 页下方的链接被切到第 15 页。保留这个失败对照。正文按原页边距打印，进入页边距的图另用同一纸型、零页边距打印，作为 PDF Form XObject 合回对应页。PDF 复核同时检查链接命中区域和图像颜色，不能只检查编辑器坐标。

LibreOffice 26.8.3.1 的原件和编辑件均有六处偏差，见 `anchors.libreoffice` 下各自的 `parity_differences`。第 10、11 页左上角为 (326.99, 36)，期望 (327, 228)。第 13、14 页均为 (206.99, 109.45)，第 15、16 页均为 (218.99, 109.45)。汇总时只接受目标坐标或上面同页已记录的差异，不能把后者计入通过项。

在 Microsoft Word 测试机执行 `./e2e/tests/check-office-native.ps1 -Folder $out -WriterAnchors`。按替代文字识别对象，读取 [Shape.Anchor](https://learn.microsoft.com/en-us/office/vba/api/word.shape.anchor) 的 [wdActiveEndPageNumber](https://learn.microsoft.com/en-us/office/vba/api/word.wdinformation)。对照 [WdShapePosition](https://learn.microsoft.com/en-us/office/vba/api/word.wdshapeposition) 和相对[横轴](https://learn.microsoft.com/en-us/office/vba/api/word.wdrelativehorizontalposition)、[纵轴](https://learn.microsoft.com/en-us/office/vba/api/word.wdrelativeverticalposition)逐项核对原件和编辑件，再读 Word 导出的 PDF。模拟检查覆盖锚点错页、内外侧被改成固定边、轴参考区域替换、尺寸错误、重名和缺图。当前机器注册的是 WPS，未取得 Microsoft Word 结果。

该样本没有验证带孔轮廓、多栏布局或 Word 的结果。

#### 浮图双侧绕排与跨页

`probe_wrap.py` 覆盖横排单栏正文中的 15 份 DOCX。270 磅宽的正文使用 18 磅行距和 72 个等宽词。图宽 144 磅，左边距 60 磅，两侧各留 6 磅，每侧应容纳两个词。用同一张透明图片比较紧密型与穿越型。只有穿越型允许第 2 至 5 行在孔内各排三个词。另测斜边、下移、两图共行、短段结束后下一段继续绕排。

`turn-8` 至 `turn-15` 在锚点前放 8 至 15 行文字。正文可用高度为 284 磅，浮图高 108 磅。前 9 行后仍能放下整图，前 10 行后图和绕排行须一起移到次页。核对每页图框、实际红色像素和逐词位置，防止图片被裁断或文字被覆盖。八个负对照分别提前或推迟图片、互换两种环绕方式、遮盖孔内文字、擦除图框、平移图框和删除第二幅图。

```powershell
$target = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory
$out = Join-Path $target ("writer-wrap-" + [guid]::NewGuid())
$lo = Join-Path $env:ProgramFiles 'LibreOffice/program/soffice.com'
$env:SYNTRA_PDF_BROWSER = Join-Path $env:ProgramFiles 'Google/Chrome/Application/chrome.exe'
python -B tests/office/probe_wrap.py $out --soffice $lo --dotnet dotnet
python -B tests/office/probe_wrap.py $out --verify
./scripts/test-e2e.ps1 -Release -Grep 'Writer anchors wrap both sides'
./e2e/tests/check-office-native.ps1 -Folder $out -WriterWrap
```

30 份原件及重开件通过 SDK 和 Syntra 打印检查。LibreOffice 26.8.3.1 共记录 70 项差异，每份均有文字起点偏移和临界行少排末词的现象，`turn-10` 至 `turn-14` 的图仍在首页并进入页脚区域。最后一条命令须在安装 Word 的机器上运行，核对这三类差异。Chromium 和 Firefox 的编辑回归依次上传紧密型、双图和穿越型样本，在穿越型开头增加 `X999`，下载后重新上传并核对轮廓和 73 个词。

#### 奇偶页浮图换边

运行 `python -B tests/office/probe_binding_wrap.py <新目录> --dotnet <dotnet路径> --soffice <soffice路径>`。另用 `./scripts/test-e2e.ps1 -Grep "Writer anchors switch wrap"` 检查 Chromium 与 Firefox 中的编辑器和独立 HTML。浏览器用例对显式分页和分节检查两个视图，对自然分页检查编辑器。独立 HTML 使用连续布局，没有自然纸张边界。

[样本生成器与检查器](probe_binding_wrap.py)分别用强制分页、自然折页、奇数页分节布置八幅宽 75 磅、高 84 磅的浮图。每幅图带一个链接和九行文字。版心从 54 到 402 磅。前四幅用方形绕排，后四幅用紧密型或穿越型，右轮廓为斜边。每对图轮流使用 `bothSides` 和 `largest`。图片贴着版心边缘，只有一侧能放下文字。此样本不覆盖版心中央的双侧绕排。

|检查内容|预期|
|---|---|
|物理页序|强制与自然分页中图片依次为左右右左左右右左。分节件中第 2 页留白，第 3 页重新编号为 2，图片依次为左左左右右左左右|
|左图|图框左边在 54 磅，首行从 135 磅开始，间距 6 磅。斜边旁的前六行逐行向左移动 5 至 9 磅|
|右图|图框左边在 327 磅，前六行在 317 磅结束，间距 10 磅|
|图后|最后三行回到版心边缘。行距保持 16 磅，逐页核对图片实际像素、链接目标与范围|
|容差|Syntra 打印边缘 0.6 磅，浏览器矩形间距 0.1 磅，斜边间距 1 个 CSS 像素。Firefox 的斜边排除范围有像素取整，10 磅实测为 9.263 磅|

三份原件与三份另存件均按四组 Open XML SDK 规则检查。原件和重开件的 Syntra PDF 共 50 页，逐页坐标一致。修改链接、平移链接框、删除一页、只移动一行文字和删除该行均应被拦截。报告保留各份 PDF 摘要和逐行位置。Rust 的 `writer_anchors` 另检查图片移页后重新测量、页数不变时的循环和越界位置。

LibreOffice 26.8.3.1 在原件与另存件中均保留换边顺序，但左图的首行从约 129.1 磅开始，右图旁的文字约在 327.17 磅结束，斜边按矩形处理。两份分节件的 PDF 均缺第 2 页空白。共 48 处图旁文字偏差和 2 处缺页，记录在 `report.json` 的读者差异中。用 Word 复核这六份文件的文字间距和实际页序。

### DOCX 脚注和尾注

#### 注释中的域

[三页样本](note_fields.py)在正文、脚注和尾注中写入 18 个过期结果 `STALE`。节页码从 9 开始。尾注引用在第二页，内容在第三页。第一条脚注含拆分指令的嵌套条件和一张两列表格。运行 `Writer inline note fields`，在 Chromium 和 Firefox 中核对预览和编辑框，修改正文书签与脚注单元格，保存 `note-fields-edited.docx` 后重新导入。域结果只读，提交修改后重新计算。预览、编辑框和 PDF 按域所在的实际分页片段取页码。对当前不支持的域，导入测试要求只保留一次结果，并在诊断中指出实际的注释部件。

|检查对象|原件|修改并重开|
|---|---|---|
|正文同名序列和页码|40 / 9，41 / 11|不变|
|第一页脚注的页码、总页数、书签、序列和条件|9 / 3 / 17 / 1 / First|9 / 3 / 127 / 1 / First|
|脚注表格的 A1 与公式 `= A1 * 3`|13 和 39|24 和 72|
|第二页脚注的页码、节页数和序列|10 / 3 / 2|不变|
|第三页尾注的页码、总页数、书签和序列|11 / 3 / 17 / 1|11 / 3 / 127 / 1|

Firefox 首次定向测试在打开注释时仍显示普通表格工具。编辑区现在通过无障碍描述公开修订模式，测试在状态生效后才打开弹窗，保留对修订提示和表格操作的原有断言。

PDF 首测中第二条脚注出现在第一页，页码为 9。分页后的第一行把上标容器连同测量点一起上移，导致脚注被分配给上一页。现在只上移编号。校验器按页核对文字、位置、编号链接的目标和数值所在区域的像素。Chrome 在前页底部还可能裁出约 1 磅高的链接片段。检查片段的目标，但它不能代替下一页的完整链接。反例包括移除下一页的链接和遮住公式结果。

联合报告的 `schema.note_fields_source` 关联原件摘要与四组 SDK 校验，`citations.note_fields` 保存原件和两个下载件的 LibreOffice 回读。LibreOffice Writer 26.8.3.1 在打开时保留部分旧结果，导出 PDF 后能重算页码、总页数、书签和表格公式。它把不同部件的同名序列连在一起，第二条脚注、尾注、正文末次编号分别为 41、42、43。嵌套条件和节页数在原件中显示旧值，另存件中为空。验证器分别检查打开时的对象和打印结果，便于发现外部程序行为变化。

在安装 Microsoft Word 的隔离桌面运行 `./e2e/tests/check-office-native.ps1 -Folder $out -WriterNoteFields`。脚本按联合报告中的摘要选择三份输入，更新正文、两条脚注和尾注中的域，记录各范围的指令、结果与更新错误，再检查 Word 导出的 PDF。模拟测试覆盖四个范围和八种失败情况。Word 实际表现仍待核对。

#### 跨页注释的预览与打印

打开含页码域或页面相对浮图的注释时，浏览器用已保存版本调用 `POST /documents/{id}/note-preview?expected_version=…`。服务端复用打印时的修订处理、排版、域求值和图框避让。`fields` 按段落 ID 和段内域序返回结果，`pictures` 按段落 ID 和段内图片序号返回从 1 开始的物理页码、纸张尺寸和图框，单位为磅。预览和编辑框共享当前版本的结果。正文未保存、等待排版或请求失败时，依赖分页的域暂显 `?`。打开注释不会保存文件。

在 Chromium 和 Firefox 运行 `Writer inline note page numbers` 与 `Writer inline note ignores stale endnote`。[浏览器证据检查器](browser_inputs.py)把预览读数与实际 PDF 逐项比较。

* `note-grid-tall` 的第 04、15、32 行分别在第 1、2、3 页。协作者删除开头六段后变为 1、1、2。测试核对标记的无障碍名称、预览、编辑框、每版请求次数以及缺失版本和过期版本的拒绝响应。
* `long-endnote` 含 47 段，节页码从 9 开始。第 00、23、46 段显示 9/2、10/2、10/2。协作者删除第 01 至 18 段后，中间一处移到首页，显示 9/2。等新结果出现才放行旧响应，再进入编辑框、关闭并重看预览。检查器同时逐页核对段落顺序、域所在行、节页码、总页数和可见墨迹。反例分别删除引用链接和仅用白块盖住总页数。两份上传样本的摘要须与 SDK 实际校验的 DOCX 一致。

#### 脚注中的跨页表格

[独立样本](../../crates/export/tests/writer_pagination.py)在第一条脚注中放入 34 行数据。基本样本的 Summary 表头跨两列。另两份样本的右列表头分为 Ledger 和 Amount 两行，左列 Summary 带蓝色底纹，纵向合并这两行和最初两行数据。这五份样本的首列都纵向合并第 09、10 行和第 17、18 行。超高行组的两份样本则把第一列 34 行合为一个蓝色单元格，只有一处 Key00。全部样本第二列的第 04、28 行各有一个内表。行号从 00 开始。第 04、15、32 行包含缓存为 STALE 的页码域。第二条脚注是短注，编号每页从 5 开始。

先按纵向合并关系划分行组，普通行组整体换页。续页复用表头，最后一段表格与表后文字一起在页底排版。表头副本沿用源表头的域结果。

实测跨页的超高行组按物理行输出。纵向合并格的内容只出现一次，续格保留底色和两侧边线。原先 Chrome 独立切分合并格时，第二页最后一行 Data31 左侧的蓝色会提前结束。

|样本|Syntra 打印的各页数据行|三处页码|正文接排|
|---|---|---|---|
|`note-grid`|00–08、09–30、31–33|1、2、3|第三页上方接排九段正文，下方先排续表和 Balance，再排短注。|
|`note-grid-edited`|00–18、19–33|1、1、2|删除开头六段。第二页上方容纳 After00 至 After02，第三页接排六段。|
|`note-grid-last`|00–08、09–30、31–33|1、2、3|第一条脚注以表格结束，没有 Balance。第三页续表之后仍有第二条脚注。|
|`note-grid-cross`|00–08、09–29、30–33|1、2、3|三页都重复双行表头。九段正文在第三页。|
|`note-grid-cross-edited`|00–16、17–33|1、1、2|删除六段。前两页都有双行表头，第二页接排 After00，第三页接排八段。|
|`note-grid-tall`|00–09、10–31、32–33|1、2、3|首段与表格同页起排，第三页容纳九段正文、末两行、Balance 和短注。|
|`note-grid-tall-edited`|00–18、19–33|1、1、2|删除六段。第二页上方接排三段正文，第三页接排六段。|

[检查器](../../crates/export/tests/writer_note_grid.py)核对实际 DOCX 的引用与定义、合并与内表、分页 PDF 中每行的位置、页码、表头及可见像素。左右两列的位置和表头文字在每页单独核对。逐行取样左列底色，双行表头样本只有各页表头与第 00、01 行呈蓝色。超高行组的 34 行应全部呈蓝色。打印反例覆盖遮挡表头或第二行标题、底纹提前结束或多延伸一行、末页漏底纹或重放合并格文字、漏掉内表、页码错误、单元格错行、脚注链接丢失及多出一页。LibreOffice 回读另检出缺少末行、第二个内表错用第一个内表内容、旧页码及两处引用调换。

早期输入在 LibreOffice Writer 26.8.3.1 的七个样本中都能读到 34 行和两个内表。当前输入的两版复验见[原生接口分批复核](#writer-原生接口分批复核)。单行表头原件和编辑件的 PDF 第二页空白，第三页分别只有 13 行和 15 行完整数据，编辑件的第 15 行只有部分字形。双行表头的两份 PDF 也有空白第二页，分别完整保留 12 行和 14 行，编辑件的第 14 行只显示部分字形。超高行组的两份 PDF 分别完整保留 13 行和 15 行，编辑件的第 15 行只剩零散字形和页码。以表格结尾时，第一条脚注的 Detail 在打印前的段落列表中已消失，PDF 只完整保留 7 行数据。联合报告在 `libreoffice_inputs.operations.writer` 的 `pagination/note-grid*` 下分开保存开档时的单元格树和打印观察。

在安装 Word 的隔离桌面运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'note-grid*.docx'`。脚本从第一条脚注范围更新三个域，再导出 PDF，核对页码、行序、表头、边距及内表。Word 实机结果待复核。

#### 注释中的嵌套表格

[注释表格样本](note_tables.py)把第一条脚注和尾注的链接、行内图放进第二层表格。外表首行横向合并，第二、三行左侧纵向合并，右侧包含内表。表后还有一个独立段落。运行 `Writer inline note tables`，在 Chromium 与 Firefox 中聚焦引用，核对提示框内的两层表格、行列跨度、链接、图片替代文本和表后段落。修改正文，下载后重新上传，再次核对预览和 PDF。Rust 用例 `note_tables_keep_nested_cells_and_local_relationships` 还会连续另存两次，核对 HTML、纯文本和 DOCX，并拒绝没有起始单元格的纵向合并。

独立读取器按实际部件关系核对列宽、重复表头、合并方向、内表内容、链接目标和图片字节。外表顶边为蓝色双线，底边与右边分别显式指定 none 和 nil，内部横线为点线。纵向合并结束行单独指定粗底边。内表没有表级边框，首格右侧有棕色虚线，并显式取消对角线。每次重开检查边框所属的行和层级，以及线型、颜色、以八分之一磅计的线宽。通过删除取消设置、改变颜色、替换合并格底边线型或改变内表线宽检验核对程序。

在 Chromium 和 Firefox 的预览及编辑窗口中同时检查表头双线、内表虚线、纵向合并结束行的粗线、内部横向点线和未设边框的方向。先检查声明的 4.5 磅和 0.875 磅，再测浏览器对齐到设备像素后的宽度。表格只发送网格和格式到 Rust，嵌套表格独立计算。合并格跨表头时，另用 `writer_headers` 检查只有最后一段带底边，接缝不加横线。相邻格的共用边按 CSS 的合并规则处理。这组测试不覆盖波浪线、斜线、主题变色或相邻两格声明不同线型的优先级。

按表头和表后段落定位 PDF 中的线条。LibreOffice 用描边，Syntra 的 Chrome 打印用填充路径。逐段检查双线的两条横线各为 1.5 磅，中心相距 3 磅。改列前双线长 186 磅，改列后脚注外表为 300 磅，尾注外表为 114 磅。核对内表右侧虚线的颜色和宽度。Chrome 将 CSS 虚线取整为 1 个像素，即 0.75 磅。Syntra 打印时用透明边框占位，并按原宽度绘制外侧矢量虚线。LibreOffice 26.8.3.1 输出约 0.85 磅。检查 Syntra PDF 中的 0.875 磅线宽，用先前取整的十二份 PDF 验证检查能够拒绝错误宽度。栅格检查要求两条横线可见，虚线有连续的着色段和空隙。负对照分别遮住双线或虚线，并在 Syntra 的 PDF 上把虚线填实。

原件和十二份下载件通过四组 SDK 规则。联合报告在 `citations.note_tables` 保存 LibreOffice Writer 对十三份文件执行十五次操作的修订记录、坐标、引用两侧文字、注释段落和单元格树。两份待审件各打开两次，分别接受与拒绝。UNO 遍历注释时把表格读为空段，因此从文档表格集合读取嵌套内容，再用 DOCX 关系和 PDF 位置确认归属。

LibreOffice 26.8.3.1 读原件时把 SecondNote 绑定到 EditHere 与 After 之间，把含表格的注释绑定到 Middle 与 Tail 之间。十二份另存件均恢复正确绑定。下表每一阶段都要下载 DOCX 并打印，前四个阶段还需重新上传并核对预览。两种浏览器应得到相同的布局。

|下载件|操作和验收|
|---|---|
|`note-tables-edited.docx`|只改正文，保留原有的两层表格、合并、文字、链接和图片。|
|`note-tables-direct.docx`|改两组表头后缀为 Title、左侧合并格后缀为 West、内表链接文字为 Link 和 LastLink、表后末段后缀为 Final，第二条脚注改为 SecondMemo。检查链接范围、斜体、下划线、图像裁剪和脚注次序。|
|`note-tables-grid.docx`|在脚注外表插入穿过原有合并格的一行一列，把表头拆为三格，将中列的 Bridge 和 Lower 合并，内表新增 NestedRow。尾注删掉末行和首列。脚注外表变为四行三列，保留九个独立单元格，尾注变为两行一列。|
|`note-tables-pending.docx`|开启修订，将脚注表头 FootTitle 改为 FootTopic，把两处内表中的链接改为 FirstPage 和 LastPage，第二条脚注改为 SecondIdea。检查八条待审修订的类型、位置、作者、时间和跨部件编号。|
|`note-tables-rejected.docx`|重新上传待审件，单独拒绝删除 Memo，第二条脚注应为 SecondMemoIdea，待审七条。撤销后全部拒绝，恢复表格编辑阶段的文字和链接。|
|`note-tables-accepted.docx`|撤销全部拒绝，再全部接受。待审数清零，文字应与待审件的最终视图一致。|

脚注表格编辑后，Syntra 打印的三列表头横坐标约为 90、162、276 磅，LibreOffice 为 78、150、264 磅。两者的前两列宽度均为 72 和 114 磅。Syntra 按各层表格的列宽排版，图片和链接同排。LibreOffice 把图片折到下一行。两者都应把新增内表行放在图片下方、外表第三行的 Band 上方。

首次打印把脚注表格放在距页顶约 94 磅处，打断正文，第二条脚注单独占一页。HTML 解析器遇到表格时会提前关闭外层段落。带表格脚注的段落改用能容纳表格的容器。两种浏览器的重新导入件均打印为一页，表头距页顶约 670 磅，第二条脚注约 755 磅，正文引用两侧文字在同一行。联合验证要求检出七种 DOCX 损坏，包括横向及纵向合并、重复表头、内表列宽、第二处引用 ID、链接和表后文字。PDF 另检出额外分页、图片被遮挡和两个链接互换。

点击引用或聚焦后按 Enter、空格打开注释编辑器。可以修改普通段落、合并单元格和内表中的已有文字，保留链接与图片。取消或 Escape 放弃草稿，应用后整条注释只占一次撤销。开启修订后可编辑注释文字，表格结构命令停用。另运行 `-Grep 'Writer reviews an open note draft'`，在草稿打开时通过 API 提交协作者版本，验证编辑器拒绝覆盖远端、保留可复制的草稿，重新编辑再撤销回到协作者版本。

在单元格内选择行列操作。合并时再点击同表矩形对角的单元格，或用键盘聚焦后按 Enter。合并按行保留所有内容，拆分将内容留在左上角，其余格沿用样式。删除合并起始行或列时，仍有跨度的单元格保留原内容。测试覆盖取消删除后恢复图片、应用后撤销与重做、非法合并后草稿不变。四项 `table_edit_` 测试还检查省略列、反向选区、段落 ID 和扩张上限。单次最多新增 10,000 格。超高表格跨页仍待验证。

反例覆盖文字回退、链接格式丢失、纵向合并中断、列宽改变、内表文字丢失、合并内容丢失及复用上一阶段的 PDF。将 NestedRow 移到中列即使文字齐全也须失败。另在 Writer 读回记录中分别改动引用位置、脚注对应、内表单元格和链接文字，删除合并格第二段或内表新增行，六项都要检出。

`note_tracking_follows_relocated_references_and_merged_paragraphs` 在移动引用、合并单元格后拒绝文字修订，另检查找不到注释时拒绝整次操作。`note_revisions_use_part_local_ids_links_and_independent_decisions` 用独立构造的标准 DOCX 在脚注和尾注中复用编号，连续另存两次，核对删除内容独有的链接、样式及相邻图片。

LibreOffice 26.8.3.1 的两次审阅分别得到与 Syntra 接受件、拒绝件相同的注释树和打印坐标。逐条对照原始 XML 与 UNO 读到的修订种类、作者、文本和时间，决策后未决数应为零。尾注链接的 Last 和 Link 或 Page 可分为两个相邻片段，须检查基线、间距及两端指向的目标。另用十四个反例核对重复修订编号、篡改内容、错误作者与时间、漏读、错误决定和复用其他阶段 PDF。

执行联合验证后，可在安装 Microsoft Word 的 Windows 上运行以下命令。脚本在每个注释范围内核对修订和作者，对待审件的独立副本分别执行接受与拒绝。核对原件和两种浏览器下载件的摘要，打印 PDF，并读取引用前后的正文、编号、表格外层各单元格的行列坐标和宽度、图片层级、链接与图片是否同处一个单元格、图片尺寸和替代文本。模拟检查覆盖二十个内容及结构故障和四个审阅故障，包含格数不变的错位、末列宽度变化、链接后半段目标错误和决定后仍有未决修订。WPS 注册项不能作为 Word 实机记录。

```powershell
./e2e/tests/check-office-native.ps1 -Folder $out -WriterNoteTables
```

长脚注在表格前后拆分时，曾在两段各输出一次表格。`note_cut_renders_each_table_only_in_its_own_fragment` 分别在表前段中、表后段首、表后段中拆分，每次只有一个片段含表格。此项只验证在文字处拆分时的表格归属。

#### 脚注缩进与跨页浮图

[脚注样本](probe_note_indent.py)固定图片相对栏左边的偏移为 144 磅、相对段落顶部的偏移为 6 磅，裁剪后为 30 × 24 磅。短脚注只改变第二段的左缩进，分别为 0、36、72、42.25、−9.75 磅。文字随缩进移动，图片保持在同一位置，后面的段落照常排字。长脚注有 28 段，第 22 段分别试 36 磅和 −9.75 磅缩进，第 23 段和末段各试 72 磅。检查续页时图片和文字一起移动。分别检查段落顺序、缩进、图文同页、图框和图内四种颜色。四个负对照把图片右移 72 磅、遮挡上半部、删除图片或单独移回首页。

```powershell
$target = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory
$out = Join-Path $target ("note-indent-" + [guid]::NewGuid())
$lo = Join-Path $env:ProgramFiles 'LibreOffice/program/soffice.com'
$env:SYNTRA_PDF_BROWSER = Join-Path $env:ProgramFiles 'Google/Chrome/Application/chrome.exe'
python -B tests/office/probe_note_indent.py $out --soffice $lo --dotnet dotnet
python -B tests/office/probe_note_indent.py $out --verify
./scripts/test-e2e.ps1 -Release -Grep 'Writer inline note pictures'
./e2e/tests/check-office-native.ps1 -Folder $out -WriterNoteIndent
```

9 组共 18 份原件和重开件均通过 SDK 与 Syntra 打印检查。负缩进曾使 Chrome 将 Line01 裁成 ne01。修复后短注、续页的文字起点分别为 27.57、26.25 磅，比同页普通段落向左 9.75 磅。LibreOffice 26.8.3.1 也保持了图片的横向偏移。原件和重开件共记录 46 项差异，分别是 18 份从 1 起编、18 份图文相对高度不同、8 份长稿在第 18 段后换页，以及两份末段图片伸入底边距约 16.5 磅。Syntra 的长稿在第 21、22 或 23 段后换页。最后一条命令需要 Word 实机。

Chromium 和 Firefox 在预览和编辑窗口检查 42.25 磅和 −9.75 磅的缩进，屏幕位移取整为 56 和 −13 像素。窗口要容纳向左伸出的文字，图片始终偏移 192 像素。修改文字后导出、重开并复测。四份编辑件均通过 SDK 校验，逐份核对 XML 中的 845 和 −195 twip。

#### 脚注跨页表格中的浮图

[表格样本](probe_note_grid.py)在脚注的首段和末段之间放置 30 行单列表格。三份原件只改变图片所在的行，所在段落的缩进都是 42.25 磅。检查所有行的顺序、锚点与图片是否同页、图框和颜色，以及下一行或表后段落是否紧随图框底边。其余各行的文字间距应在 10 至 14 磅之间。按每页文字范围检查横竖线，排除脚注分隔线。五个负对照分别把下一行提前、遮住图片、把图片单独移到前一页、补画横线或补画竖线。

|样本|图片所在行|首页末行|图框左上角，单位为磅|
|---|---:|---:|---|
|early|1|20|第 1 页，185.25 × 76.88|
|border|21|20|第 2 页，185.25 × 41.70|
|tail|30|22|第 2 页，185.25 × 118.95|

在 Syntra 中，原件和重开件都分为两页，图框位置一致。去掉默认灰色网格线后，early 和 tail 的首页各多放一行，border 的图文仍一起移到第二页。用修复前的六份 PDF 复测，均能检出多余线条。LibreOffice 26.8.3.1 将三份原件均排为四页，编号从 1 开始，第二页为空，第三页只显示第 1 至 19 行，第四页只有表后段落。early 的图片伸入下一行，border 的图片底部在纸外，tail 的图片缺失。

原件和重开件都必须保留表格属性容器，且不能出现表格或单元格边框。旧导出器给无边框表格加上六条半磅实线，导致第 19 行只剩 Li 和 19，border 的图框顶边下移 10.5 磅。删除边框的对照实验和修复后的重开件都恢复了完整的 Line19，图框顶边恢复到 338.58 磅。脚本拒绝旧的三份重开件及对应的三份 PDF。原件和重开件仍各有 12 项 LibreOffice 差异，含编号、空白页、缺行和图片位置或丢失，不能据此判定 Word 的行为。

26.2.7.3 对这六份文件的打印结果仅在第三页与 26.8.3.1 不同。两版都有 Line01 至 Line20 的绘制指令。26.2.7.3 印出 20 行，26.8.3.1 的裁剪区让 Line20 完全不可见。检查器同时比较提取的行号和每个字形位置的实际墨迹。三项反例分别遮住两版各自最后一行、涂黑 26.8.3.1 中应被裁掉的文字位置。

MuPDF 读取部分文件时报告结构树缺少共同祖先。另用 Poppler 26.11.0 的 `pdftoppm -f 3 -l 3 -singlefile -gray -r 216 -x 120 -y 921 -W 100 -H 78` 核对第三页。取上下各 39 行像素，统计灰度小于 160 的像素。六对文件的 Line19 均有 592 个，Line20 在 26.2.7.3 有 613 个，26.8.3.1 为零。此对照只验证显示，未判定 PDF 结构树正确。

下列命令生成样本、复查保存的证据，并在安装了 Word 的机器上测量实际输出。将 `$other` 设为第二版 LibreOffice 26.2.7.3 的 soffice.com 路径。

```powershell
$target = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory
$out = Join-Path $target ("note-grid-" + [guid]::NewGuid())
$lo = Join-Path $env:ProgramFiles 'LibreOffice/program/soffice.com'
$env:SYNTRA_PDF_BROWSER = Join-Path $env:ProgramFiles 'Google/Chrome/Application/chrome.exe'
python -B tests/office/probe_note_grid.py $out --soffice $lo --dotnet dotnet
$secondGrid = Join-Path $target ("grid-other-" + [guid]::NewGuid())
python -B tests/office/probe_note_grid.py $out --other-reader $secondGrid --soffice $other
python -B tests/office/probe_note_grid.py $out --other-reader $secondGrid --verify
python -B tests/office/test_writer_versions.py --grid $out $secondGrid
./e2e/tests/check-office-native.ps1 -Folder $out -WriterNoteGrid
```

#### 注释中的浮动图片

[双图样本与独立检查器](note_wrap.py)把两张 30 × 24 磅的图片分别放入脚注和尾注。图片距栏起点 105 磅，左右各留 3 磅。脚注的锚点分属相邻段落，只有后图禁止重叠。尾注的锚点同段，只有前图禁止重叠。两组的第二张图都要移到第一张图下方，DOCX 中相对各自段落的原始纵向偏移仍为 0 和 6 磅。

运行 `Writer inline note drawings avoid collisions`。Chromium 和 Firefox 分别在预览、编辑框、修改首段和重新导入时检查图框位置与每条注释的 80 个词。脚注的两张图均为四周型，尾注的第二张只允许在上下方排字。协作者切换到仅左侧、仅右侧、较宽侧和无环绕时，核对每一侧是否有文字以及禁止重叠是否仍生效。

浏览器下载件和原件参与 Open XML SDK 检查。另存前后分别打印，检查 PDF 裁剪框、可见色块、逐词坐标及图片下方是否恢复整栏。反例分别把避让位移写回文件、盖住第二张图片、把单词压进四周型环绕区或放进只允许上下排字的区域。预览与打印按各自的栏宽排版，允许每行词数不同。

运行 `Writer inline note floating pictures in`，在两个浏览器中检查下列原件和编辑后重新导入的文件。编辑只把 `Intro` 改为 `Entry`，保持锚点数值和环绕属性不变。

- `note-continued.docx` 的第一页必须完整保留 60 行。两张脚注图跟随下一段移到第二页，左侧各伸入页边距 12 磅。检查四周的文字间距、图片下方的可用栏宽以及页边距内的色块。尾注两张图相对两个手动换行后的第三行定位，分别检查预览、编辑框和打印位置。
- `note-paired.docx` 的两条脚注各有 56 行。第一条的图和锚点段落一起移到第二页。第三页容纳第二条脚注，末尾空间不足的尾注另起第四页。逐页核对所有行、两个 80 词序列及三个链接的来源页、目标和可点击区域。原始 ID 和重新编号后的 ID 分开校验。

这两份和 `note-wrap.docx` 都省略了 `w:pgSz`。DOCX 首次导入就将默认 A4 纸张尺寸换算成 11906 × 16838 个二十分之一磅，与另存时一致。只在保存时取整会让 `note-paired` 第二页的两张脚注图移动 0.75 磅。未编辑的原件和重开件按页对比文字与像素，三组共 14 页均一致。

反例在重新打开的 PDF 中删除首行、只遮住伸入页边距的图像，或把尾注链接改指第一页脚注。检查器必须分别报告相应错误。

`citations-floating.docx` 在脚注与尾注中各放一张 30 × 24 磅的图片。相对栏起点、段落顶边的偏移分别为 108 × 36 磅、144 × 18 磅。两张图片都设置 `wrapNone` 和 `allowOverlap`。编辑器和打印在同一模型中计算最右和最下边界，预览和编辑窗口容纳图片，打印在注释末尾预留高度，后续段落仍按无环绕方式排字。

Chromium 和 Firefox 独立重开下载件，在预览及编辑窗口对照图片与段落边界。独立读取器从脚注和尾注各自的关系找到图片，核对原始字节、位置基准、偏移、尺寸、裁剪和层级。在两份浏览器 PDF 与两份 LibreOffice PDF 中分别检查每张图片的 16 个内部色点和 4 个裁剪框外部白点。修改横向偏移、把纵向基准改成行、用白块盖住尾注浮图或换回行内图 PDF 都应失败。

`citations.floating_readback` 记录两份下载件的摘要、LibreOffice 版本、UNO 引用两侧文字、PDF 摘要及图文坐标。26.8.3.1 和 26.2.7.3 在两份文件中都保留了图片位置和裁剪，但第一条脚注的图片底边在距纸顶 801.59 磅处，伸入下页边距约 32 磅，本轮两版的 SecondNote 文字框上沿都在 756.68 磅。Syntra 中对应位置为 750.42 和 755.21 磅。分别记录图片越过版心和第二条脚注起排差异，不能据此认定与 Word 一致。用下方 Word 检查读取注释的 `ShapeRange`、相对位置与尺寸，另需在实际 PDF 上对照跨注释留白。

`citations-offset.docx` 使用相同的图片、裁剪和编号。脚注图片距栏起点 −36 磅、距段落顶边 −30 磅，尾注图片对应为 144 和 −12 磅。第一张图片完全在段落左上方，第二张横跨段落顶边。预览和编辑窗口同时检查四边。打印在编号和注释正文之前为负向纵偏移预留空间。横向越过栏起点时，先测量段落的物理坐标，再用和正文相同的整页绘图层输出。只给 HTML 增加留白时，Chrome 把左页边距中的脚注图片整张裁掉了，首轮检查在两份 PDF 中都只找到尾注图片。

修复后两份 Syntra PDF 的脚注图片左上角均为 (36.75, 707.63) 磅，尾注为 (216, 136.50) 磅。LibreOffice 26.8.3.1 和 26.2.7.3 从两份下载件读回的对应位置为 (36, 711.58) 磅和 (216, 128.21) 磅。`citations.offset_readback` 记录两种浏览器的结果。检查按各自的段落位置和版心计算偏移，另外核对所有色点、裁剪框与跨注释的顺序。反例包括翻转横纵偏移的符号、覆盖页边距内的图片及换回正偏移的 PDF。原生脚本也按两组坐标检查 Word 的图片属性和实际导出的 PDF。尚无 Word 实机结果。

#### 表格宽度与嵌套单元格

`table-sizing.docx` 用一页 360 磅宽的正文、七张表和一个脚注检验表格宽度。原件、编辑后的下载件和重开件要分别检查 `w:tblW`、`w:tblLayout`、`w:tblGrid`。在编辑器中量表格和每一列，独立 HTML 检查宽度单位与布局方式。PDF 量 11 个右对齐文字的右边界，允许 1.1 磅误差。将 `Fixed2`、`Inner1`、`Part1` 分别左移 15 磅，三份反例都应被拒绝。

|表格|输入|预期宽度（磅）|
|---|---|---|
|Grid|只给网格 1200、2400 缇|60、120|
|Fixed|同一网格，固定总宽 4800 缇|80、160|
|Pct|同一网格，总宽 75%（pct 值 3750）|90、180|
|Outer|固定总宽 6000 缇|300|
|Inner|占外表单元格内容区的一半，先扣除左右各 5.4 磅内边距|144.6|
|Part|固定总宽 4200 缇，第一列 1200 缇，第二列未指定|60、150|
|Fit|自动布局，首选宽度 3600 缇，文字较短|180|

嵌套表格不含重复表头，外表上下内边距均为零。脚注分页时，Chrome 会省略空表头的零高度链接。打印测量专用容器增加 3 磅底边距，读取后先扣除，再计算分页。正式表格保留原来的零边距。用原件和重开件核对，文字右边界与预期最大相差 0.01 磅。

在仓库根目录运行以下命令。`$output` 指向尚未创建的目录。Word 步骤须在安装了 Microsoft Word 的机器上执行。

```powershell
python -B tests/office/probe_table_sizing.py $output --soffice $soffice --dotnet $dotnet
python -B tests/office/probe_table_sizing.py $output --verify
./e2e/tests/check-office-native.ps1 -Folder $output -WriterTableSizing
./scripts/test-e2e.ps1 -Release -Grep 'Writer table sizing'
```

LibreOffice 26.8.3.1 读取原件时把 `Part1` 的右边界放到 240.70 磅，图像与文本中都缺少 `Part2`。单独给两个单元格补充 `w:tcW` 无效。只补网格的第二列为 3000 缇后，两个右边界分别为 90.65 和 240.70 磅。Syntra 导出固定布局且绝对总宽有余量的表格时，把余量分配给未指定的列。保留原来已有的列宽。百分比、自动布局和没有余量的情况不推算绝对列宽。实测 LibreOffice 打开 Syntra 重开件时 11 个文字右边界均通过。此项只检查表宽，脚注编号和行高另测。

发布版 Chromium 与 Firefox 分别上传原件，在首段末尾添加感叹号，保存、下载并重开。两次编辑都保留了 `Lead!`。在两种浏览器里，嵌套表格的宽度分别为 144.609 和 144.6 磅。用 LibreOffice 逐一打开两份下载件，两个单元格均可见，11 个文字边界都通过。表宽样本的原件、重开件和这两份下载件，连同页面定位的 16 份文件，共 20 份通过 Open XML SDK 的 Office 2016、2019、2021 和 Microsoft 365 检查。

#### 注释浮图的页面定位

`note-paper.docx` 固定 A4 纸和四边各 72 磅的页边距。第一条脚注前 60 行在第一页，续注的两张图都相对纸张左上角定位。保存时的左上角分别为（24，36）和（24，42）磅。第一张图高 24 磅，第二张禁止重叠，打印时第二张图的顶边移到约 60.75 磅，文件内偏移不变。第二条脚注有 56 行，尾注另起一页。尾注第一张图相对栏起点和纸张顶边定位，第二张图相对纸张左边和段落起点定位。

`note-exclusion.docx` 把同样的四张图移入文字区。两张脚注图距纸左边均为 177 磅，文件中顶边为 705、711 磅，均要求四周环绕，左右间距各 3 磅。第二张图实际下移至约 729.75 磅。检查两侧都有文字，图下恢复整栏排字。两张尾注图的顶边分别约为 72 和 96.75 磅，第一张允许两侧排字，第二张采用上下环绕，整行都须留空。比较时使用裁剪后的可见图框和各词的垂直中点。

`note-restart.docx` 将脚注改为按页重新编号，起始值为 4，第一张尾注图使用四周环绕。正文末段的 PAGE 域带过期缓存 `STALE`。检查第 1 页和第 3 页的脚注引用与注释开头是否均为 IV，末段页码是否为 3。把页码替换成 1 或删掉第三页的一个 IV，都须由对应检查拒绝。对照组 `note-paper` 和 `note-exclusion` 按节编号，第三页应为 V。

用 `note-narrow-section` 和 `note-narrow-restart` 单独检验编号宽度。两个样本都含 PAGE 域和环绕图，表格采用固定布局，首选宽度为正文的 100%，单元格内段落的右缩进均为 7140 缇。两者只改变脚注重启规则。第三页按节编号时显示 V，`Tail` 与 `Middle` 同行。按页编号时显示 IV，`Tail` 移到下一行，实测下移 12 磅。把它放回第一行须触发折行错误。原件和重开件都要检查第一条注释的 60 行、第二页续注、第三页的 56 行和 PAGE 结果、第四页尾注。

分页时先在纸面上避让图片，再将可见图框投影到注释段落并重新排字。脚注增高会改变段落的起点和续页位置，每轮都要重新核对。连续两轮的相对图框一致才采用结果。检测到循环或八轮仍未稳定时返回错误。

筛选 `Writer inline note floating pictures in (paper|exclusion|restart) notes`。Chromium 和 Firefox 各自上传原件，编辑首条脚注后下载并重开。预览和编辑框的缩略图取自同一版本的打印布局。按物理纸张大小还原图框，逐一核对 PDF 的页码、尺寸、位置和裁剪后的颜色。反例包括把页面参照改成栏参照、把避让后的偏移写回 DOCX、改错尾注所在页、让两张脚注图重叠，以及破坏续注文字和链接。另在四周环绕图内、上下环绕图同一行的左侧分别插入一个词，两份损坏的 PDF 都必须被拒绝。

从仓库根目录运行以下命令。第一次运行需要 Chrome、LibreOffice 和 .NET，输出目录须尚未创建。每个 LibreOffice 输入使用独立配置目录和 120 秒限时。第二次从存档重验原件、重开件、Open XML SDK 结果、打印日志和 PDF。

```powershell
python -B tests/office/probe_note_paper.py $output --soffice $soffice --dotnet $dotnet --slow-reader all
python -B tests/office/probe_note_paper.py $output --verify --slow-reader all
```

把整个存档目录交给装有 Microsoft Word 的测试机。脚本核对五组原件和重开件的 SHA-256 与 SDK 记录，再逐份导出 PDF，检查页数、各行文字、图框、裁剪色点与绕排空白。只有 Syntra 输出需要额外验证内部链接的目标名。WPS 注册的 Word 接口会在打开文件前被拒绝。

```powershell
./e2e/tests/check-office-native.ps1 -Folder $output -WriterNotePaper
```

五组样本的原件和重开件在 Syntra 中均输出 4 页，脚注图在第 2 页，尾注图在第 4 页。按页编号只在同类引用从同页变为分居两页，或从两页移到同页时影响重排。变宽栏与预排整行的布局还需核对引用落页和高度。浮图调整后沿用上次实测的页码作为初值，重新测量每个域。显示文字或装订侧改变时继续重排，并丢弃旧的换页提示。续注的切点也须重新测得一致，才能尝试上次的后续换页位置。新高度能容纳下一段时撤销换页。

以下为统一表格宽度计算前的打印基线。

|样本|每份成功打印次数|原件耗时（秒）|重开件耗时（秒）|验证重点|
|---|---|---|---|---|
|`note-paper`|9 降至 8|7.607|6.516|无环绕的页边距浮图|
|`note-exclusion`|23 降至 18|21.040|22.709|续注切点相同，排字后重新核对图框|
|`note-restart`|32 降至 22|27.358|25.072|按页编号、PAGE 域和环绕浮图|
|`note-narrow-section`|22|26.519|24.556|V 后仍有空间容纳末词|
|`note-narrow-restart`|22|17.126|19.079|IV 后的末词换行|

对照前三组在本次域值优化前后生成的原件和重开件 PDF，六份文件共 24 页、1748 个词框。逐页比对词坐标、链接目标和热区、144 DPI 渲染像素，结果一致。

存档中的 `attempts` 记录进程次数，`passes` 统计成功打印次数。上表中的最终次数也是每份文件的上限。`elapsed_ms` 单独计量一次完整渲染，包含进程重试。`note-restart` 原件有一次重试，进程在 953 毫秒确认写出，3972 毫秒请求停止，5518 毫秒退出。其余九份没有重试。异步退出日志可能晚于替代进程。没有成功输出、异常停止后没有重试标记、缺少总耗时或重复报告总耗时，都须拒绝。对五组原件和重开件逐一在存档副本中增加一次成功打印，十次重验均因超出次数上限而失败。

统一表宽后，窄行样本显式声明 100% 表宽，另三组保留原件。五组共十份 PDF 的 40 页、2916 个词框、链接和 144 DPI 渲染像素与基线一致。每份打印次数相同，无进程重试，耗时 7.467 到 24.364 秒。

优化前并行编译下复跑时，`note-exclusion` 原件多出一次进程重试。首次打印在 1770 毫秒收到完整文件，4791 毫秒请求停止浏览器，7027 毫秒确认退出。重试在 4793 毫秒取得另一个许可。统计排版开销时需单列这次重试。

LibreOffice 26.8.3.1 对前三组均输出 3 页。原件的脚注图在第 3 页，重开件在第 2 页。尾注图都在第 3 页，第二张尾注图顶边约 91.5 磅。`note-paper` 的两张脚注图保留了 36 和 42 磅的相交位置。`note-exclusion` 的两张脚注图保留了 705 和 711 磅的相交位置，尾注图也有重叠。按图框加左右间距检查，原件有 12 个词进入预留区域，重开件有 5 个。另按第二张尾注图的全行高度检查，分别检出 45 和 46 个词。两个检查区域有重叠，不能把数量相加。

在 `note-restart` 的两份 LibreOffice PDF 中，末段都在第 2 页，PAGE 域结果为 2。重开件的两条脚注显示 I 和 II，原件在引用及注释开头未提取到预期的罗马数字。逐页核对 PDF 图像后，确认原件的 `After`、`Middle`、`Tail` 同时出现在上标与正文中。重开件把引用拆成独立的 `w:r`，三个单词不再重复。

在 LibreOffice 26.8.3.1 中，声明 100% 表宽后，两组窄行样本的原件和重开件均为 3 页，单元格已不再逐字换行。原件的末段在第三页，重开件在第二页，PAGE 结果随之从 3 变为 2。重开后按节编号显示 IV、V，按页编号却显示 I、II。

为复测旧样本，删除 `note-narrow-restart.docx` 中的 `w:tblW` 和 `w:tblLayout`，保留 6000 缇的初始网格。右缩进 7140 缇超过初始列宽。LibreOffice 逐字折行，`Closing` 和 PAGE 结果 4 都在第四页。基于这个未指定首选宽度的对照件，只修改 `word/document.xml`。列宽对照将 `w:gridCol` 从 6000 改为 9026 缇，即纸宽减左右边距。引用对照将两个 `w:footnoteReference` 和一个 `w:endnoteReference` 分别拆为单独的 `w:r`，保留原始编号和引用前后的文本。三份派生件都通过 Open XML SDK 检查。逐份用独立配置打开，检查 PDF 图像与文本。

|LibreOffice 26.8.3.1 输入|页数|末段 PAGE|单元格逐字换行|第一处引用|
|---|---|---|---|---|
|未指定首选宽度|4|4|是|After 重复|
|只改列宽|3|3|否|After 重复|
|只拆引用|4|4|是|I|
|同时修改|3|2|否|I|

同时修改后，两处脚注标记为 I、II，第一页先出现 `Extra00`，第二页才出现 `Row00`。这组对照保留了原件的非连续倒序 ID，仍需在 Word 分开核对编号与注释归属。

#### 行内引用和资源

[独立样本](../../crates/export/tests/make_writer_citations.py) 把编号 9、3 的脚注分别放在正文和表格内。表格内还有编号 9 的尾注。引用两侧的文本在同一个 run 中，定义顺序与引用顺序相反，关系指向非默认部件路径。`writer_citations` 检查引用在两次另存后的相对位置、同号脚注和尾注的分离、删除及非法引用拒绝。注释正文复用正文的段落、表格和文字片段。第一条脚注的 First 使用 13 磅 Georgia 粗体、深蓝字和浅黄色底纹，后面的 Note 与尾注 LastNote 均为斜体下划线链接。两部件使用相同的关系 ID，分别指向 `/footnote` 和 `/endnote`。两部件另有同名图片关系，指向两张不同的 PNG。图片采用不同的非对称裁剪和相反的色块顺序。独立读取器检查图片字节、实际所属部件、替代文本和尺寸。重复引用同一图片时，导出包只存一份图片，两个部件仍各自持有关系。

导入按正文、脚注、尾注中实际出现的图片引用扣减预算。共享部件只读入和编码一次，每个位置按完整数据 URL 长度计费。`cargo test --locked -p syntra-export --lib image_budget_counts_placements` 检查跨部件重复使用同一张图片时的预算少一字节、恰好够用和多一字节三种情况，也检查首张图片超限时缓存仍为空。`cargo test --locked -p syntra-export --test writer_citations` 另在正文声明 2,200 个未使用的同图关系，检查脚注和尾注的图片仍然可见。服务端 `maintenance_regressions` 的 `repeated_note_images_keep_original_without_creating_a_partial_document` 依据预算和 PNG 大小生成 651 个脚注图片位置。上传后原件仍可逐字节下载，导入拒绝须给出脚注部件和字节位置，数据库中不得留下文档。

编号规则依据 [ECMA-376 第 1 部分 §17.18.59](https://ecma-international.org/publications-and-standards/standards/ecma-376/) 和 [Word 的编号格式差异说明](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/ea3612c8-a099-46c3-99a9-93658a30cb01)。列表、脚注和尾注共用 `writer/numbering.rs`。用 `special_note_formats_survive_edits_on_both_sides_of_their_limits` 复核 28 组样例。覆盖芝加哥符号组的重复、字母越过 Z 后的 AA 和 BB、带圈编号越界回退、天干地支组合回绕、数字逐位转换和中文大写等。字母标记超过 128 个重复字符时显示十进制，防止极大的起始值放大输出。未识别的编号格式在预览和 PDF 中暂用十进制，导入诊断应定位到相应节和注释类型。自定义规则使用 `w:val="custom"` 的 `w:format`，参见 [Word 对 numFmt 的说明](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/9f8357d1-a099-44a3-bc18-88b33bae4eab) 和 [XSLT 1.0 §7.7.1](https://www.w3.org/TR/1999/REC-xslt-19991116#convert)。

每次只排一个计数，保留外侧标点。支持 Unicode 十进制补零、拉丁字母、罗马数字和以「ア」「あ」起始的假名。自定义 `A` 在 28 处是 AB，常规 `upperLetter` 是 BB。缺失、不识别或超过 256 字节的注释格式串仍保留原值，预览和 PDF 使用十进制并记录位置。用 `custom_patterns_format_a_single_counter_and_escape_print_output` 和 `custom_list_levels_expand_the_template_once` 复核 HTML、CSS 转义和多级列表的单次替换。列表导出保留可见标记，注释则保留格式串。

用 20 个格式串各比较 124 个数，覆盖 1 到 105、字母进位和罗马数字上界。libxslt 1.1.39 的 2480 项中 2232 项相同，SaxonC-HE 13.1 有 2356 项相同。对全角 `００１` 和数学粗体 `𝟎𝟏`，libxslt 把模板置于 ASCII 数字前面。Saxon 保留全角字符，数学粗体转为 ASCII。按 Unicode 16.0 的十进制数字值独立核对 76 组数字、4 种宽度和 12 个起始值，3648 项均保留模板的数字字符组。

部件 ID 和显示编号分别处理。此样本指定脚注从 IV 开始并逐节重新编号，尾注从 B 开始连续编号。`section_and_page_restarts_are_distinct_from_reference_ids` 增加一节，验证 08 之后能按策略接 IX 或重回 IV，并单独测试显式分页后的重启。编辑器、HTML、PDF 使用相同的计数规则。服务器 PDF 根据实测的物理页重启编号。连续编辑视图和 HTML 仅识别显式分页及当前支持的分页分节。

在 `Writer inline notes` 中重新上传编辑件，再单独把脚注改为 `chicago`，尾注改为 `decimalEnclosedCircle`。重新导出 `citations-symbols.docx` 后再次上传。正文标记应为 §，表格内依次为 ② 和 `**`。对照 `citations-symbols.pdf` 的引用、注释正文、跳转目标和两张图片，检查格式修改前后的文字和部件归属。用旧 PDF 替换新 PDF、把 DOCX 的脚注格式改成十进制都必须失败。新前端与旧服务端的对照中，两个浏览器都能显示正确标记，PDF 却仍是 4、2、5，独立读取器分别检出了这两份错误。

LibreOffice 26.8.3.1 对 Chromium 下载的编辑件和符号件分别导出一页 PDF，原有 IV、B、V 和新的 §、②、`**` 均出现在对应的引用和注释正文处。用 `python -B crates/export/tests/writer_citations.py --native symbols citations-symbols.pdf` 复核，传入普通编号的 PDF 必须失败。

在同一用例中把脚注格式串改为 `<001>`，尾注改为 `[A]` 并从 28 开始。浏览器上传 `citations-custom.docx` 后，正文引用应为 `<004>`，表格内应为 `[AB]` 和 `<005>`。独立读取器核对节属性、3 处引用、3 个注释正文标记、链接和行内图片。尾注模板改为 `[a]` 或用符号件 PDF 代替自定义件必须失败。

LibreOffice Writer 26.8.3.1 打开 Chromium 下载的自定义件并导出 PDF 后，两组标记均为 4、28、5。同批符号件仍为 §、②、`**`。保留严格判定，运行 `python -B crates/export/tests/writer_citations.py --native custom citations-custom.pdf` 应检出差异。

把文档语言改为 `fr-FR`，仅在第一个引用上指定 `es-MX`。脚注用 `ordinalText`，尾注用 `cardinalText`。上传 `citations-words.docx` 后，正文和表格依次显示 Cuarto、Deux、Cinquième。独立读取器同时检查 `styles.xml` 默认值、3 处引用的直接语言属性、PDF 引用和注释正文。改掉西班牙语覆盖或换入自定义编号的 PDF 都必须失败。

在 `citations-ukrainian.docx` 中，文档语言为 `uk`，第一处引用用 `uk-UA`。脚注用 `ordinalText` 从 4 开始，尾注用 `ordinal` 从 3 开始。正文和表格中依次为 Четвертий、3-ій、Пʼятий，注释中逐一对应。分别替换默认语言、直接语言和 PDF 的三个反例均须失败。

LibreOffice 26.8.3.1 用独立用户配置打开 Chromium 下载件，改变下述 `ooSetupSystemLocale` 后分别导出。三份 PDF 中正文与注释的结果一致。使用 `python -B crates/export/tests/writer_citations.py --native ukrainian citations-ukrainian.pdf` 核对时须保留差异，不能用本机语言改写预期。

|地区|第一条脚注|尾注|第二条脚注|
|---|---|---|---|
|uk-UA|Четвертий|3-й|Пʼятий|
|en-US|Fourth|3rd|Fifth|
|fr-FR|Quatrième|3ᵉ|Cinquième|

按引用或列表级别的语言拼写，未指定时沿用文档语言，文档也未指定时采用英语。各语言的格式覆盖见[离线编号规则与地区对照](#离线编号规则与地区对照)。未支持的语言组合显示十进制并记录导入诊断。按 [Word 对拼写编号的限制](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/ea3612c8-a099-46c3-99a9-93658a30cb01)，超过 999,999 时拼写留空。

|样本|文档语言与首个引用|正文、表格和注释的三个标记|
|---|---|---|
|`citations-faroese.docx`|法罗语 `fo-FO`，首个引用为英语 `en-GB`|Twentieth、Hundrandi og annar、Einogtjúgundi|
|`citations-welsh.docx`|威尔士语 `cy-GB`，首个引用为英语 `en-GB`|Twentieth、1,023ydd、Dau ddeg unfed|
|`citations-irish.docx`|爱尔兰语 `ga-IE`，首个引用为英语 `en-GB`|Twentieth、An céad tríocha is aonú、An t-aonú is fiche|
|`citations-sami.docx`|北萨米语 `se-NO`，首个引用为冰岛语 `is-IS`|Tuttugasti、Guokteduháhat、Guoktelogivuosttaš|
|`citations-icelandic.docx`|冰岛语 `is-IS`，首个引用为英语 `en-GB`|Twentieth、Tvö hundruð og sjö、Tuttugasti og fyrsti|
|`citations-regional.docx`|比利时法语 `fr-BE`，首个引用为瑞士法语 `fr-CH`|Huitante-neuvième、Septante-et-un、Nonantième|
|`citations-portuguese.docx`|葡萄牙葡语 `pt-PT`，首个引用为巴西葡语 `pt-BR`|Quarto、Dezasseis、Quinto|
|`citations-czech.docx`|捷克语 `cs-CZ`，首个引用为罗马尼亚语 `ro-MD`|Al patrulea、Šestnáct、Pátý|
|`citations-bengali.docx`|孟加拉语 `bn-BD`，首个引用为马拉地语 `mr-IN`|चौथा、২য়、পঞ্চম|
|`citations-estonian.docx`|爱沙尼亚语 `et-EE`，首个引用为亚美尼亚语 `hy-AM`|Չորրորդ、Kahekümne kolmas、Viies|
|`citations-armenian.docx`|亚美尼亚语 `hy-AM`，首个引用为爱沙尼亚语 `et-EE`|Kolmas、Իններորդ、Չորրորդ|
|`citations-georgian.docx`|格鲁吉亚语 `ka-GE`，首个引用为新挪威语 `nn-NO`|Syttande、Ოცდა­მეათე、Მეთვრამეტე|
|`citations-latvian.docx`|拉脱维亚语 `lv-LV`，首个引用为格鲁吉亚语 `ka-GE`|Მეოცე、Divsimt trešais、Divdesmit pirmais|
|`citations-nynorsk.docx`|新挪威语 `nn-NO`，首个引用为拉脱维亚语 `lv-LV`|Septiņpadsmitais、To tusen og andre、Attande|
|`citations-persian.docx`|波斯语 `fa-AF`，首个引用为 `fa-IR`|دوم、سی‌ام、سوم|
|`citations-korean.docx`|韩语 `ko-KR`，首个引用为土耳其语 `tr-TR`|İkinci、1,234번째、셋째|
|`citations-turkish.docx`|土耳其语 `tr-CY`，首个引用为越南语 `vi-VN`|Thứ ba、İki、Dördüncü|
|`citations-vietnamese.docx`|越南语 `vi-VN`，首个引用为韩语 `ko-KP`|첫째、Hai mươi tư、Thứ nhì|
|`citations-serbian.docx`|塞尔维亚语拉丁字母 `sr-Latn-RS`，首个引用为西里尔字母 `sr-Cyrl-RS`|Други、Dva、Treći|
|`citations-swedish.docx`|瑞典语 `sv-SE`，首个引用为丹麦语 `da-DK`|Første、2:a、Andre|
|`citations-azerbaijani.docx`|阿塞拜疆语 `az-Latn-AZ`，首个引用为印度尼西亚语 `id-ID`|Pertama、2'inci、İkinci|
|`citations-hindi.docx`|印地语 `hi-IN`，首个引用为芬兰语 `fi-FI`|Ensimmäinen、65,535वाँ、दूसरा|

脚注和尾注的 `w:numStart` 取值为 0 至 65535。DOCX 和编辑器 JSON 均拒绝负数与超大起始值。递增时使用 32 位计数，65535 的下一条仍显示 65536。印地语样本使用合法上限。早期试件用 123456，浏览器读回和 PDF 文本检查均通过，但 SDK 指出 `w:endnotePr/w:numStart` 超出 UInt16，LibreOffice 在芬兰语环境显示为 57920。六位数的印度分组另用直接格式化测试，错误文件不计入通过数。

法语在 70 至 99 及千位乘数上区分地区。葡语对照 16、17、19 和整千序数中的拼写。葡萄牙规则还覆盖 ICU 78 中采用相同拼写的 AO、CH、CV、FR、GQ、GW、LU、MO、MZ、ST、TL。浏览器重开检查引用文本和语言，独立读取器核对默认语言、引用自身的覆盖、起始值和导出的 PDF。单独改掉瑞士法语、比利时法语、葡萄牙葡语或换入另一份 PDF 均须失败。

将两份 Chromium 下载件按下文的 `ooSetupSystemLocale` 方法在 LibreOffice 26.8.3.1 中分别用五份独立配置打开。用 `writer_citations.py --native regional` 或 `--native portuguese` 加 PDF 路径核对两组标记。十份 PDF 中仅两份全部相符。法语件在 `fr-CH` 下相符，在 `fr-BE` 下首个标记变为 Quatre-vingt-neuvième。葡语件在 `pt-PT` 下相符，在 `pt-BR` 下尾注变为 Dezesseis。两件在 `en-US` 下均变成英语。地区对照不能证明应用读取了引用语言。

在 Windows 发布构建上运行下列对照。报告保留双浏览器的上传记录和下载件。每个浏览器将本轮注释样本的附件一次交给 `writer_citations.py --downloads`。该入口与离线复验共用 DOCX、PDF 校验。每份打印件只打开一次，同时检查标号、链接、图片与注释顺序。标号与正文之间容许排版空白，标号内部不能把一个词拆为两个词。[地区对照脚本](note_locales.py)先复核实际上传、重开件及其 PDF，按[混排清单](citation-spelling.json)用 Open XML SDK 验证全部重开件并写入 `schema.json`，再为每个地区创建隔离的 LibreOffice 配置，分别转换两种浏览器的下载件。输出目录须为新目录。`observations.jsonl` 记录应用版本、DOCX 和 PDF 摘要、正文引用、注释正文标记及预期。无法识别页面结构时停止，有标号差异时保留实际输出并标为 `diverged`。采集和离线复验时，`reference_body` 列出同一 PDF 中正文与注释不一致的文件，`between_browsers` 列出两份浏览器下载件在同一地区输出不同标号的样本。位置 1、2、3 依次对应首个引用、尾注、第二个引用。两项都为空仍需核对 `matched` 数量，两个浏览器可能得到相同的错误词形。默认取全部带地区的引用语言、文档语言及 `en-US`。下例限定为三个地区。复验时使用同一地区列表，`--verify` 离线重读所有 DOCX、PDF 和原报告，逐项比对四组 SDK 校验结果、标号记录与 `manifest.json`。首次采集要求 PATH 中有 `dotnet`，也可传 `--dotnet` 指定可执行文件。离线复验无需启动 SDK 和 LibreOffice。

```powershell
./scripts/test-e2e.ps1 -Release -SkipBuild -Grep 'Writer inline notes stay attached' -Workers 1 -PdfBrowser $env:SYNTRA_PDF_BROWSER -ReportCopy "$out/citations.json"
$inputs = @("$env:ProgramFiles\LibreOffice\program\soffice.com", "$out/citations.json", "$out/note-locales", "--locales", "lv-LV", "nn-NO", "ka-GE")
python -B tests/office/note_locales.py @inputs
python -B tests/office/note_locales.py @inputs --verify
```

下表各批均在 Windows 开发构建上采集，去掉 `-Release -SkipBuild`，除冰岛语批外保留 `-Workers 1`。`--locales` 每次只传表中一个地区。Chromium 和 Firefox 首轮均通过。DOCX 数为两种浏览器合计，全部通过 Open XML SDK。LibreOffice 26.2.7.3 和 26.8.3.1 分别逐件打印，离线复验后逐对比较引用与正文的六处标号。两版本结果一致，每份至少一处与 Syntra 不同。

|地区|每浏览器校验的注释附件数|每版打印的 DOCX 数|新增样本的 LibreOffice 标号|互换对照|
|---|---:|---:|---|---|
|fo-FO|65|54|Ordinal 20 · Ordinal 102 · Ordinal 21|威尔士语|
|cy-GB|63|52|Ordinal 20 · Ordinal-number 1023 · Ordinal 21|爱尔兰语|
|ga-IE|61|50|Fiche · Aon céad tríócha a haon · A haon is fiche|阿尔巴尼亚语|
|se-NO|59|48|Ordinal 20 · Ordinal 2000 · Ordinal 21|冰岛语|
|is-IS|57|46|Tuttugasti · Tvö hundrað og sjö · Tuttugasti og fyrsti|阿尔巴尼亚语|

各批双向互换新增样本和对照样本的 DOCX 或 PDF，每批八个反例均检出。法罗语、威尔士语和爱尔兰语批另对两个浏览器各做三次附件破坏测试，均拒绝。用 52 份的旧档案对照 54 份的新档案，复验在缺少法罗语附件时失败。

此前扩展到 22 组后，以 `--locales sq-AL` 验证新增阿尔巴尼亚语案例。两种浏览器分别导出并重开 22 份混排 DOCX，44 份全部通过 Open XML SDK 3.5.1 的四组检查。互换阿尔巴尼亚语与爱沙尼亚语的 DOCX 或 PDF，八个反例全部检出。两版 LibreOffice 各自打印的 44 份 PDF 全部完成离线复验，全部记录为 `diverged`。44 对打印件的六个标号逐项相同。新增样本的首个引用指定英语，其余沿用阿尔巴尼亚语。Syntra 的引用与注释正文都读到 Twentieth、I njëmijenjëtë、I njëzetenjëtë，两版 LibreOffice 均为 I njëzetti、I një mijë pari、I njëzet e pari。仍需 Word 复核首个引用语言和序数词形。

此前扩展到 21 组时，分别用 `bs-Latn-BA`、`bs-Cyrl-BA` 替换示例的三个地区，同一轮传入两个地区。Chromium 和 Firefox 各自上传、编辑、导出并重开，检查正文引用和注释正文。共 42 份混排 DOCX 通过 Open XML SDK 3.5.1 的 Office 2016、2019、2021 和 Microsoft 365 检查。互换下列两组的 DOCX 或 PDF，两种方向、两种浏览器共八个反例全部检出。

同一批下载件在 LibreOffice 26.8.3.1 和 26.2.7.3 上各产生 84 份 PDF，全部完成离线复验。84 对输出的六个标号逐项相同，每份的正文引用和注释正文也一致。两个地区下均没有一份同时满足三个预期，168 份全部记为 `diverged`。下表列出新增的两组。

|样本|Syntra 的三个标号|两版 LibreOffice 的三个标号|
|---|---|---|
|bosnian|Други · Dvije hiljade jedan · Treći|Ordinal 2 · 2001 · Ordinal 3|
|bosnian-cyrillic|Dvadeseti · Двјестоти · Двадесет први|Ordinal 20 · Ordinal 200 · Ordinal 21|

此前 19 组混排测试中，首次运行时两份格鲁吉亚语 PDF 的软连字符与后一个字形横坐标相同，字体不同导致纵坐标略有偏差。逐字按纵坐标排序会颠倒两者。检查器改为先分行，再按横坐标排列，同位置沿用 PDF 原顺序。两份原输出通过复查，缺字、错位和颠倒均有反例。重跑 Chromium 和 Firefox 分别耗时 54.155 和 56.741 秒。新增六份 PDF 均为单页，三个标号各出现两次。每个浏览器的三项篡改均检出。

38 份重开件均通过 Open XML SDK 3.5.1 的四组规则。LibreOffice 26.8.3.1 在上述三个地区生成 114 份 PDF，均通过离线复验。每份内的引用与注释标号一致，57 对浏览器下载件的标号也一致。没有一份同时满足三个混排预期，均记为 `diverged`。下表按首个引用、尾注、第二个引用列出实测值。

|LibreOffice 地区|georgian|latvian|nynorsk|
|---|---|---|---|
|lv-LV|Septiņpadsmitais、Trīsdesmitais、Astoņpadsmitais|Divdesmitais、Divi simti trešais、Divdesmit pirmais|Septiņpadsmitais、Divi tūkstoši otrais、Astoņpadsmitais|
|nn-NO|Syttende、Trettiende、Attende|Tjuende、To hundre og tredje、21|Syttende、To tusen og annen、Attende|
|ka-GE|Ordinal 17、Ordinal 30、Ordinal 18|Ordinal 20、Ordinal 203、Ordinal 21|Ordinal 17、Ordinal 2002、Ordinal 18|

扩展至 16 组后，首次并行测试的两份波斯语 PDF 均被旧检查误判。按单词重排会在 U+200C 处把第三十拆开并颠倒两段。原文件的六处标号及字形位置正确。检查器改为在同一页内按行和横坐标排列文字片段，保留片段内的逻辑顺序。反例覆盖词尾颠倒、标号移入相邻位置及另一页。重跑 Chromium 和 Firefox 分别耗时 45.455 秒和 49.667 秒。每个浏览器各替换两处语言属性、三份标号 PDF，十项均检出。

两种浏览器各 16 份混排 DOCX 在 Open XML SDK 3.5.1 的四组 Office 规则中均通过。LibreOffice 26.8.3.1 在 `et-EE`、`hy-AM`、`fa-AF` 和 `fa-IR` 四个独立配置下产出 128 份 PDF，均已离线复验。每份内的引用和注释正文一致，64 对浏览器下载件的标号一致。没有一份同时符合三个混排标号，全部记录为 `diverged`。下表展示新样本的实际结果。波斯语两地输出相同，使用长式，尚待 Word 复核词形和语言选择。

|LibreOffice 地区|estonian|armenian|persian|
|---|---|---|---|
|et-EE|Neljas、Kahekümne kolmas、Viies|Kolmas、Üheksas、Neljas|Teine、Kolmekümnes、Kolmas|
|hy-AM|Ordinal 4、Ordinal 23、Ordinal 5|Ordinal 3、Ordinal 9、Ordinal 4|Ordinal 2、Ordinal 30、Ordinal 3|
|fa-AF、fa-IR|چهارمین、بیست و سومین、پنجمین|سومین、نهمین、چهارمین|دومین、سیمین、سومین|

此前 13 组混排样本在 Chromium 和 Firefox 分别用时 28.883 秒和 34.750 秒，两项首轮通过。两种浏览器的 26 份混合语言 DOCX 在 Open XML SDK 3.5.1 下均通过 Office 2016、2019、2021 和 Microsoft 365 校验。独立读取器检查正文引用、脚注和尾注正文中的标号及词间空格。每个浏览器各改坏一处罗马尼亚语引用、一处孟加拉语文档默认语言，并分别换入另两份 PDF，八项均检出。Word 原生脚本增加这两组起始编号和对应错号检查，尚缺 Word 实机结果。

此前在 LibreOffice 26.8.3.1 使用 `--locales bn-BD cs-CZ ro-MD mr-IN` 逐个打开两种浏览器的 13 组下载件。104 份 PDF 均生成并通过离线复读。两种浏览器的下载件得到相同标号，每份 PDF 的引用和注释正文也相符，但无一份同时满足三个混合语言预期。下表记录新增样本的实际标号，按首个引用、尾注、第二个引用排列。

|系统地区|捷克语文档，首个引用指定罗马尼亚语|孟加拉语文档，首个引用指定马拉地语|
|---|---|---|
|预期|Al patrulea、Šestnáct、Pátý|चौथा、২য়、পঞ্চম|
|bn-BD|Ordinal 4、16、Ordinal 5|Ordinal 4、Ordinal-number 2、Ordinal 5|
|cs-CZ|Čtvrtý、Šestnáct、Pátý|Čtvrtý、2.、Pátý|
|ro-MD|Al patrulea、Șaisprezece、Al cincilea|Al patrulea、2.、Al cincilea|
|mr-IN|4、सोळा、5|4、2、5|

此前 11 组混合语言样本在 LibreOffice 26.8.3.1 的 21 个地区分五批转换，分别为 4、5、4、4、4 个地区。每批使用相同的 Playwright 报告和 SDK 记录。复跑全部时从两条命令的参数中移除 `--locales` 及后面的地区列表即可。462 份 PDF 全部通过离线复验。每个样本的两种浏览器下载件显示相同，正文引用和注释正文也逐条一致。仅 `fr-CH` 环境的地区法语件及 `pt-PT` 环境的葡语件共 4 份与混合语言预期完全相同。其余 458 份记录为 `diverged`。

表中列出部分实际读数。相同文档在不同地区的首注和后续编号一起变化。例如切换到丹麦语时，瑞典语样本的尾注和第二条脚注也变为丹麦语。仅凭地区设置下的一次相符，无法确认应用采用了引用的语言。

|样本与系统地区|第一条脚注|尾注|第二条脚注|
|---|---|---|---|
|korean · ko-KR|2|1234|3|
|turkish · tr-TR|Üçüncü|Iki|Dördüncü|
|vietnamese · vi-VN|1|Hai mươi bốn|2|
|ukrainian · uk-UA|Четвертий|3-й|Пʼятий|
|serbian · sr-Latn-RS|Ordinal 2|2|Ordinal 3|
|serbian · sr-Cyrl-RS|2|Два|3|
|swedish · sv-SE|Förste|2:a|Andre|
|swedish · da-DK|Først|2.|Anden|
|azerbaijani · az-Latn-AZ|Ordinal 1|Ordinal-number 2|Ordinal 2|
|azerbaijani · id-ID|Pertama|Ke-2|Kedua|
|hindi · hi-IN|Ordinal 1|Ordinal-number 65535|Ordinal 2|
|hindi · fi-FI|Ensimmäinen|65535.|Toinen|

#### Writer 跨版本打印对照

基准用 Windows LibreOffice 26.8.3.1，第二版用 26.2.7.3。两版都在本机的独立配置中运行。第二版取自 The Document Foundation 的 [26.2.7 Windows x64 安装包](https://download.documentfoundation.org/libreoffice/stable/26.2.7/win/x86_64/LibreOffice_26.2.7_Win_x86-64.msi.mirrorlist)，校验签名与 SHA-256 后仅提取应用文件。构建号分别为 `861effc5289d539f15c4c18d1ba8579ffd78728b` 和 `08dfbf04dcac895fc3a8d30dbf5a00de1b9dda5e`。

**混排编号。** 26.2.7.3 对上面的 19 组原样下载件执行 32 个地区的转换，共 1,216 份单页 PDF。全部重读成功，608 对浏览器下载件标号一致，正文与注释一致。只有瑞士法语地区的 `regional` 和葡萄牙地区的 `portuguese` 各两份满足混排预期。其余 1,212 份均为 `diverged`。在 26.8.3.1 的 8 份地区归档中，旧样本分别覆盖 11、13、16、19 组。对相同地区、文件名和 DOCX 字节的 808 份逐一比较六处标号，804 份原有差异和 4 份相符结果全部重现。另 408 份只计新版本观测。格鲁吉亚语等地区的占位文字、新挪威语的 21 和波斯语长式都未改变。

`--against` 要求两版档案均通过完整复验，地区列表、文件集合及每份 DOCX 的摘要完全相同。扩充样本后需在两版上重新采集，旧档案缺项时拒绝比较。先核对两个 Playwright 报告摘要、原文件、SDK 和全部 PDF，再计算标号是否改变。不同版本即使同为 `diverged` 也会逐项比较。各批次分别使用前文各组地区列表及独立目录。

```powershell
python -B tests/office/note_locales.py $other "$out/citations.json" $new --locales lv-LV nn-NO ka-GE --dotnet $dotnet
python -B tests/office/note_locales.py $other "$out/citations.json" $new --locales lv-LV nn-NO ka-GE --verify --against $old $oldReport
```

**分页。** [打印检查器](print_probes.py)的 `--other-reader` 先重读基准的 SDK 记录、输入、两阶段打印件和破坏性对照，再把同一批原件与另存件交给不同版本打印。新 PDF 及 `comparison.json` 存在新目录。复验逐一比对摘要和结果。每页检查纸张尺寸、词序、非空白字符的字体、字号、颜色和原点（0.01 磅）、72 dpi 渲染像素。原版严格的字框检查仍在基准上执行。跨版本使用原点是因为两版的 Calibri 字框上沿分别为 40.55 和 38.33 磅时，基线同为 48.80 磅，像素也相同。

```powershell
# $baseline 是对应程序上次完整采集的目录。大文档两次都要加 --slow-reader all。
$probe = 'tests/office/probe_nested_merges.py'
python -B $probe $baseline --other-reader $new --soffice $other
python -B $probe $baseline --other-reader $new --verify
```

|检查脚本|每版 PDF 数|每版页数|复核结果|
|---|---:|---:|---|
|[嵌套合并](probe_nested_merges.py)|30|148|`fit` 拆成 6 行和 5 行，4 组脚注脱页，`owners` 的 3 在 2 上方。15 组从 1 起编，14 组跨页不重编。|
|[行组](probe_row_groups.py)|38|174|两版都在五组临界文档中出现脚注脱页，五组跨页编号延续，短链拆分，所有样本从 1 起编。|
|[大文档](probe_large_notes.py)|8|2,204|两份 `continued` 各 831 页，其中连续 825 页每页只有 8 行。各组编号都从 1 开始。|
|[跨栏续注](probe_column_continuations.py)|20|76|10 组编号不同于预期，7 组脱页，`flow`、`flip`、`three-first` 和 `equal-three` 均漏印 Note1。|
|[手动换栏和连续节](probe_forced_layout.py)|122|248|112 份逐页一致。余下 5 组的原件和另存件仅第 2 页变化。|

前四组的全部页面均相同。最后一组的 `fixed-left` 均缺 X00043 至 X00093，`fixed-right` 均缺 Y43 至 Y64，`joined` 两版均将首注推迟一页。`long`、`full`、`first-ref` 首注脱页，`small` 注释顺序变化，`flow`、`reverse-flow` 和 `flip` 注释缩入单栏的现象均重现。按 26.8.3.1 到 26.2.7.3 的方向，`flow` 的 X00090 和 `flip`、`equal-last`、`three-first` 的 X00132 从第一栏底部移至第二栏顶部。`equal-three` 的 X00134 从第三栏顶部移至第二栏底部。这五组没有丢失正文词或注释，仍需实测 Word 的换栏边界。

**奇偶补页和页眉。** 旧归档没有通过当前的 `evidence` 检查。两版均用 [probe_parity_fields.py](probe_parity_fields.py) 从头采集 15 份原件和 15 份另存件，逐一复读输入、SDK 记录与 30 份 Syntra 打印件。两回合的 DOCX 字节相同。LibreOffice 每版各打印 15 份原件和 10 份另存件，25 对逐页文字、字形原点、像素及已知差异列表完全相同。五份奇偶页原件的节页数均保留 996，`odd`、`even-short` 与 `odd-restart` 少印空白页。`body` 和 `body-short` 两份正文计数原件分别显示 VI 和 IV，节页数从 996 变为另存后的空值。两根竖线缺失，竖线消耗制表位，Ω 和 Z 字体被替换，Z 的粗体和字号以及页眉总数样式丢失。粗线前导符仍显示为细线。

```powershell
# 两个输出根目录均须存在且不含 parity-fields 子目录。
python -B tests/office/probe_parity_fields.py $first --soffice $soffice --dotnet $dotnet
python -B tests/office/probe_parity_fields.py $second --soffice $other --dotnet $dotnet
python -B tests/office/probe_parity_fields.py $first --against $second
```

#### 浏览器下载件跨版本重开

先用联合验收核实第一版的下载件和预期。保留下载目录内的 DOCX、PDF、观察记录和退出凭据。用 [writer_versions.py](writer_versions.py) 在第二版重开同一批字节，核对两次执行的版本、动作、退出状态、观察脚本和文件摘要。逐项比较操作前后的正文及修订、每页文字、字形位置和像素。两版相同仍可能同时漏读修订或漏印表头。

```powershell
$group = "inline-break-readback"
$baseline = Join-Path $office $group
$repeat = Join-Path $second $group
$result = Join-Path $second "$group.json"
python -B tests/office/writer_versions.py --downloads $baseline $repeat $result --program $otherProgram
python -B tests/office/writer_versions.py --downloads $baseline $repeat $result --verify
python -B tests/office/test_writer_versions.py --downloads $baseline $repeat
```

`$otherProgram` 指向第二版的 program 目录。已有两份观察记录时，首次生成对照文件可省略 `--program`。最后一行对行内分页符副本做五次改动，拒绝同一版本、漏掉拒绝操作、打印件或输入错配，并在 PDF 不变时单独检出正文丢失。

Windows 26.8.3.1 和 26.2.7.3 在 `break-readback` 的 14 次操作、`inline-break-readback` 的 2 次操作、`tables-readback` 和 `note-fields-readback` 各 3 份、`note-floating-readback` 和 `note-offset-readback` 各 2 份中均无版本间差异。各组的实际偏差见对应小节。

#### Writer 原生接口分批复核

两次连续开档先在 `parallel-reverse.docx`（26.2.7.3）和 `parallel-covered-edited.docx`（26.8.3.1）打印时耗尽 120 秒。原批次的失败记录单独保留。为使慢文件不阻塞余下样本，使用 [Writer 观察器](../../e2e/tests/writer_boundaries.py) 的 `--boundary-group main` 打开 16 份修订输入和 111 份打印输入，再按[分页清单](writer-pagination.json)中的 24 个 `parallel` 文件名各开独立的应用实例。主批次包括 101 份分页文档及表格、图片、锚点、分栏、注释各两份。不给参数时仍运行原来的整批测试。

输入目录使用 `run_checks.py --phase files` 生成的文件。下面的 PowerShell 7 示例对两个版本各执行一次，分别指定安装目录中的 `program` 和新输出目录。保留失败组的日志、阶段、退出码及 DOCX 摘要，切勿用重试结果覆盖。复核程序会校验输入清单、脚本摘要、各组退出记录、成功进程回收、实际操作结果、PDF 字节及每页变化。相同的错误打印仍可能通过版本间一致性比较，所以对每一份可读的分页件再独立运行语义断言。超时或未识别输出均会在生成报告后返回退出码 3，离线复验同样保留失败状态。缺件、篡改或其他断言失败会在此前停止。

```powershell
$env:PYTHONUTF8 = '1'
$dir = (New-Item -ItemType Directory -Path $new -ErrorAction Stop).FullName
Copy-Item -LiteralPath "$inputs/pagination.json" -Destination $dir
Get-ChildItem $inputs -File -Filter '*.docx' | Where-Object Name -NotLike 'lo-*' | Copy-Item -Destination $dir
$stems = (Get-Content tests/office/writer-pagination.json -Raw | ConvertFrom-Json -AsHashtable).Keys
@('main') + @($stems | Where-Object { $_ -like 'parallel*' }) | ForEach-Object -Parallel {
    $name = $_
    & "$using:program/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$using:program/soffice.exe" $using:dir boundaries --boundary-group $name *> "$using:dir/$name.log"
    $LASTEXITCODE | Set-Content "$using:dir/$name.exit"
} -ThrottleLimit 5
# 取得两个目录后执行
python -B tests/office/writer_versions.py $writer268 $writer262 $comparison
python -B tests/office/writer_versions.py $writer268 $writer262 $comparison --verify
```

[分批复核](writer_versions.py)共执行 50 次独立启动，46 次正常完成，4 次在打印时超时。26.8.3.1 完成 134 份，26.2.7.3 完成 132 份。两版均卡在 `parallel-covered-edited`，后者还卡在 `parallel-multi-cross-covered-reverse` 和 `parallel-reverse`。同一输入在不同进程中也可能完成，保留超时结果。两版的 16 个修订起始状态和 16 个处理后重开状态相同。132 个可比打印件的表格数、图片数及已采集的注释和字体属性均相同。42 对打印件存在页面差异，其中 5 对改变页数。

|样本|26.8.3.1 页数|26.2.7.3 页数|
|---|---:|---:|
|heading-edited|4|5|
|ledger-edited|7|6|
|parallel-minimum-vertical-reverse|7|5|
|parallel-minimum-vertical-reverse-edited|7|8|
|parallel-multi-cross-reverse|6|7|

32 份 `folio-*` 原件与另存件在两版中均符合已记录的外部读数，文字、字形和像素也相同。倒序 ID 的引用在两版都错误绑定到 SecondNote。`ledger-tall` 在两版中均输出 18 页并互换首尾脚注，另存件都是 6 页且缺 Row04。`heading-edited` 在 26.8.3.1 中仅留下 EndRow 的部分字母，缺少 Item00 至 Item16，第四页才印出短注。在 26.2.7.3 中末段和这 17 行均出现，短注与引用同在第五页。

对 246 份成功打印的分页件，旧检查器有 16 份在提取读数时失败。现在 246 份均能逐一给出结果，26.8.3.1 和 26.2.7.3 分别为 2 份相符、122 份有差异及 2 份相符、120 份有差异。完整测量值保存在 `pagination`，`unexpected` 只记录仍无法解释的输出。四次超时仍使整批结果为 `incomplete`，采集与离线复验均返回 3。

|样本|跨版本差异的定位|
|---|---|
|`note-grid`、`note-grid-cross`、`note-grid-tall`|九份先前未识别的打印件具有两种裁切边界。第三页单行表头和跨多行合并格在两版分别只印 13 行、14 行，双行表头各少一行。两版都写入下一处边界文字的绘制指令。按 216 dpi 检查 Data13 所在范围，26.8.3.1 未见墨迹，26.2.7.3 有 21 条扫描线出现墨迹。两次历史采集的编辑件仍能识别末行只剩顶部的情形。|
|`heading-edited`|26.8.3.1 在第二页写入完整 EndRow 绘制指令，提取到 EdR，字框内仅有 6 条扫描线可见。26.2.7.3 第三页的 EndRow 完整。|
|`ledger-tall-shared-edited`|两版均在第 1、3、6 页以 1、1、2 编号。第六页没有从 1 重启。三条引用分别链接到同页的首段，均缺 Row04 和 Row13。|
|`header-edited`|26.2.7.3 第五页 Between 与 Group 的链接分别落到上一行的 Entry30 和 Between，第六页 Value19 的链接在 Value18 上。三条链接的目标正确。原检查器对页码重复加一，还会把与文字相交的相邻链接当成本行链接。现在同时检查标记的横坐标、行位置和目标。|
|`header-shared-edited`|26.2.7.3 第六页 Between 的往返链接均在第五页，正向链接覆盖 Entry21，指向未印 MidNote 的位置。|
|`parallel-multi` 和 `parallel-multi-cross-reverse`|26.2.7.3 前一份缺 Closing 和 33 行数据。后一份第七页没有文字、链接或可见墨迹，缺 10 行和 16 个注释段落。26.8.3.1 后一份共六页，缺 38 行和 1 个注释段落。|

其余页数变化中，`ledger-edited` 的 Wrap000 从第四页提前到第三页，正文行均在。`parallel-minimum-vertical-reverse` 原件两版分别漏 36 行、57 行，另存件都漏 36 行，West 和 A31 的首次注释从第 5、7 页移至第 6、8 页。用 `python -B tests/office/test_writer_versions.py $writer268 $writer262` 直接更改真实打印件的内存副本，遮盖末行、制造墨迹、删除链接等九个反例都被拒绝。

#### 并排内表的开档和打印超时

针对 [分批复核](#writer-原生接口分批复核) 的四次超时，用 [独立跟踪程序](stalled_prints.py) 在同版本的全新只读进程中逐份开档。对每份未改变字节的原件做两次测试，一次直接打印，一次先跳末页。每次从开档起共用 120 秒，包括分页、导出和关档。另做十次单因素对照。四个原输入和十份变体均通过 Open XML SDK 的四组检查，重新读取时逐一核对输入、脚本、阶段、超时文件名、退出状态、进程回收和成功写出的 PDF。退出码 3 表示结果已生成，但仍有失败。归档中保留 `timeout` 或 `disconnected` 及其所在阶段。打印成功的文件另有 `layout`，包含行号、缺失、重复和脚注。

```powershell
# $program 和 $parts 对应同一版本。每个版本使用新的输出目录。
python -B tests/office/stalled_prints.py $parts $new --program $program --dotnet $dotnet
python -B tests/office/stalled_prints.py $parts $new --verify
```

18 次实测中，14 次超时，1 次分页时连接中断，3 次打印完成但均漏行。下表中时长从各自的开档或分页阶段开始，不含启动时间。批量采集时多个隔离进程并行运行，不能据此推断单进程性能。

|版本和文件|直接打印|先跳末页|变体|
|---|---|---|---|
|26.8.3.1 · parallel-covered-edited|导出超时|分页 66.715 秒读到 8 页，随后导出超时|只取消内表表头重复后 35.379 秒完成，8 页，漏 6 行和 3 段注释。只取消外表或同时取消内外表重复时，均导出超时。|
|26.2.7.3 · parallel-covered-edited|导出超时|分页 64.594 秒读到 8 页，随后导出超时|上述三个变体均导出超时。|
|26.2.7.3 · parallel-multi-cross-covered-reverse|开档超时|开档后跳末页时连接中断，距开始开档 7.485 秒，应用子进程退出码为 0|只重排脚注定义后导出超时。只把引用编号从 13、21、7 改为 7、13、21 并同步定义中的 ID 后，0.547 秒完成，6 页，漏 35 行。|
|26.2.7.3 · parallel-reverse|导出超时|读到 5 页，随后导出超时|只重排定义后导出超时。按引用顺序重编号后 0.704 秒完成，6 页，漏 35 行且有重复行。|

变体不改变正文到脚注内容的对应关系。最后两份变体仍有脚注错序和脱页。不能用变体替换原文件做验收，也不能据此将卡住归因于单一选项。跟踪脚本分别记录首次异常和关闭失败，避免关档异常覆盖原始的连接错误。

#### 离线编号规则与地区对照

[整数规则表](../../crates/doc-engine/src/writer/numbering/spelling_data.rs)由 [number_spelling.py](number_spelling.py) 提取 ICU 78 的整数分支生成。内置数据缺少规则的 16 种语言采用 [CLDR 49 的 RBNF 文件](https://github.com/unicode-org/cldr/tree/release-49/common/rbnf)，仅在缺少数字序数组时继承 [root.xml](https://github.com/unicode-org/cldr/blob/release-49/common/rbnf/root.xml) 的数字规则。每个文件均先校验 SHA-256，原始规则由 ICU 解析。生成时丢弃文档格式不使用的小数、负数和大数拼写分支，合并相同规则，保留各地区的数字字形与分组符。运行时无需安装 ICU，也不解析文档提供的规则代码。

- 88 种语言的 544 个标签支持基数拼写和数字序数，其中 86 种语言的 539 个标签还支持全范围拼写序数。中文另走简繁规则，沿用“零”和“萬”的专门用例。已覆盖范围见[每组的标签清单](../../crates/export/tests/fixtures/writer-spelling.tsv)。
- `kl`、`kl-GL` 按[格陵兰语数词表](https://en.wiktionary.org/wiki/Module:number_list/data/kl)和[西格陵兰语语法](https://www.scribd.com/document/446492304/Vestgr%C3%B8nlandsk-grammatik)提供第 1 至 19 的序数，复合词用连字符。13 至 19 采用本地词形，丹麦语借词形式仍待核对。0 和 20 至 999,999 退回十进制。`lrc`、`lrc-IQ`、`lrc-IR` 暂无拼写序数。矩阵只统计完整范围，五个标签都保留基数和数字序数检查。
- [脚注重开测试](../../crates/export/tests/writer_citations.rs)检查同一节从 19 到 20 时只有第二个编号退回十进制，从 0 到 1 时只有第一个退回，两次连续退回只报一次。导入诊断与未分页导出使用相同的节、显式分页和实际编号，按节、脚注或尾注类型、语言记录第一次缺少词形的值。改回有词形的编号后，重开不再出现警告。混合语言样本另检查印尼语脚注、文档语言尾注及打印标号。
- 拒绝 ICU 回退到无关的系统语言。按 [CLDR 地区与文字映射](https://github.com/unicode-org/cldr/blob/release-49/common/supplemental/likelySubtags.xml) 判断省略文字代码的地区。`sr-ME` 使用拉丁字母，`sr-Cyrl-ME` 保留西里尔字母。`pa-PK` 与 `pa-Arab-PK` 使用沙木基文，`pa-Guru-PK` 使用古木基文。查找只在同一文字内从地区退回语言。显式文字优先，扩展或私用子标签不参与查找。例如 `zh-US` 采用“萬”，`zh-Hans-US` 采用“万”。`chr-Cher-US` 使用切罗基音节文字，`chr-Latn-US` 不借用这套规则。
- 规则表从 CLDR 49 生成，独立抽样程序用 ICU 的 `uloc_addLikelySubtags` 展开 15 个省略文字的地区标签，包括 `az-IQ`、`az-IR`、`az-RU`、`kk-AF`、`kk-CN`、`kk-IR`、`kk-MN`、`ky-CN`、`ky-TR`、`ms-CC`、`pa-PK`、`sr-ME`、`sr-RO`、`sr-TR`、`yue-CN`。这些别名只增加测试行，不复制运行时规则。
- 对照程序直接调用 ICU 格式器，不经生成表。每个标签检查 0 至 1,999，再对 2 至 999 的每个千位乘数检查余数 0、1、113、999。每行按整数和指定格式排列，`0` 表示基数拼写，`1` 表示拼写序数，`2` 表示数字序数。文本首字母大写，保留词间空白、软连字符和数字前缀。按制表符、UTF-8、LF 计算摘要。相同摘要共用一行，Rust 仍逐个标签核对，共 9,748,984 个标号。另以 999,999 核对各标签三种格式的上界支持状态，避免十进制回退恰好与期望文本相同而漏报。
- 韩语使用汉字数词规则，低于 50 时使用固有词序数。韩、土耳其、越南语另做 0 到 999,999 的全量验证，共 900 万个标号。数值上限、地区覆盖、扩展标签、引用语言、列表级别和 DOCX 重开另有独立断言。

[本地补充规则](ordinal_rules.py)在生成时由 ICU 展开，运行时沿用整数规则解释器。切罗基语、波斯语、亚美尼亚语、爱沙尼亚语、格鲁吉亚语、拉脱维亚语、新挪威语、马其顿语、爱尔兰语和阿尔巴尼亚语在所用 ICU 或 CLDR 数据中缺少拼写序数。生成器保留已有基数与数字序数，用 ICU 执行新增规则做抽样。若未来 ICU 自带这十种语言的序数规则，生成器会要求先复核重叠部分。波斯尼亚语两套文字共用本地词形规则。

- 富拉语 `ff-Adlm` 与 12 个地区标签采用所用 ICU 78 富拉语的词汇和计数方式，按[阿德拉姆字母与记号表](https://loc.gov/catdir/cpso/romanization/adlam-script-fula-language.pdf)转换。区分双辅音、长元音和 goʼo 中分开的两个元音。数字使用 U+1E950 至 U+1E959，千位分隔符使用 U+2E41，沿用富拉语数字序数的句点。独立程序用完整词形和三位分组核对 0 至 999,999 的 300 万个标号。列表和脚注切换拉丁与阿德拉姆文字后重开，检查非 BMP 字符和组合标记。此处只验证文字转换，[Pular 教材](https://jangadlam.org/learn/?lang=en)中 20、百位和千位等部分词形与 ICU 不同，地区用词和 Word 实际排版仍待实机核对。
- 印地语 `hi-Latn` 和 `hi-Latn-IN` 使用 [CLDR 的天城文转写](https://cldr.unicode.org/index/cldr-spec/transliteration-guidelines)。生成时只转换规则里的文字。抽样时先由 ICU 原生印地语格式器生成完整标号，再转写整串。独立对照用拉丁词表按十万、千、百和余数拆分，覆盖 0 至 999,999 的 300 万个标号。书面转写保留固有元音、变音符号和分隔撇号，仍待 Word 核对。数字序数沿用印度式分组，在无符号 32 位上界按 [CLDR 49](https://github.com/unicode-org/cldr/blob/release-49/common/supplemental/ordinals.xml#L140-L146) 核对词尾。ICU 78 给 4,294,967,295 选用了 1 的词尾，实测 4,294,967,290 和 4,294,967,294 也分别用了 6 和 2 的词尾，三者应使用普通词尾。
- 旁遮普语按 [CLDR 49](https://github.com/unicode-org/cldr/blob/release-49/common/rbnf/pa.xml) 的阳性单数规则处理序数，只在末词使用序数词干。51,100 的千位乘数保留 ਇਕਵੰਜਾ 或 اکونجا。沙木基文数词参考[双文字数词对照](https://www.omniglot.com/language/numbers/punjabi.htm)及[西旁遮普语序数](https://mova.elamur.ai/free/en/docs/languages/indo-aryan/inc-x-punjabi/pnb/10-pronouns-determiners-and-numerals/)，数字序数使用 [arabext](https://github.com/unicode-org/cldr/blob/release-49/common/main/pa_Arab.xml#L219) 和 3、2、2 分组。两套文字共核对 600 万个标号。对照程序共用基础数词表，独立拆分十万、千、百及余数，逐词核对序数变化与数字格式。沙木基文地区拼写、序数词干和双向排版仍待母语审校与 Word 实机复核。
- 哈萨克语两套文字按[正字法说明](https://old.emle.kz/articles/20)修正 ICU 78 的第四十，写作 Қырқыншы。140 同样收缩，41 中的 Қырық 保持原形。阿拉伯文字按 [CLDR 49 字符表](https://github.com/unicode-org/cldr/blob/release-49/common/main/kk_Arab.xml#L1321)使用 U+0621，参照[数词及数字序数实例](https://abai.kz/tt/post/97398)区分 `-ءشى` 和 `-شى`。独立对照从 ICU 原生输出逐词转写，核对 0 至 999,999 的两套文字、三种格式，共 600 万个标号。数字分组按 ICU 的 `kk-Arab` 使用逗号，`kk-Cyrl` 使用不换行空格。地区拼写与双向排版仍待 Word 核对。
- 吉尔吉斯语沿用 ICU 78 西里尔基数的分词，按[语法对照表](https://farabi.university/storage/book/3009801265672075e34bdea638273475_qyrgyz.pdf#page=184)用 Миңинчи 表示第一千。数字序数按[正字法第 88 条](https://orfo.el-sozduk.kg/grammatika/88-irettik-san-tsifra-arkyluu-berilgende/)在数字后加连字符，千位保留不换行空格。拉丁字母采用 [BGN/PCGN 转写表](https://assets.publishing.service.gov.uk/media/621caa11e90e0710c30a4706/ROMANIZATION_KYRGYZ_Feb22_9_.pdf)中 ы 写作 ï 的变体，区分 й 和 ы。该表用于地名，应用于编号是项目选择，仍待 Word 实机核对。阿拉伯文字按[吉尔吉斯语元音和字母对照](https://en.wikipedia.org/wiki/Kyrgyz_alphabets#Correspondence_chart)处理。前后元音决定 ك/ق、گ/ع，在“一”和“千”的首个 и 上标 hamza。按地区推断时 `ky-CN` 使用阿拉伯文字，`ky-TR` 使用拉丁字母。数字序数沿用西里尔文字的分组和连字符，地区拼写与双向排版仍待 Word 核对。独立对照从原始 ICU 基数逐词查表，只替换最后一个词的序数形式，三套文字各检查 0 至 999,999 的三种标号，共 900 万个。
- 马来语爪夷文按[基数和序数表](https://rumikejawi.com/nombor-jawi/)与[马来西亚语文出版局词典](https://prpm.dbp.gov.my/cari1?keyword=kelima-lima)处理词首变化，复合序数只调整首词。独立程序按 ICU 拉丁字母基数分词，再按单独的词表检查 0 至 999,999 的 300 万个标号。列表和脚注重开覆盖 `ms-Arab-MY`、`ms-CC` 以及显式指定拉丁文字的 `ms-Latn-CC`。零序数暂按前缀加零处理，数字序数使用 ک- 和西式数字，实际字形和双向显示顺序仍待 Word 核对。
- 阿塞拜疆语的阿拉伯文字按[南阿塞拜疆语数词和序数](https://mova.elamur.ai/free/en/docs/languages/turkic/az/azb/12-pronouns-determiners-numerals/)选用一套拼写，在转换词干前按元音和谐确定词尾。按 [CLDR 49](https://github.com/unicode-org/cldr/blob/release-49/common/main/az_Arab.xml#L184) 固定扩展阿拉伯数字，使用 U+066C 分组。独立词表覆盖 0 至 999,999 的 300 万个标号。数字序数沿用缩写词尾和连字符，地区拼写及双向排版仍待 Word 核对。
- 阿塞拜疆语三套文字共用数词结构，按[字母对照表](https://assets.publishing.service.gov.uk/media/6329af69d3bf7f75cce70557/TABLE_OF_CORRESPONDENCES_FOR_AZERBAIJANI_-_with_examples.pdf)转换。按[数词表](https://multikulturalizm.gov.az/storage/Kitablar%20Azerbaycan%20dili/Az-Tatar_LUGET_fin____2bc396.pdf#page=110)和[序数拼写对照](https://azerbaycandili.az/Vocabularies/Download/12019/Azerbaycan_dilinin_eks_elifba_lugeti.pdf#page=186)选用 Yüz、Min、Altmış、Səksən 和 Mininci。数字序数按末词元音选择 -cı、-ci、-cu 或 -cü。整百和整千分别检查 200-cü 和 2.000-ci，按 [ICU 的整倍数规则](https://github.com/unicode-org/icu/blob/release-78.1/icu4c/source/i18n/nfrule.cpp#L832)处理只有一个取余操作的分支。另用独立的拉丁与西里尔词表分别核对 0 至 999,999 的基数、拼写序数和数字序数，合计 600 万个标号。
- 切罗基语按[语法教材第 41 页](https://cherokeenationdictionary.net/pdf/cherokee_grammar.pdf#page=41)选取独立的 ᎢᎬᏱ 和复合末位的 ᏌᏊᎯᏁ，区分 8、9 的词干变化和 11 至 19 的特殊词尾。沿用 ICU 基数的大小写与分词，整百、整千按一般规则添加 Ꮑ。零暂用基数，需在 Word 核对。
- 法罗语按[法罗语语言委员会](https://www.malrad.fo/mangan-spurt)的写法，将百以内个位在前的复合数连写。按 [Lockwood 语法书第 59 至 60 节](https://theswissbay.ch/pdf/Books/Linguistics/Mega%20linguistics%20pack/Indo-European/Germanic/Faroese%20Grammar%2C%20An%20Overview%20of%20%28Lockwood%29.pdf#page=53)区分 102（Hundrandi og annar）和 121（Hundrað einogtjúgundi）。千位参照百位处理，零序数暂用 Null，两项仍待 Word 核对。
- 威尔士语按[威尔士国家学院词典的十进制列](https://www.geiriadurffrangeg.cymru/Home/Numbers)生成基数、拼写序数和数字序数，独立标号选择阳性。1 和 2 单用时与复合数的末位不同。整十区分 degfed 和 ddegfed，200、300、600 的百位分别取 ganfed、chanfed、chanfed。按[语法书的数词章节](https://www.kimkat.org/amryw/1_gramadeg/gramadeg_jmj_1921_elementary_welsh_grammar_rhan-1_0240e.htm)在千位使用阴性乘数。数字序数保留千位分组。词典未列出零的序数，暂用 Dim 和 0，需在 Word 中确认。
- 爱尔兰语采用[爱尔兰议会语法标准第 9.5 节](https://data.oireachtas.ie/ie/oireachtas/caighdeanOifigiul/2017/2017-08-03_an-caighdean-oifigiuil-2017_en.pdf#page=188)的带冠词形式。单独的第一用 An chéad，复合词末位的一用 aonú，第二选用 dóú。21 在十位前拼写个位，131 先拼写百位和十位。保留千位乘数引起的辅音变化。零暂用 Náid，需 Word 核对。
- 北萨米语以[特罗姆瑟大学课程数词表](https://kursa.oahpa.no/avkkalas-dajaldagat/logut/)为准。整十和十几的序数以 logát 收尾，21 的十位沿用基数，个位取不规则序数。百和千的乘数为一时省略 okta。词内沿用 ICU 的软连字符，千与余数之间留空格，可对照[萨米议会的年份用例](https://sametinget.no/politihkka/sartnit-ja-sahkavuorut/samiid-vuorka-davviriid-avvudeapmi-karasjogas-skabmamanu-24-b-2022.22943.aspx)。课程表没有给零列出序数，选用基数 Nolla，仍需 Word 复核。
- 冰岛语的基数和序数按[冰岛语数词表](https://arnastofnun.is/sites/default/files/2025-09/Isl%20gramm%20VO%20-%20V.%205.1%20%28Opt.%29.pdf#page=93)使用阳性词尾、百位与千位前的中性乘数。复合序数按[语言研究所的变格说明](https://malfar.arnastofnun.is/greinar//flokkur/1/sida/1)区分余数 1 至 19 与后续整十。119 的百位和末位均变格，120 仅末尾变格。按[正字法](https://ritreglur.arnastofnun.is/?vefir_valmynd=malid.is)分写数词。零的序数选用 [Núllti](https://deis.dict.cc/?s=n%C3%BAllti)。基数也修正 ICU 78 将七写为 sjó、复数百位未变格和多余连接词的问题。数字序数仍取自 ICU。
- 阿尔巴尼亚语采用[阳性序数形式](https://static.zanichelli.it/catalogo/assets/a07.9788808064493.pdf#page=19)，冠词只出现一次。数字一单独使用时与复合词末尾写法不同。[31 的词形](https://www.fondazioneuniversitariasolano.it/wp-content/uploads/2018/06/MANUALE-DI-LINGUA-ALBANESE.pdf#page=49)还要求去掉连接词前的 ë。对零，词典没有列出序数，当前选用基数 Zero，仍需 Word 核对。
- 波斯尼亚语按[正字法第 326、327、333、334 条](https://www.bih.fi/pub/pdf/Pravopis_bosanskog_jezika.pdf#page=82)处理百位写法和复合数，按[双文字字母表](https://www.mcp.gov.ba/attachments/bs_Migrirani_dokumenti/Sektori/Obrazovanje/Dopunska_nastava/Udzbenik5-9.pdf#page=139)生成西里尔字母形式。替换原有拉丁字母规则中的千位乘数与词形，保留数字序数的句点。整千序数按[已有两千的用例](https://avaz.ba/sport/nogomet/787972/najnevjerovatniji-statisticki-podaci-iz-prethodnih-mundijala)将末词与 `hiljaditi` 连写。推广到复合乘数是实现选择，仍需母语和 Word 实机复核。
- 波斯语选用[后置短式](https://openbooks.lib.msu.edu/persian/open/download?type=pdf#page=73)。只改变最后一项，第三用特殊词干，第三十在词尾前保留 U+200C。伊朗和阿富汗的三百继续分别沿用当地基数写法。
- 亚美尼亚语区分[独立的前四个序数](https://haygirk.nla.am/upload/1941-/arevelahayeren_2007.pdf#page=156)与[复合词中的末位](https://haygirk.nla.am/upload/1512-1940/1901-1940/inqnusucich1913.pdf#page=126)。末位九变换词干，千位乘数保持基数，保留软连字符。
- 爱沙尼亚语采用[爱沙尼亚语言研究所的复合数拼写规则](https://teatmik.eki.ee/teatmik/arvsonade-kokku-ja-lahkukirjutamine/)，以属格构造非末尾的组成部分。核对[第零](https://sonaveeb.ee/search/unif/est%2Ceng%2Crus/eki/nullis/1/est)和[跨百、千的例词](https://eki.ee/wp-content/uploads/2024/03/Oigekirjutuse-napunaiteid.pdf#page=47)。
- 格鲁吉亚语以[格鲁吉亚国家图书馆收录的语法资料](https://dspace.nplg.gov.ge/bitstream/1234/400421/1/Qartuli_Metyvelebis_Kultura_2008.pdf#page=115)和[整千、复合数例词](https://georgian.se/kartuli/GeoGrammar/03Numerals/Numerals.html)为依据。第一独用特殊形式。整千把词缀加在整体上，其他复合数只改变末项。保留二十进制的除数，避免把 30 拼成 20。在序数和它的千位乘数中使用 თვრამეტი 的词干，保留 ICU 78 原有的独立基数输出。零选用 ნულოვანი。与其他语言一致，首字母按 Unicode 大写，保留软连字符。
- 拉脱维亚语用[拉脱维亚大学语法书](https://www.apgads.lu.lv/fileadmin/user_upload/lu_portal/apgads/izdevumi/2021/Latvian_Grammar-2021.pdf#page=173)的阳性单数定式。零没有同义的序数形式，依照[拉脱维亚语语言咨询](https://www.valodaskonsultacijas.lv/lv/questions/547)采用属格 Nulles。对 10,000 以上的整千及带余数的千位分别验证乘数。
- 马其顿语按[马其顿语语法表](https://drmj.manu.edu.mk/wp-content/uploads/2022/11/Makedonska-gramatika_Mares.pdf#page=53)采用阳性短式，只改变复合序数的最后一个词。千位乘数用阴性，区分以 1 和以 11 结尾的乘数。第零选用 нулти。独立对照按三个十进制位拆词后再处理词尾与连词。
- 新挪威语按[新挪威语教育中心的序数表](https://nynorsksenteret.no/uploads/documents/Adjektiv.pdf#page=4)选用第一种写法 første。整百、整千分别用 [hundrede](https://ordbokene.no/nn/hundrede) 和 [tusende](https://ordbokene.no/nn/tusende)。千位后余数小于百时加 og，百位与后续两位之间也用 [og](https://www.ntnu.edu/now2/4/yc)。第零选用 Nullte。

[独立对照程序](ordinal_reference.py)对波斯语两个地区、亚美尼亚语和拉脱维亚语只向 ICU 请求完整基数，再按词尾处理。爱沙尼亚语按三个十进制位一组组合。格鲁吉亚语分别计算百位、二十的倍数和余数。新挪威语只向 ICU 取千位乘数的基数。阿尔巴尼亚语从完整基数串按连接词拆分，再处理末词并连写。爱尔兰语从 ICU 给出的完整基数中区分末尾单位、十几、整十、整百和整千，再按冠词调整开头。切罗基语从 ICU 完整基数的最后一个词推导词尾。十一组分别检查 0 至 999,999，共 1,100 万个序数。波斯尼亚语按三位分组，独立计算千位变格，对最终词串做文字转换，拉丁和西里尔字母各对照 100 万个基数和 100 万个序数。冰岛语先按位拆分，最后组合各组并插入连接词，另核对 100 万个基数和 100 万个序数。北萨米语按千位组和余数组独立拆位，检查两种拼写各 100 万个。法罗语按三位数组合，独立检查 100 万个基数与 100 万个序数。波斯尼亚语、冰岛语、北萨米语与法罗语的摘要按数值、基数、序数排列，前十一组摘要只包含数值和序数文本，使用相同的制表符与换行约定。威尔士语独立按千位和余数拆分，将基数、拼写序数与数字序数依次写入同一行，核对 300 万个标号。此对照验证拼写规则，不代表 Word 已通过实机验收。

新增的孟加拉语、巴什基尔语、楚瓦什语、卡纳达语、马拉雅拉姆语、马拉地语、奥里亚语、旁遮普语、泰卢固语、乌尔都语，及补全拼写序数的捷克语、马耳他语、罗马尼亚语、斯洛伐克语和斯洛文尼亚语，均通过列表级别与段落标记语言的 DOCX 重开检查。原始文件校验对照在每个 XML 末尾追加一个空格，18 份均拒绝，含地区与文字映射。

在 Windows 上使用 LibreOffice 携带的 ICU 78。将 `$rules` 设为 CLDR release-49 的 `common/rbnf` 目录，保留同版本的 `common/supplemental/likelySubtags.xml`。单独收集 XML 时也可将该文件与编号规则放在同一目录。按原始字节保留 XML 和换行符。重建两份数据后应与受控文件逐字节一致。单地区加 `--rows` 可定位不同的词。数字序数按地区保留分组与词尾，测试覆盖西班牙和墨西哥的标点顺序、阿拉伯数字字形、印度分组和阿塞拜疆语的四种和谐词尾。

```powershell
$program = "$env:ProgramFiles\LibreOffice\program"
python -B tests/office/number_spelling.py $program all --rules $rules --generate "$out/spelling_data.rs"
python -B tests/office/number_spelling.py $program all --rules $rules --matrix "$out/writer-spelling.tsv"
git diff --no-index -- crates/doc-engine/src/writer/numbering/spelling_data.rs "$out/spelling_data.rs"
git diff --no-index -- crates/export/tests/fixtures/writer-spelling.tsv "$out/writer-spelling.tsv"
python -B tests/office/ordinal_reference.py $program --rules $rules
cargo test --locked -p syntra-export --test writer_citations exhaustive_ordinal_supplements -- --ignored
python -B tests/office/number_spelling.py $program hi-IN --rows "$out/hi-IN.tsv"
foreach ($locale in 'ko-KR','ko-KP','tr-TR','tr-CY','vi-VN') {
    python -B tests/office/number_spelling.py $program $locale --full
}
cargo test --locked -p syntra-export --test writer_citations --test docx_typography_regressions
cargo test --locked -p syntra-export --test writer_citations exhaustive_spelling -- --ignored
```

LibreOffice Writer 26.8.3.1 对同一份 Chromium 下载件做了六次独立导出，每份 PDF 都只有一页，正文引用和注释正文两组结果一致。每次使用全新的 `-env:UserInstallation`，在 `user/registrymodifications.xcu` 的 `/org.openoffice.Setup/L10N` 中改变 `ooSetupSystemLocale`。对照组再将 `/org.openoffice.Linguistic/General` 的 `DefaultLocale` 指定为法语。逐一运行 `python -B crates/export/tests/writer_citations.py --native words citations-words.pdf`，六份都未达到混合语言预期。

|区域设置|默认文字语言覆盖|三个实际标记|
|---|---|---|
|本机默认（中文）|无|第四、二、第五|
|`fr-FR`|无|Quatrième、Deux、Cinquième|
|`en-US`|无或 `fr-FR`|Fourth、Two、Fifth|
|`es-MX`|无或 `fr-FR`|Cuarto、Dos、Quinto|

将下载的编号变体及浮图件放入独立目录，在独占的 Microsoft Word 测试机上逐一核验正文位置、图片、链接、起始值和 Word 导出的 PDF。JSONL 保存输入和 PDF 摘要。

```powershell
foreach ($variant in 'symbols', 'custom', 'words', 'regional', 'portuguese', 'ukrainian', 'czech', 'bengali', 'floating') {
    ./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern "citations-$variant.docx"
}
```

在 Windows 的 LibreOffice Writer 26.8.3.1 中，用同一份编辑件改变脚注 ID 并同步更新定义。用 UNO 读回注释正文和锚点前后各一个字符，第一条应位于 ! 和 A 之间，第二条应位于 e 和 T 之间。

|正文引用的 ID 顺序|定义顺序|Writer 读到的对应关系|
|---|---|---|
|9、3|顺序和逆序分别测试|两条对调|
|2、1|顺序|两条对调|
|3、9 或 0、1|顺序|正确|
|1、2|顺序和逆序分别测试|正确|

导出时按正文阅读顺序为脚注和尾注各自分配从 1 开始的部件 ID。`citations.source_anchor_differences` 记录独立原件在 Writer 中的差异。编辑件要求引用位置、两类正文和自动编号全部正确。25 项包内反例检查引用、定义、格式、编号、图片及部件关系。汇总分别对调 UNO 记录中的脚注正文和 PDF 中的外链目标，要求检出文字与锚点或链接位置的错配。浏览器用例 `Writer inline notes` 在正文引用前插入感叹号，重载、导出并重新上传，通过悬停和键盘焦点打开预览，核对替代文本和 40 × 32 像素的显示区域，最后核对 PDF 的正文标号、注释顺序、文字样式和链接热区。服务器和 LibreOffice 的 PDF 都逐图检查图片相对文字的位置、30 × 24 磅的可见区域以及裁剪内外的像素。用白色遮盖脚注图片应导致检查失败。服务器 PDF 把脚注放在引用页底，尾注列于正文之后。HTML 下载件仍在文末按类别分组。

汇总的 `citations` 部分记录 PDF 实际使用的字体、字号、颜色、页码和文字边界。Windows 上的 Chrome 打印件与 LibreOffice Writer 26.8.3.1 的编辑件均为一页，首段 First 的字体为 Georgia-Bold。Chrome 的两条链接使用 Arial-ItalicMT，Writer 使用 Calibri-Italic。按运行环境记录实际字体，检查粗体、斜体、字号关系和文字颜色。

在装有 Microsoft Word 的独立桌面可运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern '*citations*.docx'`，比较原件和编辑件。脚本按引用前后字符核对两条脚注与一条尾注，检查正文、链接和起始编号。尚未取得 Word 实机结果。

### DOCX 脚注与自然分页

`writer_pagination.py` 还生成独立的 `page-notes.docx`。样本有 58 个固定行高为 16 磅的段落，未插入分页符。纸张为 432 × 360 磅，上边距 36 磅，下边距 40 磅。每页可用高度 284 磅。脚注设置 `eachPage` 和 `numStart=5`。ECMA-376 第 1 部分第 17.11.19 和 17.11.20 节规定重启后使用指定的起始值。删除前六段、另存并重新导入得到 `moved-notes.docx`。表中为正文标签范围和脚注正文后缀，均从 00 开始。

|页|原件正文|脚注|删段重开后的正文|脚注|
|---|---|---|---|---|
|1|00–14|02、11|06–20|11、15|
|2|15–29|15、26|21–36|26|
|3|30–46|无|37–52|49|
|4|47–57|49、54|53–57|54|

服务器先打印带测量链接的临时版面，核对每个引用所在页和脚注折行后的实际高度。普通短段落、可整组排入一页的表格和[可拆分的文字行与合并行组](#文字行与合并行组中的脚注)逐页分配脚注空间。多栏正文按栏宽测量，见[多栏正文与长脚注](#多栏正文与长脚注)。纸张和边距相同的单栏连续节共用本页已排正文的高度和脚注空间。脚注按节重启时使用节序号，按页重启时使用实测页序号。另页分节与手动分页会结束前页的行组、标题跟随和续注合排，下一页按该节的实际纸张方向与边距重新计算。[超长正文与脚注](#超长正文与脚注)按实际折行分配空间。[万段文档与表后续注](#万段文档与表后续注)继续逐页分配脚注。[竖排多栏](#竖排多栏与逐页脚注)根据每页脚注的高度重新计算栏位。无法分行测量的超高段落或行组仍可能按节预留空间，使脚注少的页多留空白。多次打印共用渲染截止时间，最多进行十二轮测量。拒绝无法容纳或无法稳定排版的脚注，不交付测量稿。单个正文块同页的脚注放不下时，由浏览器按实际行高续排。普通段落脚注的末页通过字形内的临时测量点定位。按原段落、文字片段和 UTF-8 边界分别渲染两部分，只编号一次。末页先放得下的正文，页底依次放续注和本页新脚注。每条注释最多测量 2,048 个候选点，探针总数达到 12,000 时停止添加候选点。如果下一段也有长脚注，且上一条续注、本页正文、分隔线和注释首行有足够空间，就把续注放在新脚注上方。等行距文本按测得的行位置推算后续断点，再实测高度。混合行距、多个文字片段等情况由浏览器重新断行。如果中间有独立短脚注、空间不足或找不到可用断点，则换页。按节预留时，跨页表格和分栏中的引用仍可能早于注释起始页。

`pagination.json` 按页记录范围、显示编号和脚注位置。检查行距、引用热区、跳转页、底边距、正文与脚注不重叠，以及每页第一条新引用从该节指定编号开始。重复表头的编号沿用首次出现时的值。反例分别把引用指向另一页、将图文和链接同时上移 10 磅、把第二页的首个编号换成 7。`schema.pagination` 对短脚注、长脚注、跨页表格、混排标题、浮图、奇偶页分节、页码域组合、数字格式、嵌套条件、算术公式和公式数字格式共 127 份分页文档检查四组 SDK 规则。

#### 并排内表的纵向合并与脚注

[15 份样本](probe_nested_merges.py)在外表左格嵌入一张内表。两份把 40 行文字放在同一个单元格里，九份是单行多格，四份的第一列为连续蓝色的纵向合并格。外表右格最多有 26 个独立段落，内表后有一段 End，外表后有 34 行正文。每行 16 磅，可用页高 284 磅。仅在完整行组、表头、末段和脚注超过空白页时，才从有独立内容的行开始拆分。没有独立内容的行跟随前一行。续页延续底色，Key 只出现一次。

|样本|Syntra 按页的内表数据行数|检查重点|
|---|---|---|
|`text`、`paragraph`|15、16、9|40 段与一段中 39 次换行的逐页文字、尺寸与像素一致。|
|`two`、`reverse`|15、16、9|一格仅一段，另一格 40 段。左右互换后短列只出现一次，后续无脚注页恢复 17 行。|
|`pair`、`pair-paragraph`、`right`|15、16、9|相邻格 27 段。互换左右列时按实际列宽核对位置。多段与单段换行的输出逐页一致。|
|`triple`|15、16、9|三格分别为 40、27、20 段，后两格在第二页分别还有 12 段和 5 段。|
|`wide`|15、16、17、4|带注列在第三页结束，另一列排至第四页。End 只在最后一列结束后出现一次，同页接 12 行正文。|
|`header`|14、14、12|两列表头在前三页分别出现一次。共五页。|
|`owners`|15、16、9|左右两格都有引用。首页按行序跳转到第 1 和第 3 条定义，第二页首条引用跳转到第 2 条定义并从 5 起编。|
|`tall`|15、16、9|第三页还有 End 和七行正文，下一页恢复 17 行。|
|`repeat`|14、14、12|每页都有 Head 和 Value。三条脚注分属前三页，各从 5 起编。全文五页。|
|`tight`|14、1|末行带第三条脚注。引用和脚注同移到第二页，按 5 重新编号。|
|`fit`|0、11|前九行占用第一页，能放在新页的行组整体换页。|

逐行检查底色、文字、坐标和标号，核对引用热区和目标。分别对 Syntra 与 LibreOffice 的原件和另存件做逐页像素对比。旧导出器只在起始格写入底色，LibreOffice 的 `tall` 和 `repeat` 另存件各有 25 行变白，`fit` 有 5 行变白。现在每个续格都带底色。九个 PDF 反例覆盖续页底色、内外列文字、第三列、表后段落、重复表头、脚注和两种链接错指。十个 DOCX 反例覆盖续格底色、重启合并、重复表头、行内和跨格引用、段落与换行、交换列、删除第三列文字及表后段落。

LibreOffice 26.8.3.1 在 15 组中都从 1 起编。除 `tight` 的引用都在第一页以外，其余 14 组均跨页未重新编号。`repeat`、`header` 的第二条和 `tight` 的第三条引用留在首页，注释移到第二页。`owners` 的 Peer14 位于首页，其注释在第二页编号为 2，且排在编号 3 下方。`fit` 的 11 行被分成 6 行和 5 行。检查器单独记录这些差异，Syntra 和 Word 要求引用与脚注同页。

30 份 DOCX 通过 Open XML SDK 检查。Syntra 共输出 148 页，原件与另存件逐页一致。修复前 `repeat` 和 `header` 额外多出一页，`tall`、`text` 和 `paragraph` 的第二页只排 15 行数据，`tight` 第二页只排 12 行后续正文。`fit` 作为整组合排的对照，在修复前后均通过。

Word 脚本先读取外表范围中的文字、段落、手动换行和三个脚注标记，再打印并逐页核对。预期内容由样本清单生成，另从 DOCX 解包独立核对。已通过 6 组模拟范围与 24 个错误对照，使用 30 份参考 PDF 回放检查入口，未完成实际 Word 验收。

`run_checks.py --phase pages` 使用 `nested-merges` 子目录。独立执行时用一个尚未创建的目录。

```powershell
python -B tests/office/probe_nested_merges.py $out --soffice $soffice --dotnet $dotnet
python -B tests/office/probe_nested_merges.py $out --verify
./e2e/tests/check-office-native.ps1 -Folder $out -WriterNestedMerges
```

#### 万段文档与表后续注

[四组样本](probe_large_notes.py)使用 432 × 1584 磅纸张，四边各留 36 磅。可用高度为 1512 磅，正文固定 15 磅行距。无脚注、一条短注和两条短注时分别能排 100、99、98 行。所有样本都要求脚注按页从 5 起编。

|样本|输入|Syntra 打印结果|
|---|---|---|
|`boundary`、`beyond`|10,000 和 10,001 个独立段落|均为 101 页。第一页 98 行，随后 97 页各 100 行，接着两页各 99 行，末页分别 4 和 5 行。|
|`grid`|3,400 行，每行一个单元格，格内两段|69 页。首尾各为 98 和 4 行，第 67、68 页各 99 行。原先把行和段落累加成 10,200，导致整节预留。|
|`continued`|同一张表后接 140 段正文。表后首段引用 180 段长脚注|71 页。第 69 页排表尾两行、引用段和 132 段脚注。第 70 页排 64 行正文及 48 段续注。末页 75 行。|

临时 PDF 只需要测量链接，生成时省去正文的结构标签。交付件逐份检查结构树和引用链接。普通独立段落每批最多测量 256 个，遇到换页、换栏、分节、跟随链、浮图或注释即停止合批。超高段落单独测量实际折行。续注断点独立计数，每条脚注最多 2,048 个标记，每轮共 12,000 个。前方表格的分页发生变化时，按引用段的新位置重新测量断点。原有的文档、PDF 对象数、页数和打印时限仍然生效。

八份原件和重开件通过四组 SDK 检查，Syntra 共输出 684 页，累计打印 28 次。核对每行标签、位置、脚注归属、链接、续注首尾以及原件与重开件的逐页文字和像素。四个 PDF 反例分别插入空白页、调换页序、移除结构树和删除一段续注。四个 DOCX 反例分别越过纸高上限、删掉最后一段、跨单元格移动段落和移动长脚注引用。

LibreOffice 26.8.3.1 的八份输出均从 1 起编。两份 `continued` 均为 831 页，第 3 至 827 页每页只排 8 行，第 828 和 829 页分别排 105 和 75 段脚注。其余三组页数和每页正文行数与 Syntra 相同。仅在该外部读取器的结果中记录这两种偏差。

`run_checks.py --phase pages` 写入 `large-notes` 子目录。默认在 `deferred_readers` 标明暂缓 LibreOffice 的 `continued`，仍验证该样本的 Syntra 输出和 SDK 结果。下列命令把这组转换也纳入检查，每份使用独立配置，限时 300 秒。Word 检查器已用 8 份参考 PDF 回放，仍需实际 Word 导出。

```powershell
python -B tests/office/probe_large_notes.py $out --soffice $soffice --dotnet $dotnet --slow-reader all
python -B tests/office/probe_large_notes.py $out --verify --slow-reader all
./e2e/tests/check-office-native.ps1 -Folder $out -WriterLargeNotes
```

#### 文字行与合并行组中的脚注

[19 组对照](probe_row_groups.py)使用 432 × 360 磅纸张、284 磅正文区和 16 磅行距。正文没有手动分页。每页分别有 0、1、2、3 条短注时，可容纳 17、16、15、14 行。表后另有 34 段无注文字，用来检查是否错误沿用了前页的脚注空间。

|样本|Syntra 每页正文行数|检查重点|
|---|---|---|
|`text`、`parallel`、`kept`|15、16、17、17、9|40 段文字同属一个表格行。右格另有 26 段时，先排 15 段，续页排完余下的 11 段。即使设置禁止拆行，整行超过整页时也能续排。|
|`pair`|15、16、17、17、9|将并排文字分成两个物理行。第一行的两个单元格各有 20 段，禁止拆行。第二行分别有 20 段和 6 段，允许拆行。第一行被迫拆分后，第二行的分组必须仍与各自的原文对应。|
|`fit`|9、14、17、14|前文 9 行。禁止拆行的 11 段及三条脚注一起移至第二页。|
|`free`|15、16、17、6|仅取消禁止拆行，第一页利用剩余空间排入 6 段表内文字。|
|`critical`、`kept-critical`、`merge`|14、16、17、2|15 行文字单独能排在一页，加三条脚注就会超高。第三个引用和脚注都应在第二页，按页重新从 5 编号。纵向合并的左格 Key 只能出现一次。|
|`chain`、`chain-pair`|15、16、17、17、9|40 段中前 39 段设置 `keepNext`。并排样本同时禁止拆行，右格有 26 段。|
|`chain-fit`、`chain-critical`|分别为 9、14、17、14 和 14、16、17、2|11 段短链保持完整，15 段加脚注超高时允许拆分。|
|`chain-mixed`|15、15、17、17、10|前 20 段超高。Row30 到 Row33 组成另一条短链，整组移至第三页。|
|`paragraph`、`paragraph-wrap`、`paragraph-pair`、`paragraph-both`|15、16、17、17、9|左格只有一个段落，分别测试 39 个手动换行、按列宽自动折行、右格 26 段和右格单段 26 行。|
|`paragraph-critical`|13、16、17、3|单段落跨页时首尾各保留至少两行。第 14 和 15 行与第三条脚注一起移至第二页。|

按实际单元格宽度测量跟随链。链高加表头、内边距和本组脚注超过整页时，先在段间寻找断点。单段仍然超高才测量浏览器的折行位置。各列按实测高度分别推进。同一行里只要每列都前进一组，就复用当前测量。禁止拆行的短行仍然整体移页，精确行高不变。并排内表超高合并格的按行拆分见[纵向合并与脚注](#并排内表的纵向合并与脚注)。单行多格内表按每格实际高度独立换页，保留已排完的空单元格。表头只在内表有内容的页上重复，最后一段按所有仍在排版的单元格的最大高度定位。

修改前的七组跟随链与单段落样本仅 `chain-fit` 符合预期。其余样本无注页仍只容纳 14 或 15 行。LibreOffice 26.8.3.1 在全部 38 份 DOCX 中从 1 开始编号，五组临界样本的第三条脚注与引用脱页。`chain`、`chain-mixed`、`paragraph`、`paragraph-wrap` 和 `paragraph-both` 在第二页沿用编号 3。`chain-mixed` 的短链被拆开。只在 LibreOffice 输出中单列这些差异。两端均要求原件和重开件逐页文字、尺寸及像素相同。

19 组原件与重开件共 38 份 DOCX，按 Office 2016、2019、2021 和 Microsoft 365 的 SDK 规则分别检查。Syntra 生成 174 页，共排版 176 次，各样本上限为 3 至 7 轮。七项包内反例覆盖移列、禁止拆行、行高、两种脚注错位、跟随属性和手动换行。五项 PDF 反例分别删除右侧行、修改脚注链接目标、删除脚注正文、下移续页和交换页序。

`run_checks.py --phase pages` 将结果写入 `row-groups`。单独检查时，`$out` 是尚未创建的输出目录。离线重放核对原件、另存件、SDK 结果、打印日志、脚注归属、链接和损坏的 PDF。SDK 检查按测试输入的来源识别损坏文件。合法的单段落样本和打乱段落属性顺序的反例都叫 `paragraph.docx`，交换两者的验证角色必须失败。Word 入口另外检查禁止拆行的单行样本、段落数、手动换行及每段的跟随属性。结构模拟和参考 PDF 回放不能替代 Word 实机测试。

```powershell
python -B tests/office/probe_row_groups.py $out --soffice $soffice --dotnet $dotnet
python -B tests/office/probe_row_groups.py $out --verify
./e2e/tests/check-office-native.ps1 -Folder $out -WriterRowGroups
```


`continued.docx` 按 21、13、7 引用三条脚注，定义顺序相反。第一条有 43 段，第二条在一段内放了 330 个标记，最后一条是短注。删除开头六段、另存并重开得到 `continued-edited.docx`。核对每个标记仅出现一次、顺序正确、页间连续且不越界。每处引用链接须指向同页对应的首段。按词框检查渲染像素，防止能提取文字却看不到续注。反例删除整页续注、复制续注页、用白色矩形遮住末词、将引用指向下一页或只下移共页正文。在 `crowded.docx` 的 PDF 中去掉多出的两段文字，保留原有分页，得到文字、编号、链接正确但换页过早的反例。要求以 `detached-long-note` 检出。

Windows Chrome 测得以下结果。检查共页关系、边距、文字顺序和链接目的地，其他字体可能改变页数。

|样本|页数|正文与注释的位置|
|---|---:|---|
|`continued`|6|第 3 页依次为 Middle、第二处引用、第一条续注、第二条长注。第 5 页放不下新引用和短注，两者在第 6 页。|
|`continued-edited`|5|首条长注从第 1 页开始。第 3 页两条长注衔接，第 5 页正文下依次为续注和短注。|
|`adjacent.pdf`|5|将删段后的短注引用移到第二条长注旁边，保留源 ID。第 3 页的标号 5、6 分别指向第 3、5 页。把短注链接改到相邻长注应被检出。|
|`chain`|6|三条连续长注在第 1、3、5 页起排。第 3、5 页均有新引用、前一条续注和新注，第 6 页正文与最后的续注共页。|
|`crowded`|6|首条注释由 43 段加到 45 段。第 3 页容纳 Middle 和续注，第二处引用和注释首行都移到第 4 页。|
|`stress`、`wrapped`|各 13|各有 10 条长注，分别核对 280 段文字和 2,030 个自动折行的词。两者均有 8 页放下新引用和前一条续注。两者均用 4 轮测量和 1 次正式打印。|
|`ledger`|6|第 1、3、6 页的表内引用与脚注同页起排。第 3 页上方接排表格，下方先排第一条的续注，再排第二条。|
|`ledger-edited`|6|删除开头六段、另存并重开。三条引用和脚注起排移至第 1、3、5 页，第 2 页已有下一行和续注。|
|`ledger-tall`|6|左列的前 32 行纵向合并。在第 1、3、6 页分别开始三条注释。第 3 页从第 04 行恢复表格，下方同时排第一条续注和第二条首段。|
|`ledger-tall-edited`|6|删除六段后重开，第 04 行提前到第 2 页。三条脚注仍与引用同页起排。第 32、33 行的普通合并格保持完整。|
|`heading`|5|第 1 页排 14 个引入段落。两级标题、表头、图、内表引用和长注首行都在第 2 页。原件和编辑件都检查 Chapter 为 24 磅，Detail 和 Summary 为 20 磅，三处均未加粗。第 4 页恢复外表，末尾标题、短注和结语在第 5 页。|
|`heading-edited`|4|删除开头十段后另存并重开。内表引用和注释从第 1 页起排，第 3 页在续注上方恢复外表。短注和结语在第 4 页。|
|`header`|8|首张表的双行表头在第 2 至 5 页。第二张表的单行表头在第 6 至 8 页。四条注释分别从第 2、5、6、7 页起排。|
|`header-edited`|7|删去十段后，双行表头在第 1、3、4、5 页，第 2 页只有续注。第 5 页的短注编号为 5 和 6。第二张表的表头沿用 6，第 6 页的新引用从 5 开始。|
|`folios`|8|第 1、3 页使用首页页眉，第 5 页留空。后节承接前节的页码，第 6 页从 24 继续。|
|`folios-edited`|8|删除封面和紧随的分页符，第 2、5 页留空。第 3 页从 31 重启，第 6 页为 34。|
|`mixed`|8|前 3 页竖版，中间 4 页横版，末页恢复竖版。两条长注在第 1、4 页起排，分别在第 2、5 页结束。第 6 页的两条短注编号 5、6。|
|`mixed-edited`|8|删去开头六段，在 Wide17 前插入分页符。Wide19 的注释移到第 7 页，编号由 6 变为 5。第 8 页的两条注释仍为 7、8。|

`ledger.docx` 含跨两列的重复表头和 36 行数据。第 4、5 行首列纵向合并，第 4、13、27 行分别引用 36 段长注、247 词折行长注和短注。按 DOCX 的 ID 对照定义，逐页检查每个单元格文字的顺序、实际像素、表头、行号、脚注编号、跳转目标和不重叠。遮住表头、遮住纵向合并单元格或改错跳转目标都必须失败。修复前两份文件均为 7 页，原件三条注释从第 3、5、6 页开始，对应引用在第 1、2、3 页。

单栏的普通文字表格按纵向合并覆盖的整组行测量，重复表头高度按页计入。长注紧跟所在行组，下一段表格可与续注共页。`heading.docx` 的连续两级标题设置了 `w:keepNext`，首个数据行包含 30 × 24 磅的行内裁切图、两行内表和单独的末段。内表第二行引用 33 段长注，表格后的标题引用短注。检查内外表结构、样式继承和显式关闭、图的四个色块、标题与首行同页、结语与标题同页。反例把标题移回上一页或盖住图。带浮动图的行、多个外表数据行中并排跨页的内表和无法整组放下的其他行仍待验证。

`header.docx` 中两处表头、表间段落和第二张表的数据行各含一条脚注。按阅读顺序，ID 为 21、8、13、7。首条脚注有 35 段。打印时在首个数据行组放置一次测量点和脚注目标，表头只重复文字、编号和链接。按测量出的分页位置重新开表，避免 Chrome 对一个编号生成多份重叠链接。检查表头与数据行逐页对应、注释与首次引用同页起排、每个热区只有一条有效链接，并比较同页目标的纵向间距和文字间距。四个反例分别改错续页目标、叠加链接、遮住编号、让同页的两个不同名称跳到同一条脚注。

`mixed.docx` 依次使用 360 × 432、432 × 306、360 × 450 磅的纸张，三节脚注分别从 3、5、7 开始，按页重启。前两节的末段设置了跟随下段。核对节边界仍在 Tall23 和 Wide23 后、手动分页在 Wide17 文字之前。第一条续注与 Tall13 必须同页。切开脚注时不能在前半段末尾重复添加内边距，否则 First012 会单独占一页。核对全部 70 段长注、5 条短注、7 个引用链接、每页纸张和内容边界。反例分别改错横版页尺寸、插入空白页、把同页后一条脚注的链接改指前一条，或保留两个链接名称但将两个落点改成同一坐标。比较同页两个目标的纵向间距与两条脚注的实际间距，误差须小于 2 磅。

原来的独立分页段落在 LibreOffice 26.8.3.1 的第 7 页留下空白，Wide17 推迟到第 8 页。将同一个分页符放进 Wide17 的段首或设置该段的段前分页，均恢复到 8 页。导出采用段首的 `w:br`，保留显式分页位置。若节边界或其他标记隔开两段，分页符仍独立保留。

并发运行时，`boundaries` 曾在 `moved-notes.docx` 生成前读取它，输入齐备后重新运行通过。分阶段执行时应等 `--phase files` 完成再启动 `--phase writer`。Writer 在打开 LibreOffice 前核对 `pagination.json`、分页清单和清单内全部 DOCX 的摘要。`python -B tests/office/test_writer_readback.py` 覆盖清单缺失、生成未完成、文件替换和缺件。`libreoffice_inputs.operations.writer` 下的 `pagination/*` 按实际 PDF 记录编号、对应顺序和页码。Windows 上 Writer 26.8.3.1 对十六份脚注文件均从 1 开始，记录为 `different_start`。对 `continued`、`crowded`、`chain`、`ledger` 和 `heading`，链接还把首尾两条脚注对调，记录为 `different_order`。另存后的 `continued-edited` 和 `ledger-edited` 恢复了关联顺序。`ledger` 原件和编辑件均为 7 页，个别纯续注页出现表头，后续部分含数据行的页缺表头，记录为 `different_headers`。`stress` 和 `wrapped` 分别为 16 和 15 页。

`ledger-tall` 修复前的三处引用在第 2、2、3 页，注释分别到第 4、5、7 页才出现。现在按实际行组高度决定是否拆分。仅在超出可用高度的组内逐行定位引用，按已确定的分页和长注位置切开表格。逐行核对第 00 至 31 行的蓝色底纹、第 32 至 35 行的白色底纹和唯一的 Key00。反例覆盖漏底纹、越界和重复合并格文字。

LibreOffice 26.8.3.1 将 `ledger-tall` 输出为 18 页，首尾注释互换，第 4 至 15 页每页只有一行。删段重开件为 6 页，首尾对应正确，但打印漏掉 Row04。两份 PDF 都未在所有续表页重复表头。用 Word 复核时，可按 `-FixturePattern 'ledger-tall*.docx'` 筛选这两份文件。

`heading` 原件和编辑件在 LibreOffice 中都出现了标题与后文分页分离。原件把内表引用连到短注，编辑件恢复了顺序，但短注比引用晚一页起排。编辑件的 DOCX 中可以查到 `EndRow` 和 17 个 `Item` 数据行，LibreOffice PDF 中这 18 个标记全部缺失。常规对照记录为 `missing_table_rows`。

另取 `heading` 原件和仅删去前十段的副本，分别直接打印并用 Syntra 另存重开。四份 DOCX 均通过 SDK 验证。原件引用了未定义的 Heading1 和 Heading2。Syntra 保存前后分别保持 5 页和 4 页，逐页文字与像素一致。旧版重开件把两级标题加粗且将二级标题改为 18 磅，页数未变，新增的字重与字号检查能检出该偏差。

LibreOffice 26.8.3.1 打开两份缺少样式定义的输入时，三个标题均为 11 磅 Calibri，能看到全部 18 个表格标记。打开另存件时，一级和二级标题分别为 24 和 20 磅 Liberation Sans，两个文件都缺少上述 18 个标记，Summary 与短注均相差一页。这个对照同时改变样式、脚注 ID 等多项内容，无法仅据此判定缺行原因。

`header` 的首尾注释错配，第二张表的表头与表间段落都指向 `MidNote`，`GroupNote` 未显示。`header-edited` 中四条脚注的关联正确，但双行表头分在第 1、2 页，首个数据行在第 3 页。两份文件在续页重复的表头都缺少脚注编号。

在仓库根目录执行以下命令，复核四组差异。先生成分页样本，再使用尚未创建 `table-pages` 子目录的输出目录。脚本逐份校验输入、SDK 结果和实际 PDF，报告保存在 `table-pages/comparison.json`。`--require-match` 在发现缺行或脚注差异时返回非零状态。

```powershell
python -B tests/office/table_pages.py "$lo/soffice.com" $out --dotnet $dotnet --require-match
```

45 份文件均通过四组 SDK 规则，其中 44 份生成了 PDF，一份在转换时超时。下表记录 Windows LibreOffice 26.8.3.1 的输出。每组保持引用和定义之间的 ID 对应，改变定义顺序时只移动脚注定义。结果只能说明这些样本中影响输出的条件。

|`header` 对照|四个引用实际跳转的脚注，按引用顺序排列|
|---|---|
|原件，或仅反转定义顺序|ValueNote、MidNote、MidNote、Line000。缺 GroupNote|
|ID 改为 7、8、13、21，按正序或逆序写定义|Line000、MidNote、GroupNote、ValueNote，均正确|
|ID 改为 1、2、3、4|四条均正确|
|原件仅取消表头重复|ValueNote、MidNote、GroupNote、Line000。首尾仍错配|

`heading-edited` 的七份对照如下。

|变化|缺失的文字|
|---|---|
|未改动的编辑件|首个数据行末段和后续 17 行|
|仅删除行内图|首个数据行末段|
|仅允许首个外表数据行拆分，或允许全部行拆分|无|
|取消重复表头、把内表改为段落、将长注缩至一段，分别测试|无|

在有 Microsoft Word 的独占测试机运行下列命令。检查实际 PDF 和 `office-native-*.jsonl`。Word 验收要求起始编号与各节设置一致，注释顺序与引用对应，尚待实测。[样本清单](writer-pagination.json)的数值表示检查时跳过的前置段落数量。

```powershell
$cases = Get-Content tests/office/writer-pagination.json -Raw | ConvertFrom-Json
foreach ($stem in $cases.PSObject.Properties.Name) {
    ./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern "$stem.docx"
}
```

#### 嵌套表格的重复表头与长脚注

`header-nested` 把 Region 和 Quarter 放在内表的两行重复表头里。`header-layered` 将 Region 放在外表表头，Quarter 放在内表表头。两份样本的首条脚注都在 Region，含 35 段。第二张表的内表表头 Group 有一条短注。编辑件删去开头十段，另存并重新导入。生成及检查命令见[连续节中的表格与长脚注](#连续节中的表格与长脚注)，Word 验收使用上节命令。

内表独占外表唯一的数据单元格时，按内表行组分页。每次换页同时重开各层表格，保留列宽、单元格样式和重复表头。外层单元格的末尾段落只计入最后一组。并排的内表见[并排内表的跨页与脚注](#并排内表的跨页与脚注)。其余嵌套表格把表头的测量链接放在第一处数据格，按外表行组合排。

原件未指定表格边框。去掉打印时额外添加的默认网格线后，第 5 页可以排下 Entry30、单元格末尾的空段和 Between。Windows Chrome 下，Entry30 与 Between 的文字顶边相距约 36 磅。Between 的下沿为 278.3 磅，MidNote 的上沿为 304.6 磅。第二张表的表头与首行仍需另起一页。删段重开件中 MidNote 和 GroupNote 同页，连续编号为 5、6。

|两种结构|总页数|Region 和 Quarter 所在页|Group 所在页|四条脚注的起排页|
|---|---:|---|---|---|
|原件|8|2、3、4、5|6、7、8|2、5、6、7|
|删段重开件|7|1、3、4、5|5、6、7|1、5、5、6|

检查器逐行核对正文、每页重复表头、脚注编号、起排页、链接热区、目标间距和文字是否可见。八个反例分别在两种结构上替换续页目标、重复链接、遮住编号或合并同页目标。

`table_pages.py` 的 `nested` 记录每个对照件的行缺失、重复次数、脚注缺段及顺序。下表记录 LibreOffice 26.8.3.1 在 Windows 上的输出。仅把内表宽度从 7,000 缩到 6,400 缇（350 磅改为 320 磅）时，四份文件的行和注释缺失情况均与基准相同。

|样本|基准|仅去掉重复表头|仅把长注缩为一段|
|---|---|---|---|
|两份原件|漏 Value21 至 Value32，首尾脚注错序|同基准|行完整，首尾脚注仍错序|
|`header-nested-edited`|漏 Entry00 至 Entry30|同基准|漏 Value00|
|`header-layered-edited`|漏整条长注和对应链接|漏 Entry01 至 Entry30，长注恢复|Entry00 出现三次|

#### 超长正文与脚注

[六份样本](../../crates/export/tests/writer_long_body.py)各有一个跨页正文段落，首行缩进 12 磅，行高 16 磅，第二、第三处引用之间为粗体。脚注每页从 5 起编。原件先排六个前导段落，编辑件删除这六段后导出并重新导入。可用高度为 284 磅，满页能排 17 行，一条短注上方能排 16 行，两条上方能排 15 行。

|样本|同一段内的文字|原件逐页正文行数|编辑件逐页正文行数|
|---|---|---|---|
|`long-body-lines`|70 行，含 69 个手动换行|17、15、16、17、12|16、16、16、16、7|
|`long-body-wrap`|405 个词，自动折行|17、15、16、16、1|15、17、16、11|
|`long-body-flow`|相同的 405 个词，第三条脚注有 41 段|17、15、7、0、15、11|15、17、1、4、16、6|

修复前，手动换行原件在没有脚注的首页只排了 15 行，全文占六页。长脚注原件的四条引用分布在第 2、2、3、4 页，脚注却从第 4、4、4、6 页开始。现在先识别跨页或过高的段落，再在临时打印稿中等字体和制表位就绪后，用浏览器 Range 读取实际行首。断点按原始文字片段和 UTF-8 字节偏移保存在段落测量链接内。正文测量无需逐词插入链接。每段首尾各保留至少两行，首行缩进和编号只出现一次。正文换页位置改变后重新测量续注。手动换行原件现在有五页，长脚注原件的引用与脚注都从第 2、2、3、6 页开始。第四页只有续注，第五页在续注上方恢复正文。

检查 DOCX 中的单段结构、手动换行、缩进、粗体范围、脚注内容及引用顺序。逐页核对 PDF 的全部文字、字体粗细、行距、首行位置、正文与脚注间隔、编号及链接目标。每组都有两个反例，分别删除一个正文词和交换同页两条引用的目标。额外用 `writer_print_probes` 将六份文件各自再保存并重开一次，本机重开前后的页尺寸、文字与逐页像素一致。另将长脚注原件的版式分别换成等宽两栏、不等宽两栏和等宽三栏，本机分别打印出 7、8、6 页。三份都保留了 405 个正文词和 41 段续注文字，重开前后的像素一致。连续长串与制表符另有[专项检查](#连续长串与制表符)。含图片的超高段落见[跨页段落中的图片](#跨页段落中的图片)。

用[回读命令](#含浮图的正文与长脚注)对照直接打印 DOCX、另存 ODT 的配置与引用值、重开 ODT 后打印的 PDF。Windows 上 LibreOffice 26.8.3.1 的六份 ODT 均保留了按页重启的配置和 `start-value="4"`，以及单段正文、换行位置和四条脚注的归属。原件的 ODT 引用文本为 5、6、7、8，手动换行编辑件为 1、1、1、1，另两份编辑件为 1、2、1、1。直接打印和另存重开打印时，六份样本的脚注均从 1 起编。两次打印的逐页行数、编号和引用所在页一致，手动换行样本的行数与 Syntra 一致。自动折行的短注原件比 Syntra 少一页，长注编辑件的第三条引用落在第 2 页，Syntra 位于第 3 页。

用 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'long-body-*.docx'` 在 Word 复核。脚本记录[编号规则](https://learn.microsoft.com/en-us/office/vba/api/word.footnotes.numberingrule)、起始编号、[引用](https://learn.microsoft.com/en-us/office/vba/api/word.footnote.reference)和脚注开头所在页，再与 PDF 对比。模拟对象的七个反例仅验证脚本。

#### 连续长串与制表符

[七组样本](probe_body_lines.py)都包含一个跨页段落。前六组首行缩进 12 磅，固定行距 17 磅，有四条脚注，第三条含 41 段文字。第七组不缩进，固定行距 16 磅，含三条短脚注。所有样本的脚注按页从 5 起编。原件和 Syntra 另存重开件均检查 Open XML SDK 结果和文档结构，再分别用 Syntra 和 LibreOffice 打印。逐页按文字基线和水平位置恢复阅读顺序，从正文独立定位引用，再核对脚注内容、起始页与编号。Syntra 另查每个内部链接的目标和落页。重开前后比较逐页尺寸、文字、像素和测量坐标。

|样本|测量内容|Syntra 页数|引用与脚注起始页|LibreOffice 页数|
|---|---|---|---|---|
|`compact`|1,210 个连续字符|4|1、1、2、4|4|
|`pressure`|14,520 个连续字符|19|4、5、11、16|17|
|`dense`|13,310 个单字符词|24|5、6、14、20|22|
|`mixed`|逐词交替使用 15 和 9 磅字号，每组重新开始|4|1、1、2、4|4|
|`tabs`|首词起点 48 磅，其余词按 36 磅的制表间距定位|4|1、1、2、4|5|
|`justify`|前 24 行右边界为 396 磅，末行保持自然宽度|4|1、1、2、4|4|
|`huge`|单段 10,005 个等宽词自然折行，无手动断行，逐词核对次序与行距|228|1、115、228|228|

旧版 `pressure` 的四条脚注分别到第 17、17、17、19 页才出现。`huge` 原先在第 10,001 个断点处报错。只放宽断点限制又会因每行生成两个定位链接而超过 PDF 对象上限。现在分批读取连续正文行和行内图的实际高度，每批最多 256 行，换页、换栏时重新分组。段首、段尾和带脚注引用、浮动定位或域的行单独测量。断点和行高在一次测量内共用 50,000 项预算。脚注尾部的字形测量、PDF 对象数和页数仍受各自的限制。

`huge` 可用宽度 66 磅，每个词宽 36 磅，可用高度 716 磅，每页最多 44 行。首轮脚注引用的默认字体改变了整段的行距，打印成 239 页。让固定行距正文按文字本身确定字体后，第 1 和 115 页各排 43 行，末页 19 行，其余页各 44 行。两轮 Syntra 打印各 287 页，另存前后逐页文字和像素相同。五个反例分别删字、交换首条链接的目标、横移制表位后的词、缩短对齐行和交换第 199、200 页，最后一项须定位到第 199 页第一个词。

LibreOffice 26.8.3.1 在两轮中都让脚注与引用同页，七组均从 1 起编。`huge` 的逐页行数和词序与 Syntra 相同，按每页首词对齐后行距累计偏差最大 1.03 磅，外部对照容差为 1.1 磅，Syntra 为 1 磅。另有 `tabs` 的制表位置和 `justify` 约 399 磅的右边界与预期不符。按每份文件每个检查项计，两轮共 18 项差异。

在已配置打印浏览器和静态资源的仓库根目录运行下列命令。首次运行使用未创建的目录，复验直接读取归档中的原件、另存件、PDF、失败对照、日志和报告。最后一条需安装 Microsoft Word。

```powershell
python -B tests/office/probe_body_lines.py $out --dotnet $dotnet --soffice $soffice
python -B tests/office/probe_body_lines.py $out --verify
./e2e/tests/check-office-native.ps1 -Folder $out -WriterBodyLines
```

#### 逐行页码域

[五份单段样本](probe_line_fields.py)在每个标签后放一个 `PAGE` 域，缓存一律填入错误值 999，正文没有手动换行。检查原件和重开件中的域指令、标签、页宽、行距和引用位置，另存时须清除旧值并设置重算标记。Open XML SDK 检查四个目标版本。打印后逐行比对标签、物理页码、坐标和脚注，再逐页比较文字、尺寸和像素。

|样本|Syntra 验收条件|
|---|---|
|`folios`|5,005 个域，114 页。前 113 页各 44 行，末页 33 行。跨越两位数和三位数页码时仍保持 16 磅行距|
|`footers`|2,005 个域，46 页。第 1、23、24 页各 43 行，末页 28 行，其余各 44 行。第 1,011 个词原本位于第 23 页末行，连同脚注移到第 24 页。三条引用和脚注在第 1、24、46 页，均从 5 起编|
|`split`|1,005 个域，正文宽 110 磅。前 9 页每行两个完整标签和页码。从第 10 页起每两行排三个域。标签 X00838、X00967 在第 10、12 页末尾，紧接的域在下一页开头，必须显示 11、13|
|`long`|10,005 个域，228 页。前 227 页各 44 行，末页 17 行|
|`long-notes`|10,005 个域，228 页。第 1、115 页各 43 行，末页 19 行。三条引用和脚注均在第 1、115、228 页|

单个固定行距长段落有至少 128 个域时，先用真实字号和当前域值测量折行。只有实测高度与行数相符，才按行与脚注一起分页。每页核对首尾和脚注实际落点，重新排入更新后的域值直到位置稳定。分栏、表格和带文字环绕的浮图等复杂布局仍走常规流程。原件和重开件分别受 35 秒打印时限约束。每轮先测折行，再核对实际分页，最后单独输出一次。检查日志中的浏览器调用次数，单次打印最多 5 次，跨两位数后重新折行的 `split` 最多 7 次。

本机实测原件和重开件各 629 页，逐页文字、尺寸和像素一致。两份万行样本均分别打印原件和重开件。从首次取得打印名额到最后释放名额，首轮用时 10.3 至 10.7 秒，与其他打印任务及外部阅读器并行复测时用时 14.0 至 19.0 秒。

五个失败对照覆盖错误缓存、交换第 100 和 101 页、交换第 200 和 201 页、跨页处沿用上一页页码和脚注目标错误。

LibreOffice 26.8.3.1 的 `footers` 原件和重开件均为 46 页，逐页行数、页码和脚注落页一致。正文起点略低，脚注每页从 1 起编。`split` 从第 10 页开始每行仅排一个完整标签和域，最终为 15 页，未把域与标签分开。需用 Word 核对。`folios` 的原件和重开件在独立配置下各用约 637 秒导出，均为 114 页，逐行页码正确，文字起点与 Syntra 有差异。`long` 和 `long-notes` 的原件、重开件各用 5,197 至 5,293 秒导出，均为 228 页。每份 10,005 个标签与页码均匹配，正文起点有差异。`long-notes` 第 1、115、228 页的脚注均从 1 起编，Syntra 按设置从 5 起编。五份样本的原件和重开件共 18 项差异。

默认报告在 `deferred_readers` 中列明未检的 LibreOffice 样本 `folios`、`long` 和 `long-notes`，仍完整验证 Syntra 和 SDK。在新目录运行以下前两条命令时，可在两条命令中都追加 `--slow-reader folios` 单独补测该样本，重复使用此参数选择多个样本，或用 `--slow-reader all` 全测。慢样本每个文件使用独立进程和配置目录。`folios` 限时 900 秒，两个万行样本各限时 7,200 秒。归档复验要求所选样本与原记录一致。

```powershell
python -B tests/office/probe_line_fields.py $out --dotnet $dotnet --soffice $soffice
python -B tests/office/probe_line_fields.py $out --verify
./e2e/tests/check-office-native.ps1 -Folder $out -WriterLineFields
```

#### 手动换栏与共享脚注

[六十一组分栏样本](probe_forced_layout.py)使用 194 磅的单栏、66 和 108 磅的不等宽双栏、每栏 87 磅的等宽双栏和每栏 154/3 磅的等宽三栏。栏间距为 20 磅。行高 16 磅，66 磅及更窄的栏每行一个词，87 和 108 磅每行两个词，单栏每行四个词。行内脚注标号占 5 磅，核对同一行中所有后续词的水平位移。外表占满当前栏，内表占满所在单元格，每张内表每行一个词。表头副本占用两行，词数仅计原文。先按实际栏宽排完整页，再从页高扣除本页引用的脚注。手动换栏或同版式的 `nextColumn` 占用下一物理栏，只有最后一段内容参与末页剩余栏的平衡。

|样本|Syntra 逐页、逐栏词数|
|---|---|
|`small`|两节共页，前节 4、8，后节 5、10，三条脚注按 5、6、7 编号|
|`flow`、`reverse-flow`|前节 10、20，后节 32、64，续页 12、22。先宽后窄时分别为 20、10 和 64、32，续页 24、10|
|`flip`|第一节 10、20，第二节交换栏宽，首段 64、32，续页 24、10。分隔线在节间从距左页边 112 磅改为 154 磅|
|`blocks`|三节在首页占用 10、15、17 行，分别为 10、20，15、30，17、34。第二页 13、26|
|`long`|第一节在两页分别为 43、86 和 7、14。第二节在第二、三页分别为 36、72 和 34、68|
|`full`、`first-ref`|前节 43、86 或 42、84。后者还能放一行正文，但容不下该行的脚注，两组后节均从新页开始，左右栏为 10、20|
|`single-first`、`single-equal`|默认单栏 40，随后两栏分别为 32、64 或 64、64。续页分别为 12、22 或 14、12|
|`single-last`、`single-three`|双栏 10、20 或三栏 10、10、10，恢复单栏后排 128。续页 26|
|`single-between`|双栏 10、20，单栏 60，反向双栏 34、17。续页 26、13|
|`single-both`|单栏 40，双栏 15、30，单栏 68。续页 22|
|`single-edge`|单栏 168，下一节首词与引用的脚注一起移至第二页，分布为 10、20|
|`single-long`|单栏首页 172，第二页先排剩下的 28，再排双栏 48、22|
|`single-short`|三节同页。单栏 16，双栏 6、12，单栏 24。三条脚注共用一块页脚区|
|`equal-first`|等宽栏 20、20，再排不等宽栏 32、64。续页 12、22|
|`equal-last`|不等宽栏 10、20，等宽栏 64、64。续页 14、12|
|`equal-both`|三节分别为 20、20，15、30 和 34、34。续页 12、10|
|`equal-between`|三节分别为 10、20，30、30 和 34、17。续页 26、13|
|`equal-edge`|首页 84、84，后节首词和它的脚注一起移至次页，分布为 10、20|
|`equal-three`|先排 10、20，再排 32、32、32。续页 12、12、10|
|`three-first`|先排 10、10、10，再排 64、32。续页 24、10|
|`equal-turn`|自然折栏后排成 86、10。手动换栏从第二页起排，分别为 6、6 和 30、60|
|`equal-twice`|同样以 86、10 起排。第二次手动换栏固定次页分界，排成 12、12 和 30、60|
|`manual`、`joined`|两种换栏方式均为 8、84 和 10、18|
|`spill`|换栏前已经自然跨页。第一页 42、84，第二页 14、50|
|`boundary`|第一段末两词和脚注引用一起移至宽栏，下一段从第二页起排。两页分别为 42、2 和 30、58|
|`backwards`|先宽后窄。两页分别为 12、42 和 20、10|
|`balance`|同页三栏为 8、50、25，第二、三栏各 25 行|
|`mixed`|两种换栏相邻，第一页 8、10、42，第二页 5、10、5|
|`grid`|先排 8 行表格再排正文。两页分别为 42、84 和 8、16|
|`narrow-grid`|窄栏第 41 行开始排表，后四行移入宽栏。两页分别为 42、80 和 10、18|
|`wide-grid`|宽栏第 41 行开始排表，后四行移入窄栏。两页分别为 82、42 和 18、8|
|`long-grid`|94 行表格的前两栏各排 42 行，第二页首栏先排剩余 10 行再排正文。两页分别为 42、42 和 15、30|
|`head-grid`、`merged-head`|前两行是表头。第二个样本的右侧表头单元格纵向合并至首行正文。两页分别为 42、40 和 15、32|
|`reverse-head`|先宽后窄，重复两行表头。两页分别为 42、40 和 26、21|
|`nested`|94 行内表后紧接单元格尾段 X00094，外表之后才是正文。两页分别为 42、42 和 15、30|
|`deep-head`|两层外表包住带两行表头的内表。先宽后窄，两个尾段从内到外依次为 X00094 和 X00095。两页分别为 42、40 和 26、21|
|`parallel`|外表左右列宽比为 2∶1。左列和表后正文同 `nested`，另核对右列内表及尾段 Y00 至 Y65，第一页两栏分别为 42、24，第二页右侧为空|
|`kept-edge`|前 40 行之后，6 行内表和尾段一起移到宽栏。两页分别为 40、77 和 11、22|
|`kept-balance`|8 行内表及尾段能放进完整一栏。平衡末页时外行仍须完整，分布为 9、6|
|`kept-half`|58 行内表及尾段高于一栏。末页分布为 31、34，后者含表后正文 6 个词，两栏各占 31 行|
|`kept-text`|单行单格有 94 个独立段落，按完整段落续排。两页分别为 42、42 和 15、30|
|`kept-flow`|单行内的一个段落有 144 个词，表后正文另有 6 个词。两页分别为 42、84 和 8、16，末页两栏各占 8 行|
|`kept-nested`、`kept-head`、`kept-parallel`|将 `nested`、`deep-head`、`parallel` 的所有外行设为不可拆分。每页文字、尺寸和像素与对应普通行一致|
|`span-left`|左侧跨 95 行，含 94 行内表和尾段。三段分别跨 42、42、11 行，右侧每行一个 Y 标签，逐个和 X 标签对齐|
|`span-right`|右侧跨 94 行，含 65 行内表和尾段。三段分别跨 42、42、10 行，右侧内容在第二段结束，第三段保留空续格|
|`span-label`|右侧跨 94 行，只含一次 Y00，续栏、续页不得复制标签|
|`span-short`|左侧只跨两行，内表和尾段却高达 95 行。两行的右侧标签分列第一页两栏的首行，第三段只有左侧有文字|

`fixed-left`、`fixed-right`、`fixed-label` 与对应的 `span-*` 使用相同内容，逐行指定 320 缇（16 磅）的固定高度。`minimum-*` 三组将行高规则从 `exact` 改为 `atLeast`。这六组的正文恰好填满或短于给定高度。对比自然行高样本时，逐页检查纸张尺寸、词及其边界框和全部像素。固定高度的续格仍须保留裁剪框，分栏时按完整行切开内表，空续格也保留边框。脚注正文移出裁剪框，在重新排版前挂回原引用，允许 PDF 内部文字写入顺序不同。

十组纵向合并样本的 PDF 均为第一页 42、42，第二页 15、30。只计 X 标签，另查 Y 标签的位置。第一页脚注为 5 和 6，第二页从 5 重新开始。核对 DOCX 每行的合并起点、续格所在列及单元格内容，禁止在新栏或新页重新开始合并。

五个重复表头样本的第二行都含脚注引用。首栏、同页续栏与下一页首栏各显示一次标号 5，三个链接都指向第一页的首条脚注。重复标号不占用新编号，第二页正文的首条新脚注仍从 5 起编。

八个 `kept-*` 样本只有一个外行，指定 `w:cantSplit`。如果当前栏前面已有内容，先尝试将整行放入下一栏。若在空栏顶仍放不下，按实际文字行、段落或内表行切开，各续格共用同一条源记录。一个段落跨栏时，复用正文的断行规则，脚注引用和行内对象仍不可拆开。续行已跨过整栏，末页可继续均衡分栏。试算末页栏高时，用整栏可用高度判断能否拆行，防止为均衡两栏误拆短行。固定高度裁剪框不参与拆行。两层外表的每一层都要保留属性。删除该属性或将它关闭的三个 DOCX 反例均被拒绝。另从 PDF 中删掉 X00042、X00031、X00041 和 X00126，分别核对纯段落续排、末页平衡、短行移栏和段内跨页处的词数错误。

连续节分别平衡各栏，把前节末页的实际正文高度和脚注高度传给后节。整页只扣一次脚注间距。后节续页恢复完整页高，纸张、方向或边距变化时重新起页。修复前 `flow` 的宽栏每行只放一个词，多出一页，`long` 十二轮后仍不能稳定分页。在横排文档中，只要存在不等宽栏，或连续节之间栏数发生变化，就统一按实际栏宽断行。未声明栏数的首节和显式恢复的单栏都按一栏处理。`equal-first` 原先在首页只放了 84 个词，应有 136 个词。`equal-between` 和 `equal-three` 曾无法稳定分页。现在按实测宽度折行，手动换栏在实际所在栏生效，硬分页仍固定。`single-first` 修复前在首个双栏区排了 32、32，宽栏少排 32 个词。`single-three` 将 30 个词全部排入第一栏。修复后二十六组原件和重开件均在五轮内完成。分别删除 `flip` 的第二条分隔线或第二节首词，或将 `small` 的两条脚注连同标号互换，检查器须拒绝。另检查三栏中的第二条分隔线被删。十四个 DOCX 反例中，八个分别改动分节类型、栏宽、分隔线、栏距、分节位置、等宽栏数、等宽栏距和等宽模式。两个将第二个换栏改为分页或把独立换栏并入后段。单栏的四个反例分别修改默认栏数、改错恢复栏数、删除显式单栏和开启分隔线。PDF 对照允许相邻分隔线在单栏边界终止或起始，拒绝穿过单栏的分隔线。

原件和另存重开件都经 Open XML SDK 检查。另核对栏宽、换栏位置、分节类型、逐词坐标和页脚编号、链接目标、分隔线终点。两轮各 118 页，逐页文字和像素一致。原有 52 组的 202 页与改动前一致。二十八个表格样本还检查行顺序、固定布局、百分比表宽和每次打印最多三轮排版。删除续页表头首行、将续页表头链接改指第三条脚注、改错正文脚注目标、延长分隔线、移动续页正文或删掉右侧单元格尾段 Y65 应各自失败。另两份负例分别删掉 `fixed-left` 第二页的 X00093 和 `fixed-right` 第一页的 Y43，必须分别报错第二页栏内词数和第一页并排标签。

相同的四边内边距用 `w:tblCellMar` 在每张表写一次。若各格不同，须检查合并起点与续格的 `w:tcMar`。`span-left` 和 `span-short` 的对照件只在起点写零边距，LibreOffice 重开后第二页将 X00086 至 X00094 拆行。补齐续格或改用表级零边距，两种对照均能恢复。四份重存件的 `word/document.xml` 合计从 293,778 字节减至 218,413 字节。

Chromium 和 Firefox 分别测试 `long-grid`、`merged-head`、三组嵌套表格、十组纵向合并表格及五组不可拆分行。编辑器以弹窗显示脚注，独立 HTML 的注释列表位于文末。两者每个满栏均容纳 44 行。左侧跨 95 行的三组均分为 44、44、7 行，右侧跨 94 行的六组均分为 44、44、6 行。固定高度样本还逐格核对裁剪框高度和内部文字、内表是否超出边界。编辑器与独立 HTML 的三段表宽依次为 66、108、66 磅，`deep-head` 则为 108、66、108 磅。逐层核对内表与单元格边界、相邻列内容、表头标号与链接。`merged-head` 的原表头右侧单元格合并三行，只读副本限制为两行。在最后一段表格的末行追加感叹号，再检查光标位置、保存后的块标识、行数和 DOCX 重导入后的全部单元格。浏览器报告回读会重新检查上传的原件与导出件。负例覆盖重复行、表宽错误、固定布局丢失、末行编辑丢失、关闭表头、丢失内外行的禁止拆行属性、单段被拆成多段、中断纵向合并、移动尾段、交换单元格、缺行、尾段并入末行、列宽比例错误、续页重新开始合并、续格换列、重复标签、缺失续格、丢失表级内边距、缩短续行高度、将固定行高改为最小行高及将最小行高改为固定行高。

`kept-flow` 单元格在屏幕上分为四段，依次为 44、88、6、6 个词。表外另有 6 个词。编辑 X00143 后，保存数据与 DOCX 中都只能有一个外行、一个单元格段落。对独立 HTML 依次指定可用栏高 250、438、5,000、375、5,000 磅并触发窗口尺寸变化，须分别得到 8、4、1、6、1 个片段。逐轮拼回全文，空格和三个脚注链接必须保留。最后恢复原始高度并重查全部文字与栏宽。

LibreOffice 26.8.3.1 两轮共记录 506 项差异，按样本、阶段、类别计数。二十六组连续节贡献 190 项。它们的文字位置和编号都有差异，除 `single-both`、`single-short` 外，分栏词数也不同。`flow`、`reverse-flow`、`flip`、`equal-first`、`equal-last`、`equal-three`、`three-first`、`single-first` 和 `single-equal` 有脚注缩入单栏。`long`、`full`、`first-ref` 多出一页，第一条引用仍在首页，脚注移至第二页。`small` 三条注释在同页，按纵坐标从上到下依次为 Note1、Note2、Note0。`equal-turn` 和 `equal-twice` 在 Syntra 中各两页，在 LibreOffice 中各三页。把独立换栏并入后段时，后者另存后变成四页。保留独立换栏段后，全部 61 组原件与重开件在 LibreOffice 内逐页一致。`single-long` 原件和重开件均为三页，单栏区首页有 172 个词、次页 28 个词，后续双栏区次页有 60 个词、第三页 10 个词，两个页面的第二栏均为空。

其余 35 组共记录 316 项差异。四个无表头的非嵌套表格样本共 32 项，涉及分栏词数、文字坐标、脚注所在栏和编号。三个带表头的非嵌套样本共 30 项，除上述四类外，续栏和续页均缺少表头引用标号。三组嵌套表格共 28 项。首栏均多排一行，末页分别将 43、45、43 个词全排在首栏。`deep-head` 也缺少重复标号，`parallel` 右侧首栏多排一行。四组自然行高的纵向合并共 40 项。`span-label` 排成 43、42 和 43、1，第二页脚注为 1。其余三组排成 43、43 和 43、0，第二页脚注为 3。三组最小行高另有 30 项，与对应自然行高样本在 LibreOffice 内逐页一致。

三组固定行高另有 36 项。`fixed-label` 与 `span-label` 一致。`fixed-left` 在 X00042 后跳到 X00094，漏掉 51 个词和其中的两处脚注引用，三条脚注正文却都在第一页。`fixed-right` 在 Y42 后跳到 Y65，漏掉 22 个标签。只有 LibreOffice 读回允许记录上述缺失，必须逐词核对完整剩余序列、坐标、引用、脚注正文和位置。二十八组表格另存前后在 LibreOffice 内逐页对比，文字、尺寸和像素一致。部分脚注排在各自栏底，页码重启后的脚注编号和末页分栏也不同。`joined` 的第一个引用在第一页，编号为 0，脚注在第二页。仅在 LibreOffice 读回时记录这组精确差异。Word 仍需单独复核。

`kept-*` 八组在 LibreOffice 中共记录 66 项差异。`kept-flow` 两页分别为 43、86 和 21、0。`kept-balance` 的 15 个词全部在首栏，`kept-half` 两栏为 42、23。`kept-edge` 同样把短行移到下一栏，末页 33 个词均在首栏。`kept-text`、`kept-nested`、`kept-parallel` 均排成 43、43 和 43、0。`kept-head` 扣除重复表头后为 43、41 和 45、0，重复表头缺引用标号。使用 `-WriterForcedLayout` 时还要求 Word 读到一个外行且 `AllowBreakAcrossPages` 为 0。模拟检查会拒绝多出外行、属性开启、混合值或属性缺失，仍需 Word 实机验证。

`--browser-edits` 读取同一轮 Playwright JSON 的原件摘要和 40 份编辑件，保留在 `browser-edits` 子目录中。报告从两端上传记录关联到实际下载件及其打印结果，`--verify` 无需启动浏览器或 Office 即可从归档重新核对。`$browserReport` 需要包含两个浏览器各二十组 `Writer columns preserve table rows` 的首轮附件。先查每份 DOCX 的 X00093（`kept-flow` 为 X00143）末尾都有感叹号。同一样本只有在两种浏览器的文件字节完全一致时才共用打印结果。用 Syntra 打印编辑件及再次另存重开件，分别核对 SDK 结果、正文、表格结构、脚注位置和链接目标。再用与基准相同版本的 LibreOffice 重新打印。能看到编辑行时只允许第二页该词的右边界向右延伸。若基准缺失该行，则只接受 `fixed-left` 原有的精确缺失范围和完全相同的逐页像素，单列为编辑行不可见。

此前发布版通过 74 项 Chromium 与 Firefox 分栏回归，无跳过和测试重试。70 份原件和重开件、40 份浏览器编辑件均通过 Office 2016、2019、2021 和 Microsoft 365 四组 SDK 检查。Syntra 的 134 页输出中，原有 27 组的 106 页和改动前逐页一致。原件和重开件共执行 216 次打印，未重印。浏览器回归中的两次进程重印另见下文。

两种浏览器的 40 份编辑件对应 20 份不同的 DOCX。20 份编辑件及其再次另存的 20 份文档均通过 SDK 核验。Syntra 的 40 份 PDF 均只改动目标词，合计执行 120 次打印，未重印。用旧件替代编辑结果、删掉链接、改错链接目标或改变页面尺寸均被拒绝。LibreOffice 26.8.3.1 显示了 19 组的修改。两份 `fixed-left` 下载件中末词都是 X00093!，但 LibreOffice 仍漏印该行，检查器单列这项差异。

#### 固定行高合并单元格的读回与漏印

导出时主格和续格都省略默认值为 1 的 `w:gridSpan`，跨多列时仍需在两处写明跨度。35 组中 28 组的正文 XML 有变化，35 组未压缩的 `word/document.xml` 合计从 1,133,610 字节降至 1,056,284 字节。删除旧输出中的 3,362 个默认跨度标记后，逐字节相等。改动前后 Syntra 的 134 页和 LibreOffice 重开件的 67 页逐页文字、尺寸及像素相同。`DOCX.EDGES.GRID` 直接向首格插入错误的两列跨度。

[读回检查](merge_readback.py)在同一次 LibreOffice 开档中先读外表的单元格树，再与文档表格集合中的内表逐格对照，最后导出 PDF。只检查外格的字符串可能只读到首词。用页脚编号检查引用，分别核对三条注释正文、表后段落以及浏览器写入的感叹号。未改动的包还须与命令行打印的逐页文字和像素一致。`browser-edits/merged` 保留 DOCX、UNO 快照、同次 PDF 和应用退出记录，离线复核也会校验文件摘要及退出记录。

对照件只把内表的各段落移到合并单元格，保留 16 磅固定行高、合并范围、全部文字和脚注。LibreOffice 26.8.3.1 的开档模型保留了两侧的全部单元格，包括 X00093! 和两处在 PDF 中缺失的引用。原结构打印缺行，改为段落后两组均完整，编辑只改变第二页 X00093 的右边界。不能据此将用户文档的内表展平，或把固定高度降为最小高度。

完成浏览器检查后再运行 `-WriterForcedLayout`。Word 除 122 个原件和另存件外还接收两组固定行高的浏览器编辑件，按下载字节去重。连续节另查每节首词、分节类型、栏宽、栏距和分隔线。固定行高样本先在首个表格的 `Range.Text` 按原有嵌套顺序核对各词，用序数比较检查三处 U+0002 脚注标记，再独立核对打印件的 X00093!、坐标和脚注落页。

重新检查了已留存的 Chromium 和 Firefox 共 40 项表格编辑，按字节去重后的 20 份下载件均经本轮打印和回读。10 份 UNO 记录覆盖左右合并各自的原件、另存件、下载件和后两种文件的去内表对照。离线复核通过，7 个快照错误、14 个模拟 Word 范围错误均被拒绝。Word 入口回放了 124 份 Syntra 参考 PDF，拒绝了两份未编辑件和两份左右互换件。用 52 份 DOCX 的实际段落和栏属性模拟 Word 分节对象，检查全部通过。十一个反例覆盖分节类型、首词、各栏宽度、两个栏距、分隔线、栏数及节数，包含单栏宽度错误和多余分隔线。单栏不得访问第二栏，记录的栏距数组必须为空。真实 Word 的开档和打印结果仍待采集。

```powershell
python -B tests/office/probe_forced_layout.py $out --dotnet $dotnet --soffice $soffice
python -B tests/office/probe_forced_layout.py $out --verify
./scripts/test-e2e.ps1 -Release -SkipBuild -Workers 2 -Grep 'Writer columns' -PdfBrowser $env:SYNTRA_PDF_BROWSER -ReportCopy $browserReport
python -B tests/office/probe_forced_layout.py --browser-edits $out $browserReport --dotnet $dotnet --soffice $soffice --uno-python $unoPython
python -B tests/office/probe_forced_layout.py --browser-edits $out $browserReport --verify
./e2e/tests/check-office-native.ps1 -Folder $out -WriterForcedLayout
```

#### 连续分节中的跨页续注

[续注检查](probe_column_continuations.py)在第一条脚注后追加 N000 至 N064 共 65 段。每个样本都检查原件、另存重开件、SDK 校验、Syntra 和 LibreOffice 的实际 PDF。每种阅读器单独比较另存前后的文字、纸张和像素。

单栏正文沿用实测行分页。多栏正文保留原段落，在浏览器中按各栏实际宽度折行。连续多栏节直接传递末页正文和脚注的占用高度。中间遇到跨页续注时，先测量末段高度并确定正文起点，再判断能否合排下一条长脚注。强制换栏落到下一页时，前一节在当前页单独平衡。

下表按页记录 Syntra 正文词数，斜线分栏，加号分节。除 `single-long` 前两页分别有 60 和 5 段续注、三条脚注分别起排于第 1、3、3 页外，其余样本的续注分别占 48 和 17 段，三条脚注各在一页起排。

|样本|第一页|第二页|第三页|
|---|---|---|---|
|`single-first`|40|31/62|13/24|
|`single-last`|10/20|124|30|
|`single-long`|8|160|32 + 48/22|
|`flow`|10/20|31/62|13/24|
|`reverse-flow`|20/10|62/31|26/11|
|`flip`|10/20|62/31|26/11|
|`three-first`|10/10/10|62/31|26/11|
|`equal-three`|10/20|31/31/31|13/13/11|
|`single-between`|10/20|60 + 32/16|28/14|
|`blocks`|10/20|15/30 + 16/32|14/28|

逐词核对栏起点、行距、上标占宽和分隔线范围，并检查页面边界、正文与脚注重叠、脚注起排页、编号、链接位置及目标。窄栏每行一个词、宽栏两个词，剩余 37 个词至少需要 13 行。回读修复前的四组 PDF 均能检出空栏或当页正文不足。[CI 读回检查](test_writer_readback.py)拒绝续注漏段、重复、乱序和错属。打印后另做四种 PDF 破坏测试，分别移动宽栏末词、移除分隔线、删除脚注链接和删除最后一段续注。

20 份 DOCX 均通过 Open XML SDK 校验，Syntra 的 60 页均通过逐词检查。每份 PDF 需要 7 至 9 次打印，单独运行时无重印。LibreOffice 26.8.3.1 两轮共记录 42 项差异，其中编号 20 项、脚注脱页 14 项、漏印 8 项。`flow`、`flip`、`three-first` 和 `equal-three` 中保留第二处引用但漏印 Note1。另有 `single-last`、`single-between` 和 `blocks` 的前两条注释推迟到第二、三页。仅将这些样本的指定引用页和脚注页组合作为已知差异记录，其他漏注或错页仍会失败。

`-WriterColumnContinuations` 从 SDK 校验记录获取 20 份 DOCX 和文件摘要，通过 Word 对象模型检查节数、分节类型、各节首词、栏宽、间距及分隔线。Word 导出的 PDF 按上表复核位置和可见编号，允许上标与相邻文字合并提取。Syntra 的命名链接只在 Syntra 输出中检查。真实 Word 打印结果仍待采集。

```powershell
python -B tests/office/probe_column_continuations.py $out --dotnet $dotnet --soffice $soffice
python -B tests/office/probe_column_continuations.py $out --verify
./e2e/tests/check-office-native.ps1 -Folder $out -WriterColumnContinuations
```

#### 长段落换栏与行内图片

[八组样本](probe_column_lines.py)均为单个段落，没有手动换行。检查原件和另存重开件的 Open XML SDK 结果、分栏宽度、引用位置和脚注内容。Syntra 打印稿逐词核对栏位、行距、顺序和脚注编号，再按上标坐标和脚注链接复核落页。分隔线必须覆盖正文，不能穿过页底脚注。八组样本另存前后各 668 页，逐页尺寸、文字和像素均相同。

|样本|Syntra 打印结果|
|---|---|
|`double`|10,005 个等宽词分成两个 66 磅宽的栏，共 114 页。第 1、58 页各栏 43 行，其他满页各栏 44 行，末页两栏分别为 33、32 行。三条脚注在第 1、58、114 页|
|`narrow`、`wide`|66 和 108 磅两栏交换顺序。修复前首页分别为 84 和 124 个词。现在首页各栏 42 行，窄栏每行一个词，宽栏每行两个词，共 126 个词，末页各栏 6 行|
|`edge`、`reverse`|第二条引用移到第 128 个词，正文与该脚注一起移到第二页，两页编号分别为 5 和 5、6|
|`sparse`|399 个词分成 4 页，各页分别有 129、132、129、9 个词。第二页没有脚注，应使用全部可用行|
|`icons`|10,005 个行内图片复用同一张红色位图，共 271 页。每页最多 37 张，核对每张图的裁剪框、红色像素和上方间隔。三条脚注在第 1、137、271 页|
|`flags`|单段 10,005 个等宽标签，每个标签跟一张不环绕的浮图，文字自然折行。每张图宽 14 磅、高 9 磅，距本栏左边 47 磅、距本行顶部 3 磅。第 1、137 页各 36 行，末页 17 行，其余各 37 行。脚注在第 1、137、271 页|

等宽栏按物理栏和页分批测高。行内图在临时稿只保留裁剪框，不环绕的浮图保留绝对定位占位符，最终稿绘制原图。两份万图样本均使用一次折行测量、一次分页核对和一次最终输出，超过三次即失败。并行复测时 `flags` 原件和重开件均约 12 秒，`icons` 分别约 9.4 秒和 7.3 秒。对浮图按行读取原标签、锚点、裁剪框和像素。遮住第 271 页最后一张图的失败对照必须在该行被检出。测试使用小位图区分图片重复展开预算和临时 PDF 对象预算。两项预算和 35 秒打印时限均未放宽。

不等宽栏的普通正文在实际栏宽下重新折行，按本页留下的脚注预留空间。支持独立起页、手动换栏、同版式换栏分节及[多节连续排栏](#手动换栏与共享脚注)的横排正文。需要续注时回到原有的分片流程。续页显式换页，避免因纸张高度取整让开头两行重叠。另有六个失败对照，分别移动续页内容、交换页面、删图、改错脚注目标、横移宽栏和延伸分隔线。

LibreOffice 26.8.3.1 的双栏稿分别在栏底放注或改变末页分栏。它将 `edge`、`reverse` 的第二条引用留在第一页，将 `sparse` 的第三条引用留在第三页，第四页只有 7 个词。`icons` 仍有 10,005 张图，但裁剪位置和宽度不同，PDF 文本中未检出正文引用编号。按样本、阶段和差异类别去重，这七份样本两轮共 52 项差异。需用 Word 复核。

LibreOffice 用独立配置导出 `flags` 原件和重开件分别耗时约 329 和 345 秒。两份文件都是 271 页。逐行像素、标签顺序和脚注归属正确，但标签起点偏低，按裁剪比例还原的图片宽度约为 15.18 磅，脚注每页从 1 起编。加入这两个阶段的 6 项差异后合计 58 项。默认将其列入 `deferred_readers`，仍检查两份 DOCX 和 Syntra 的逐页打印结果。以下前两条命令均追加 `--slow-reader flags` 可同时复核 LibreOffice，原件和重开件各使用独立配置和 360 秒时限。

在配置好打印浏览器与静态资源的仓库根目录运行。首次指定新目录，复验使用相同目录。最后一条需要 Microsoft Word。

```powershell
python -B tests/office/probe_column_lines.py $out --dotnet $dotnet --soffice $soffice
python -B tests/office/probe_column_lines.py $out --verify
./e2e/tests/check-office-native.ps1 -Folder $out -WriterColumnLines
```

#### 跨页段落中的图片

[七组样本](probe_body_pictures.py)各有一个包含 242 个词和四个脚注引用的段落，最小行高 17 磅。第三条脚注有 41 段。行内图可以独自起行，按占位字符所在位置整体移动。相对段落或页面的浮图随首个分片排版，按字符或行定位的图片仍跟随文字。方形环绕区域内的行与浮图一起参与分页。

|样本|检查点，单位为磅|Syntra 页数|LibreOffice 页数|
|---|---|---|---|
|`inline`|四张 30 × 12 行内图，最后一张位于行尾，之后的文字从下一行开始|4|4|
|`wide`|四张 315 × 42 行内图，右侧仍能容纳一个词|5|5|
|`alone`|四张 351 × 42 行内图，右侧不足一个词的宽度|5|5|
|`square`、`inner`|90 × 48 浮图分别写在段首和第 111 个词前，两者都相对段首定位。前三行从横坐标 132 开始，第四行回到 36|4|4|
|`above`|180 × 60 上下环绕图写在第 111 个词前，段首文字排在图片下方|4|5|
|`margin`|24 × 15 浮图在左边距内，左上角为 (6, 50)|4|4|

修复前，`wide` 四处引用在第 1、1、2、2 页，脚注却从第 3、3、3、5 页开始。修复后，七组的引用和脚注均在第 1、1、2、4 页，编号为 5、6、5、5。本机另行比较原件和重开件的逐页文字与像素，七组均一致。

检查器核对 DOCX 中的绘图顺序、图片字节、裁剪、尺寸、定位和环绕设置，复用[长段落检查](#连续长串与制表符)核对正文、脚注和链接。在 PDF 中重建可见裁剪框，抽查四个色块和图文位置。六个失败对照分别删除图片、覆盖图像、移动段落浮图、缩放宽图、抬高行内图和移动页边图片。

Windows 上 LibreOffice 26.8.3.1 的两轮打印中，引用与脚注同页。每份文件都从 1 起编。三组行内图的图文间距与 Syntra 不同，`wide` 和 `alone` 末条引用在第 5 页。`above` 将图片和正文移至第 2 页，引用在第 2、2、3、5 页。两轮共记录 14 项编号、6 项间距和 2 项段落起始位置差异，页数另列。以上差异仍需 Word 复核。

在已配置打印浏览器和静态资源的仓库根目录给首次打印指定一个新目录。第二条命令复验归档，第三条须在 Word 测试机执行。

```powershell
python -B tests/office/probe_body_pictures.py $out --dotnet $dotnet --soffice $soffice
python -B tests/office/probe_body_pictures.py $out --verify
./e2e/tests/check-office-native.ps1 -Folder $out -WriterBodyPictures
```

#### 随字符和行跨页的浮图

[十组样本](probe_text_anchors.py)在同一段内用手动换行排出 55 行文字，行高固定为 20 磅。四幅 18 × 10 磅的图片分别位于 Row04、Row17、Row37、Row50 的变长标签之后。每份原件和另存重开件均核对断行、图片的源码位置、尺寸、裁剪和两轴偏移。PDF 检查按每页实际文字定位锚点，用标签右边界核对横向偏移，用本页起点和行序号核对纵向偏移，容差小于 1 磅。另查图片数、四色像素、文字顺序、脚注页与编号、Syntra 内部链接。六个反例分别删图、横移、抬高、移动左页边距图片、移动固定页高图片和遮盖图像。

|样本|横向基准与偏移，单位为磅|纵向基准与偏移，单位为磅|Syntra 的图片落页|
|---|---|---|---|
|`follow`、`raised`|字符 +6|行首高度 +2、−2|1、2、3、4|
|`moved`|字符 +6，段首增加十行|行首高度 +2|2、3、4、5|
|`column`、`left`|栏 +240、左页边距 +8|行首高度 +2|1、2、3、4|
|`top`|字符 +6|上页边距 +8|1、2、3、4|
|`plain`、`plain-left`|字符 +6、左页边距 +8|行首高度 +2|1、2、3、4|
|`plain-top`、`plain-page`|字符 +6|上页边距 +8、页面 +20|1、2、3、4|

`plain` 系列没有脚注，依赖浏览器自然分页。修复前，`plain` 四幅图都重叠在第 1 页的 (41.7, 38.2) 附近。现在字符与行基准分别跟随文字的实际位置。另一轴固定于页面时，先在文字行上取实际页号，再按该页坐标绘图。十组重开前后的逐页文字和像素一致。

LibreOffice 26.8.3.1 在原件和另存件中都将四幅图放在对应文字所在页，两轴的相对位置均通过。六个带脚注的样本均从 1 起编，两轮共 12 项编号差异。页序单独记录。除 `moved` 外，带脚注的五组在 LibreOffice 中的图片落页为 1、2、4、5。`moved` 的图片落页与 Syntra 一致，全文多出一页。以上结果仍需 Microsoft Word 复核。

首次运行给出新目录，复验使用原归档。第三条命令需安装 Word。

```powershell
python -B tests/office/probe_text_anchors.py $out --dotnet $dotnet --soffice $soffice
python -B tests/office/probe_text_anchors.py $out --verify
./e2e/tests/check-office-native.ps1 -Folder $out -WriterTextAnchors
```

#### 自动折行与浮图避让

[十二组样本](probe_picture_layout.py)检查水平正文自动折行和 `wrapNone` 浮图的位置。原件及另存重开件均检查 SDK 结果、绘图顺序和锚点设置，再对照 Syntra 与 LibreOffice 的 PDF。

`bare`、`auto`、`auto-notes` 使用 216 个等宽词，每行 12 个，行距固定为 22 磅，第一页有 144 个词。后两组各在 12 个词前放置按字符和行定位的图片，覆盖行末、换行后的第一和第二个词，以及跨页边界。`auto-notes` 末段还有一条脚注。修复前，X144 已在第 2 页，但其图片留在第 1 页右端。现在测量时将图片与紧随的词一起折行，分片时把行首图片移到新片段。统一字体的固定行距段落用正文的字体计算行高。生成和复验归档时均逐词核对三组 Syntra 打印稿的页码和坐标，带图与无图的全部 216 个词须一致。

[Word 的 AllowOverlap 属性](https://learn.microsoft.com/en-us/office/vba/api/word.wrapformat.allowoverlap)控制是否允许图形重叠。[微软关于移位方向的答复](https://learn.microsoft.com/en-us/answers/questions/195827/%28docx%29-looking-for-rules-how-to-reposition-in-case)未给出完整的排版算法。Syntra 打印时按物理页面汇总正文前后两层中需要避让的浮图。双方都允许重叠时保持原位。其余情况下保留先出现的图片和横坐标，后出现的图片优先下移，页底空间不足时再尝试上移。计算移位时为打印坐标取整留 1 磅间隔。竖向空间不足时保持原来的纵坐标，再依次尝试向右和向左移动。两轴都没有空间时返回错误。移位不写回 DOCX。

|样本|独立检查|
|---|---|
|`allowed`|两张图均允许重叠，上边仍在 66、76 磅|
|`stack`|三张相交图片逐张避让，上边约在 66、95、124 磅|
|`mixed`、`layers`|分别检查后一张、前一张禁止重叠，包含前景与背景分层。横向不相交的第三张图保持原位|
|`sheets`|第二页重复第一页的布局，两页分别计算，位置相同|
|`bottom`|第一张图顶边在 316 磅，第二张上移到约 287 磅，没有跨页|
|`identical`|起点完全相同的两幅图分开，保留两份可见图像|
|`right`、`left`|两张 190 磅高的图片无法纵向排开，第二张图分别横移到约 157 和 307 磅，纵坐标维持 76 磅|

检查器核对页码、可见裁剪框、图像尺寸和非重叠图的四色像素。七个反例分别删图、移动行首图片、重新叠放、拆开允许叠放的图片、移动图层、改变页底图片位置和横向移回高图。生成和复验时还会比较 Syntra 另存前后的逐页尺寸、文字和像素，十二组样本在本机均一致。

LibreOffice 26.8.3.1 对两个带图的自动折行样本都保留了行首与换页位置，但 `auto-notes` 从 1 起编。八组禁止重叠的样本都保留了相交的原始位置。原件和另存件共 16 项重叠、2 项编号差异，仍需 Microsoft Word 复核。

首次运行给出新目录，复验使用原归档。第三条命令需安装 Word。

```powershell
python -B tests/office/probe_picture_layout.py $out --dotnet $dotnet --soffice $soffice
python -B tests/office/probe_picture_layout.py $out --verify
./e2e/tests/check-office-native.ps1 -Folder $out -WriterPictureLayout
```

#### 多图避让与文字环绕

[十组样本](probe_wrap_collisions.py)检查横排正文里图片移动后文字是否仍绕着旧位置排版。打印时先按物理页处理前景、背景和环绕图片，量出避让后的裁剪框，再将环绕区域映射回锚点段落，重新排版。阅读视图没有独立的纸面图层，直接在正文中移动图片。另存 DOCX 时保留原始锚点、环绕方式、裁剪和重叠许可。

每页 72 个编号词，行距 18 磅。检查器按词宽 24 磅、空格 6 磅和各行的可用区间单独推算每个词的位置。其余检查包括图片边界、允许遮挡的图层、文字像素和分页。

|样本|预期|
|---|---|
|`double`、`triple`|图片顶边依次在距纸顶 41、91 和 141 磅处。每两图之间留 1 磅|
|`permitted`|双方都允许重叠，保留 41 和 57 磅的顶边|
|`background`、`foreground`|无环绕的背景或前景也参与避让，只有环绕图片排开文字|
|`band`|上下环绕的第二幅图移位后，第 4 至 6 行空出整行|
|`carry`、`sheets`|第一段仅有 3 个词，第二段文字同时避开两图。另一个样本在第二页重新计算相同的一对图片|
|`through`、`tight`|两图都有透明孔，穿越型环绕允许在孔内排字，紧密型只使用轮廓外的空间|

本机原件及重开件共 20 份通过 Open XML SDK 校验，Syntra 共 22 页，逐页文字和像素相同。`permitted` 限一次成功打印，其余每份至多六次。八个 PDF 反例覆盖重叠许可反转、透明孔误开或误封、整行避让丢失、遮字、擦图和页序颠倒。[六个 DOCX 反例](test_writer_readback.py)另外检查把移位写回锚点、改动重叠许可、图层、轮廓、裁剪及丢失分页。

LibreOffice 26.8.3.1 的 20 份打印稿都有词坐标差异。`triple`、`background`、`foreground`、`carry`、`through` 的原件和重开件各记一次图片相交及一次移位差异。`tight` 两份还出现分页差异。合计 42 项，仍需在 Word 复核。

前两条命令分别生成和复验归档，第三条需安装 Microsoft Word。

```powershell
python -B tests/office/probe_wrap_collisions.py $out --dotnet $dotnet --soffice $soffice
python -B tests/office/probe_wrap_collisions.py $out --verify
./e2e/tests/check-office-native.ps1 -Folder $out -WriterWrapCollisions
```

#### 竖排、跨栏与装订边双侧绕排

[11 组样本](probe_wrap_tracks.py)分别打印原件与回读件。正文用 10 磅 Courier New，每个词宽 24 磅，间隔 6 磅，行距 18 磅。检查器独立计算每个词的位置，校验图框、像素、文字可见性和顺序。软换行和换栏不能写回源文件。

- `right`、`left`、`bottom` 逐词检查从右向左换列、从左向右换列和自下向上书写。图片左上角在纸面 (126, 96) 磅。`hole` 允许 X051 进入透明孔，`solid` 使用相同位图和封闭绕排，`slant` 逐列检查斜边。
- `span` 和 `unequal` 用一张 140 磅宽的图片跨越栏间 20 磅空隙。首栏分别宽 270、240 磅。两组各有 96 个词，第二栏分别从 X051、X050 开始，横坐标均为 392 磅。检查图片在两栏内的可见像素，防止文字位置正确但图被截断。
- `outside` 用奇数页外侧页边距，`inside` 和 `natural` 用偶数页内侧页边距。三者水平偏移均为 −210 磅，图片左边缘应在纸面 96 磅处。`inside` 显式分页，`natural` 在正文前排满 15 行，检验首次测量时图片在纸外的情况。

22 份文件通过 Open XML SDK，Syntra 共 26 页，原件和回读件逐页文字与像素一致。每份装订边样本最多三次成功打印，其余各一次。八个 DOCX 反例修改锚点、距离、轮廓、绕排方向、分栏或分页。六个 PDF 反例分别封孔、反转行进方向、截断跨栏图片、遮盖第二栏首词、删除首页或平移图片。

LibreOffice 26.8.3.1 的 22 份输出均与预期有差异。竖排图片顶边在 126 磅处，`bottom` 的文字从上向下。两份双栏样本的第二栏分别从 X054、X052 开始。装订边样本的图片落在纸张最左或最右侧。脚本为 LibreOffice 单独检查这些坐标，Word 入口始终使用原始预期。

```powershell
python -B tests/office/probe_wrap_tracks.py $out --dotnet $dotnet --soffice $soffice
python -B tests/office/probe_wrap_tracks.py $out --verify
./e2e/tests/check-office-native.ps1 -Folder $out -WriterWrapTracks
```

#### 竖排多栏与逐页脚注

[十二组样本](probe_vertical_notes.py)中，十一组包含 54 行编号正文，另一组使用 168 个等宽词自然折行。纸张宽 295 磅、高 360 磅，正文宽 223 磅，按 18 磅行距每栏容纳 12 行。分页时逐页扣除脚注与一道分隔线，剩下的高度按指定比例分栏，栏间距 16 磅。正文按节指定的方向排版，脚注在纸面底部横排，编号每页从 5 开始。

- `right`、`left`、`rotated`、`bottom` 分别核对 `tbRl`、`tbLrV`、`tbRlV` 和 `btLr` 的首行坐标和前进方向。修复前 `right` 只生成两页，末条脚注超出纸面，`bottom` 缺失测量点。现在四份均为三页，第二页从 V24 开始，第三页从 V48 开始。
- `lines` 把 54 行放进一个段落，检查跨栏跨页的片段和注释归属。`forced` 在 V06 前强制换栏，第二页从 V18 开始。`unequal` 的两栏按 100 比 168 分配可用高度。`three` 每页最多 36 行。
- `blank` 第二页没有脚注，第二栏从纸顶 186 磅处开始。`dense` 第二页有四段脚注，第二栏从约 158 磅处开始。两组第一页第二栏均从约 167 磅处开始。后页的注释数量不能改变首页预留空间。
- `auto` 第一页的两栏各有 47 个词，第二页两栏分别有 47 和 27 个词。每页两处引用和两条脚注分别编号为 5 和 6。检查页底最后一磅及下边距，防止下一页首行的注号露在前一页。
- `long` 在 V25 引用含有 34 个段落的脚注。第二页两行正文后容纳 19 段，第三页在 V26 至 V49 下方继续排入 15 段及 V49 的新脚注。第四页保留 V50 至 V53。检查续注前后的字形方向和每段所在页。

24 份原件及重开件通过 Open XML SDK 校验，`long` 每份最多六次成功打印，其余每份最多三次。Syntra 的 70 页逐页文字和像素一致。检查器核对每行位置、可见墨迹、注号、链接来源和目标、分隔线与脚注。八个 PDF 反例覆盖页序、换栏、比例、方向、擦除正文或脚注、缺失栏线和链接。另有六个 DOCX 反例检查方向、栏宽、换栏类型、引用归属、编号重启与栏距。

LibreOffice 26.8.3.1 对 24 份文件都出现了分页、脚注方向和编号差异，另有 20 项行位置差异。`right`、`bottom`、`forced`、`unequal` 两轮均缺少 V27 至 V38，`dense` 缺少 V26 至 V41，`long` 缺少 V26 至 V33，且续注分割点不同。共记录 106 项差异。按指定范围核对缺失行，其他漏行和漏注仍会失败。第三条命令用于 Word 实机复核。

```powershell
python -B tests/office/probe_vertical_notes.py $out --dotnet $dotnet --soffice $soffice
python -B tests/office/probe_vertical_notes.py $out --verify
./e2e/tests/check-office-native.ps1 -Folder $out -WriterVerticalNotes
```

#### 多栏正文与长脚注

正文使用高 16 磅的独立段落。前两条脚注分别包含 43 段文字和一个有 330 个词的段落，最后一条是短注。编辑件删除前八段后另存并重新导入，检查分栏定义、分栏符和脚注引用。独占一段的手动分栏符另存后仍单独位于 Across00 之前。带浮图的 `writer-columns.docx` 则保留四个行内换栏符。

|样本|正文栏宽与栏距，单位为磅|原件首页各栏行数|编辑件首页各栏行数|原件和编辑件的脚注起始页|
|---|---|---|---|---|
|`column-note`|170、170，间隔 20|16、16|13、12|2、4、6 → 1、4、6|
|`column-note-unequal`|130、210，间隔 20|16、16|13、12|2、4、6 → 1、4、6|
|`column-note-break`|170、170，间隔 20，Middle07 后换栏|16、16|13、12|2、4、6 → 1、4、6|
|`column-note-three`|三栏各 108，间隔 18|17、17、17|17、17、17|2、4、6 → 2、4、6|

原先两栏样本中有脚注缩入单栏、不等宽栏引用与正文错页、手动分栏后两条长注顺序颠倒的问题。现在按实际行组高度排栏，脚注变高时重新分配本页可用空间。长注开始前结束栏组，按整个正文区的宽度排注。单元测试穷举五行的两种行高、四个间隙是否换栏及二至四栏，共 1,536 组，逐组核对可行性与最小栏高。续注末页可以在脚注上方恢复分栏。以上八份 PDF 的每条引用和脚注均从同页开始。检查每个词及三处链接目标，逐栏核对文字横坐标、顺序、分栏线像素和脚注上方的空间。遮蔽分栏线四例、互换栏宽两例、去掉手动分栏一例均须失败。

`pagination.json` 的 `columns` 记录引用与脚注起点的页码及横纵坐标，`left` 记录每栏的实测起点，`turn` 记录换栏处前后两段所在页和横坐标，`first_line_right` 按顺序给出 Wrap000 起首行各词的右边界。可用同一组数值对比 Word、LibreOffice 和本地 PDF。脚注排满正文宽度是当前本地策略，Word 的分栏方式待实测。

按[回读命令](#含浮图的正文与长脚注)可同时生成分栏和浮图对照。Windows 上 LibreOffice 26.8.3.1 另存的八份 ODT 均保留全部正文、引用位置和栏宽比例。四份原件在 ODT 与 PDF 中均首尾脚注对调，编辑件顺序正确。八份 PDF 均从 1 起编，且缺少 After00，其中六份还缺 After01，等宽两栏原件另缺 Closing。三栏编辑件将 43 段脚注全部排在第 2 页的多栏中。回读时独立记录这些差异。

#### 下一栏分节与脚注

在相同纸张、边距和栏布局中，`nextColumn` 让下一节从下一栏开始。上一节已占用末栏时，从下一页首栏开始。两节共用一页时，该页分别计入两节的 `SECTIONPAGES`，在 `NUMPAGES` 中只计一次。后续各节的 `PAGE` 分别从 10、20、30 开始。脚注按页从 5 起编。

沿用上节的三条脚注，原件的三个域都缓存为 999。编辑件删去开头八段后重新导出并回读。Syntra 的六份 PDF 都有六页，三处引用与对应脚注均在同页开始。

|样本|在这些段落后换节|各节页数，原件 → 编辑件|脚注起始页，原件 → 编辑件|
|---|---|---|---|
|`column-note-next` 等宽两栏|Middle07|4、3 → 3、4|2、4、6 → 1、4、6|
|`column-note-next-unequal` 不等宽两栏|Before31、Middle07|1、3、3 → 1、3、3|2、4、6 → 2、4、6|
|`column-note-next-three` 等宽三栏|Before64、Middle07、After03|2、3、3、1 → 2、3、3、1|2、4、6 → 2、4、6|

等宽两栏原件在第 4 页从 `Middle07/4/4/6` 换到 `Across00/10/3/6`，编辑件在第 3 页从 `Middle07/3/3/6` 换到 `Across00/10/4/6`。不等宽两栏的第一处换节跨页，第二处仍在同页。三栏原件的 Across00 位于第 4 页第三栏，编辑件移到同页第二栏。

`pagination.json` 的 `sections` 记录换节前后的实际页栏位置、各节页数、三个域的实测值与期望值以及脚注编号。页码从正文段落所在页推算。反例把 Across00 移回旧栏，或分别篡改末段三个域中的一个，验证本地检查和外部回读均能独立定位错误。

在装有 Word 的测试机运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'column-note-next*.docx'`。脚本刷新域并重新分页，记录每节的[分节类型](https://learn.microsoft.com/en-us/office/vba/api/word.wdsectionstart)、栏数和每个域的指令与结果，再核对实际打印的 PDF。三种布局和 21 个反例只验证了模拟对象，Word 实机结果待补。

Windows 上 LibreOffice 26.8.3.1 的六份 ODT 都保留了正文、引用位置与栏宽比例，但将 `SECTIONPAGES` 标为未处理。原件 PDF 显示 999，编辑件为空。两栏 PDF 均有八页，三栏均有九页。总页数正确，页码未按节重启。不等宽两栏的第二处换节、三栏的全部换节都另起一页。仅等宽两栏的第一条脚注从 5 开始，其他引用均从 1 开始。三份原件均首尾脚注对调。

#### 含浮图的正文与长脚注

分页清单包含四组原件及删除开头六段后另存、重新导入的编辑件。每份都有三条脚注，前两条跨页。按引用 ID 查正文和脚注，按图片关系检查原图、裁剪、位置与环绕。在 PDF 中核对图片页、四角色块、文字避让、脚注分隔线和链接目标。分别遮住两张图片的一角，再单独把分隔线画进浮图，九个反例都应被拒绝。

|样本|正文图片|原件的引用页与脚注起始页|编辑件的引用页与脚注起始页|
|---|---|---|---|
|`continued-float`|普通段落右侧绕排，第二张相对页边定位|2、4、6|1、3、5|
|`ledger-float`|表格内相对段落定位，第二张相对页边定位|1、3、6|1、3、5|
|`ledger-wrap`|表格内两张均右侧绕排|1、3、6|1、3、6|
|`ledger-tall-wrap`|左列跨 32 行合并，右列两处绕排|1、3、6|1、3、6|

修复前，六份表格样本的脚注均延后。普通段落的两份样本均为七页，脚注分隔线与第一张图底部相交。现在两份分别为六页和五页，分隔线位于图片下方。Chrome 偶尔将高一磅的行尾测量链接按可打印边界拆成两段。只对相邻两页上符合剪裁高度的行尾标记取最后一段，普通定位链接重复仍报错。

分页验证完成后，用 `python -B tests/office/body_note_readback.py <soffice> <分页目录> --dotnet <dotnet>` 生成 `body-note-readback/comparison.json`。工具校验六份超长正文、十四份多栏和八份浮图源文件的摘要，额外生成两份只关闭第二张图 `layoutInCell` 的对照，分别记录 SDK、ODT 和 PDF 结果。加 `--require-match` 时任何差异都会导致非零退出。

Windows 上 LibreOffice 26.8.3.1 的四份原件在 ODT 和 PDF 中都对调了首尾脚注，编辑件顺序正确。八份 PDF 均从 1 开始编号，源文件指定从 5 开始。两份 `ledger-tall-wrap` 的 ODT 均保留全部 36 行，PDF 原件缺 Row13，编辑件缺 Row04。两份 `ledger-float` 的 ODT 将第二张图的纵向基准写成 `page-content`，PDF 中图片与 Row12 重叠。只将 `layoutInCell` 改为 0 后，两个 ODT 的纵向基准均为 `page`，PDF 的图片回到页边。Word 对这两种取值的实际排版仍需核对。

#### 并排内表的跨页与脚注

`parallel` 的外表有跨两列的 Overview 表头和一个数据行。左侧 West 有 43 行，行高 16 磅。右侧 East 有 16 行，行高 32 磅。`parallel-reverse` 连同列宽交换两侧的位置。编辑件删去开头六段，另存并重新导入。West 表头引用 35 段长注，B06 引用 31 段长注，A31 引用短注。两侧还有五处 PAGE 域，输入缓存均为 STALE。

打印器按各单元格的实际宽度测量内表行高，纵向合并的行保持在同一组。每一列分别累计高度，表格只占最高一列的空间。换页时重新计算列高，仅重复仍有数据的内表表头。外表行被长脚注打断后重新测量续注的断点。正文和注释的域按源文档中的位置取值，左右两边的内容在打印时可以交替输出。

Windows Chrome 修复前四份样本的首条长注均在第 5 页才出现，表头引用在第 2 页。修复后左右互换不改变下列结果。生成和检查命令见[连续节中的表格与长脚注](#连续节中的表格与长脚注)。

|输入|总页数|West、B06、A31 的引用与脚注起排页|A04、A26、A40 的页码域|B03、B12 的页码域|
|---|---:|---|---|---|
|两份原件|8|1、4、7|3、6、7|3、6|
|两份删段重开件|7|1、3、6|3、6、7|3、5|

[独立检查器](../../crates/export/tests/writer_parallel.py)逐列核对 59 行数据、标题与列的横坐标、各页脚注与正文间距、续页编号热区和链接目标。两种排列各做五个反例，删除 B04、移除 B12 的页码、遮住 West 编号、改错链接和复制链接。Word 验收用[自然分页](#docx-脚注与自然分页)中的命令检查二十四份 `parallel*.docx`。

多行外表样本 `parallel-multi` 在 A21 和 B10 后分别结束两张内表，插入横跨两列的 Pause 行，再以 South 和 North 为表头并排接排其余数据，外表最后一行为 EndGrid。`parallel-multi-cross-reverse` 交换两列，并在外表右侧加入从表头跨到 Pause 行的纵向合并格 Side，下一行跳过该列。South 表头内的 Key 纵向合并到 A22。

打印器在每个外表行组开始时使用上一组实际输出的分片数。两组共页时只算一次外表表头，每组单独计入内表表头并从零开始累计列高。分页处按原网格补齐合并的续格，保留未被合并覆盖的内表数据。检查器分别核对列位置、外表行序和重复表头。多行样本各加两个反例，删除 Pause 行或整条短注。合并样本另删末页的 Side 或 Key，要求定位到合并表头。

Windows Chrome 的首轮多行样本有 9 页，West 在第 2 页，首条长注从第 3 页才起排。交换列并让 Side 跨到第一个数据行后，首条长注推迟到第 5 页，排在第二条长注之后。修复后，含跨到 Pause 行的版本在内，原件均为 8 页，三处引用和脚注在第 1、4、7 页。删段重开件均为 7 页，三处起排页为第 1、3、6 页。原件中的 Pause 和第二组表头同处第 6 页，编辑后同处第 5 页，带 Stamp 的版本则分别在第 5、6 页。

`parallel-text` 和 `parallel-text-reverse` 把 B00 至 B15 放在普通文字单元格中，与含重复表头 West 的内表并排。B06 仍引用长注，B03、B12 保留页码域。每个文字段落高 32 磅。打印器把需要与下段同页的段落一起测量，按各列自己的表头高度计算占用空间。正文首行的文字从单元格顶端起排。首轮打印时，原件的首条长注落在第 5 页，换列后落在第 6 页。修复后 B00 在 West 与 A00 之间起排，首条长注的前两行能放进第一页。原件的引用及脚注在第 1、4、6 页，删段重开件在第 1、3、6 页，两种列序在编辑前后均为 7 页。

`parallel-multi-merge-reverse` 的前两个单元格向下合并一行，右侧 Stamp 格向下合并到第二组内表。第一组后面有一整行仅含合并续格。修复前脚注在第 6、5、8 页，引用在第 2、2、4 页。修复后与多行外表样本的页数、起排页一致。检查器核对 Stamp 仅出现一次，还从 PDF 绘图指令核对 Pause 上方的横线止于合并格左边界。反例分别删除 Stamp 和补画贯穿合并格的横线。

`parallel-covered` 的外层表头纵向合并，覆盖下方 12 磅和 8 磅的两行。West 再覆盖一行 24 磅的内表数据行。`parallel-multi-cross-covered-reverse` 交换列序，South 也覆盖一行，Side 和 Key 的合并还延伸到有数据的行。打印时，合并续格只在第一段表格中计高。翻页后只重复有标题的行。检查器核对 Overview 与 West、West 与 A00、South 与 A22 之间的距离，并检查合并区域内部没有横线。反例分别给外表、内表补画横线，或向上移动 A00。

四份样本修复前脚注均脱页，两份换列样本的脚注顺序也有误。Windows Chrome 打印的两份原件均为 8 页。West、B06 和 A31 的引用和脚注在第 2、4、7 页。删除开头六段后重开的两份文件均为 7 页，引用和脚注在第 1、3、6 页。四份文件的 59 行数据和五个页码域均逐项核对。

无边框表格不再额外占用默认网格线的高度。为核对横线终点和最小行高，带 Stamp 的外表和设最小行高的内外表都在 DOCX 中显式指定 0.75 磅的上、下及内部横线。检查器同时核对重开文件的边线设置。

`parallel-minimum` 给装有两张内表的外表行设置 112 磅最小行高。分页器只在首段设置这个下限，接排的内容先填满同一行的空白。删段重开后，首段约 112 磅，最后一段约 56 磅。`parallel-vertical` 在第三列加入自上而下的 Axis、Tag 两段文字，按整格的实际文字高度计量。`parallel-minimum-vertical-reverse` 交换内表列序，第三列改为自下而上，保留 112 磅下限。最后增加固定 36 磅的外表行，含一张内表和竖排 Edge。打印时只能看到 Seal、Cap 和 Edge。重新导入 DOCX 时还要读到被裁掉的 Cut 和 Hidden。

原件和删去前六段再重开的文件共六份。Windows Chrome 修复前，单设最小行高时，West 在第 2 页而长注在第 5 页。两种竖排样本的首个引用在第 3 页，长注分别到第 6 和 7 页才开始。修复后两份有最小行高的原件中 West、B06 和 A31 与脚注都在第 2、4、7 页。仅设竖排的原件在第 1、4、7 页。删段后，设最小行高的两份重开件均在第 1、4、7 页，仅设竖排的重开件在第 1、3、6 页。反例缩短表格首段、将 Tag 改为横排，或在固定行下方补回 Hidden。

下表是 `table_pages.py` 在 Windows LibreOffice 26.8.3.1 输出中按行名统计的缺失数。重复行不抵销漏行。原件的 A00 和左右互换编辑件的 B00 在基准输出中各出现两次。左右互换原件仅取消外表表头重复时行数恢复，但脚注仍然错序。

|样本|基准|仅外表取消重复|仅内表取消重复|两层都取消重复|
|---|---:|---:|---:|---:|
|`parallel`|33|11|31|11|
|`parallel-edited`|59|58|59|58|
|`parallel-reverse`|54|0|55|超时|
|`parallel-reverse-edited`|34|37|36|36|
|`parallel-multi`|40|10|39|11|
|`parallel-multi-edited`|13|57|11|32|
|`parallel-multi-cross-reverse`|39|16|13|16|
|`parallel-multi-cross-reverse-edited`|34|12|36|10|
|`parallel-text`|33|11|31|11|
|`parallel-text-edited`|57|57|57|57|
|`parallel-text-reverse`|57|57|57|57|
|`parallel-text-reverse-edited`|40|38|39|38|
|`parallel-multi-merge-reverse`|55|16|43|16|
|`parallel-multi-merge-reverse-edited`|35|12|37|10|
|`parallel-covered`|12|12|11|11|
|`parallel-covered-edited`|55|55|55|55|
|`parallel-multi-cross-covered-reverse`|22|22|超时|超时|
|`parallel-multi-cross-covered-reverse-edited`|11|11|11|11|
|`parallel-minimum`|15|11|13|11|
|`parallel-minimum-edited`|59|58|59|58|
|`parallel-vertical`|38|37|38|37|
|`parallel-vertical-edited`|58|58|58|58|
|`parallel-minimum-vertical-reverse`|58|58|58|58|
|`parallel-minimum-vertical-reverse-edited`|36|37|36|37|

行高及竖排的 24 份对照均通过 SDK 检查并生成 PDF。表中不计第三列和固定行的标签，这些另见 `labels` 和 `label_errors`。八份自上而下的对照均保留了 Axis 和 Tag 及其方向。八份自下而上的对照中，四份没有固定行内的任何标签，另四份只能读到 Seal。八份都缺 Axis 和 Tag。对应 ODT 中这些文字和方向均存在。

单行样本统计 59 行。多行样本还统计 Pause 和 EndGrid，共 61 行。带 Stamp 的样本另统计该格，共 62 项。多行合并样本原件的四种输出各少一段注释，按上表的列顺序分别为 ShortNote、Blue017、Blue014、Blue017。基准输出中 A31 在第 4 页，整条短注缺失。读回器按引用记录起排页，并分别报告各列数据和每条注释的缺失、重复与错序。用缺失短注的 PDF 复核时，报告定位到 `missing_notes: ["ShortNote"]`。

批量转换在 `parallel-reverse-once.docx` 写 PDF 时超出 180 秒，终止进程后立即删除临时配置时还遇到 Windows 文件锁。现在 96 份并排内表对照件使用独立进程树和配置目录，同时最多四个，每份限时 60 秒。只有成功生成的 PDF 才从临时目录移入报告目录。超时后等待所属进程退出，保留输入摘要和进程快照，继续其余文件。用超时样本和对应的删段重开件同时复测，输出目录仅有重开件的 PDF 和超时记录，临时配置目录全部释放。

用以下命令单独复测超时文件。它从 `parallel-reverse` 取消两层表头重复，直接在 `word/document.xml` 中依次删去开头 0 至 6 段，另用编辑后重开的文件取消两层表头重复。结果写入 `table-leads`。该目录必须尚未创建。

```powershell
python -B tests/office/table_pages.py "$lo/soffice.com" $out --dotnet $dotnet --lead-sweep --require-match
```

首轮 61 份对照件与上述 8 份定位件均通过 SDK 检查。首轮常规组生成 60 份 PDF。混合单元格及正文合并增加的 24 份对照件也均通过 SDK 检查并生成 PDF。定位组在删除 0、1、3、4、5 段时超时，两组都返回 2。直接删 2 段漏 21 行，直接删 6 段保留全部 59 行，两者的脚注均错序。删 6 段再另存重开则漏 36 行。单独复测删 1 至 6 段的六份输入，超时集合和成功输出中的行、注释与页码记录均一致。复用同一配置目录和复制配置再启动各耗时约 29 秒，未明显缩短新进程的启动与转换时间。检查 `table-pages/timeouts.json` 和 `table-pages/comparison.json`。有超时时返回 2 并标为 `incomplete`，全部生成但有差异时 `--require-match` 返回 1。

#### 并排内表的脚注编号与另存对照

在 Windows LibreOffice 26.8.3.1 中，按脚注和按正文单元格逐项读取 `parallel-multi-cross-reverse.docx` 都耗尽了 120 秒。两次最后记录的位置分别是第三条脚注第 35 段和 B2 内的 A1。两次读取均未完成。改用以下独立命令查看 LibreOffice 另存的 ODT，结果只能说明另存后的结构。无法据此区分导入、排版和另存各阶段的责任。

```powershell
python -B tests/office/parallel_readback.py "$lo/soffice.com" $out --dotnet $dotnet --require-match
```

[检查脚本](parallel_readback.py)取二十四份原件或删段重开件，另加取消两层表头重复的 `parallel-reverse` 和 `parallel-multi-cross-covered-reverse`，以及仅取消内表重复的 `parallel-multi-cross-covered-reverse`。每个输入生成五份 DOCX。第一份保留输入，第二份仅调整脚注定义的排列，另三份分别改写引用和定义的编号，使四组编号覆盖连续、间隔与递增、乱序的全部组合。同一段落仍引用同一条注释。检查 `parallel-readback/comparison.json` 中的引用编号、定义编号、ODT 逐条关联、表头行、数据行和页码域位置。另按物理网格核对合并起点、宽高、所有续格、固定与最小行高、文字方向和被裁切的文字。对取消部分或全部重复表头的十五份输入还分别打印。只要有一份超时，整体结果为 `incomplete`，退出码为 2。

分批复核的 135 份输入均通过四组 SDK 规则。135 份 ODT 中每列的数据标记均完整有序，五个 PAGE 域都在原行。合并范围、1,285 个续格、120 处固定行高、20 处最小行高和 30 个竖排单元格的方向均匹配。按引用出现的先后顺序，读回的注释内容与定义编号从小到大的排列一致。66 份按引用顺序递增编号的输入关联正确，69 份乱序编号的输入均有错配。单独调整定义在 XML 中的先后顺序没有改变关联结果。对照例中，B06、West、A31 原本分别引用 Blue、Gold、ShortNote。编号为 13、21、7 时，另存后依次对应 ShortNote、Blue、Gold。编号为 1、2、3 或 7、13、21 时，三处关联均恢复。

120 份保留内表重复表头的文件中，另存后的表头行均与源文档不同。100 份样本把第一条数据 A00 或 B00 也写入首张内表的重复表头。另 20 份表头覆盖整行的样本中，首张内表失去重复表头。取消内表重复的十五份对照没有这一差异。三组独立打印对照的结果一致。第一组在 `parallel-reverse` 中取消两层表头重复。第二、三组在 `parallel-multi-cross-covered-reverse` 中分别取消内表重复、取消两层重复。下表列出每组的五个结果。组内只改变编号或定义顺序，保留前导十二段。

|按引用顺序排列的编号|定义顺序|LibreOffice 输出|
|---|---|---|
|13、21、7|7、13、21|60 秒超时|
|13、21、7|13、21、7|60 秒超时|
|2、3、1|1、2、3|60 秒超时|
|1、2、3|3、1、2|生成 6 页，漏 36 行|
|7、13、21|21、7、13|生成 6 页，漏 36 行|

十五份输入中，九份超时，六份 PDF 都缺 A16 至 A42 和 B07 至 B15。West 在第 1 页，长注从第 4 页才出现。A31 缺失，短注仍在第 6 页。这六份文件另存的 ODT 都保留了 59 个数据标记，引用与注释内容正确。结合前导段落对照，编号顺序和版面变化都能影响转换是否超时。该组实验没有定位 LibreOffice 内部阻塞点。

#### 区分启动、分页和 PDF 导出耗时

选用上一步 `parallel-readback` 的文件，在同一 UNO 进程中先打印编号递增的对照件，再打印只改动编号的原件。每对前缀分别运行一次直接打印和一次 `--paginate`。后者先让光标跳到末页并读取页数。输出目录须为新目录，`steps.json` 在每次调用前写入阶段和累计毫秒数。只有进程完整退出后才标为 `finished`。单文件 120 秒时限从开始打开算起，涵盖分页、打印和关闭。

```powershell
$prefix = 'parallel-reverse-once'
$inputs = "$out/parallel-readback/$prefix"
& "$lo/python.exe" -B e2e/tests/trace-table-print.py "$lo/soffice.com" "$out/$prefix-direct" "$inputs-dense-ascending.docx" "$inputs-control.docx"
& "$lo/python.exe" -B e2e/tests/trace-table-print.py "$lo/soffice.com" "$out/$prefix-pages" "$inputs-dense-ascending.docx" "$inputs-control.docx" --paginate
```

Windows LibreOffice 26.8.3.1 六次独立连接均耗时约 32 秒。六个递增编号对照件的 PDF 导出各用 44 至 60 毫秒，均缺 36 行。下表是紧接着打开的乱序编号件。漏行数仅统计 A 和 B 两列。

|前缀|直接打印|先跳末页再打印|
|---|---|---|
|`parallel-reverse-once`|导出超时|约 87 秒后读到 8 页，随后在导出时超时|
|`parallel-multi-cross-covered-reverse-inner-once`|导出用时 1.864 秒，8 页，漏 15 行|打开超时|
|`parallel-multi-cross-covered-reverse-once`|导出用时 12.461 秒，7 页，漏 43 行|跳末页或读取页数时超时|

在这组测试中，三次直接打印均已成功打开文档。单独启动命令行转换时，这三份原件都曾耗尽 60 秒。UNO 使用只读方式且已打印过另一份文件，不能把差异单独归因于进程复用。对另一份最小行高样本，普通启动和在独立配置中关闭更新检查均耗时约 31 秒，复用两种配置再启动均约 29 秒。另一次 UNO 连接用时 29.875 秒，连续打开、打印、关闭三份文档共用 1.804 秒。

#### 连续节中的表格与长脚注

在仓库根目录执行 `python -B crates/export/tests/writer_pagination.py ./shared-pagination`，输出到新目录。检查 `pagination.json` 中名称含 `-shared` 的十项。五份原件仅在对照件中插入连续分节符，另外五份删除开头若干段后另存并重开。逐件检查分节位置、页边距、编号、正文顺序、引用链接的目标页和脚注位置。在删段数相同的八组中，还要求有无分节符的分页检查结果相同。

下表记录 Windows Chrome 的 PDF。起排页按引用顺序列出，跨页续注只记第一页。

|样本|删段数|原件|删段重开件|
|---|---:|---|---|
|`page-notes-shared`|6|L11、L15、L49 后分节。第 2 页的 L15 和 L26 编号为 5、6|L11 和 L15 同在第 1 页，跨节编号为 5、6|
|`continued-shared`|6|FirstAnchor 后分节。起排页为 2、3、6|起排页为 1、3、5。第 3 页先排前一条续注，再排下一条长注|
|`header-shared`|10|在首张表和第二张表前分节。起排页为 2、5、6、7|起排页为 1、5、5、6。第 5 页表间段落和第二张表表头的编号为 5、6。重复表头沿用 6，第 6 页新引用从 5 开始|
|`ledger-shared`、`ledger-tall-shared`|3|在表前分节，均在 1、3、6 页起排|普通表为 1、3、5 页，纵向合并表为 1、3、6 页。第 2 页的续注上方放不下重复表头和下一行，第 3 页恢复表格|

运行 `./scripts/test-e2e.ps1 -Grep 'Writer shared notes'`，检查 Chromium 和 Firefox 的编辑预览。在 L00 后插入四行，六处引用的编号从 5、6、7、5、5、5 变为 5、6、5、6、5、6。导出再上传后核对每处引用的页码和编号。预览以引用所在页计数，长注释的实际分片以 PDF 为准。

Windows LibreOffice 26.8.3.1 将十份文件的起始编号均改为 1。除 `page-notes-shared` 外，四份原件的脚注顺序与引用不符。`continued-shared-edited` 的末条引用在第 4 页，脚注在第 6 页才出现。两份 `header-shared` 的重复表头缺编号，原件漏 Value20，编辑件漏 Entry00。普通表原件漏 Key27、Row27，编辑件漏 Row04、Key13、Row13。纵向合并表原件漏 Row27，编辑件漏 Row04、Row13。

对照检查逐件记录上述差异，并要求其余行的文字和顺序完整。在六份 LibreOffice 输出中另删 Value18 或 Row25 均被拒绝。对 Syntra 和 Word 要求所有行都在，三个反例从 PDF 删除 Value20 或 Row27。按上节命令在 Word 复测时，可将循环范围缩小到名称含 `-shared` 的十份文件。

#### 正文总页数域

[正文与表格对照](probe_parity_fields.py)使用两节文档。第一节从逻辑页码 III 开始，第二节在奇数页开始且继承页眉页脚。正文用简单域 `NUMPAGES \# 00`，加粗，写入过期值 997。表格使用复杂域 `NUMPAGES \* ROMAN`，拆分指令并写入过期值 996。删除首段和随后的分页符后，第一节少一页，分节处也无需补页。

|样本|实际页数|空白页|正文|表格|
|---|---|---|---|---|
|body|6|第 4 页|Second/06|Fourth/VI|
|body-short|4|无|Second/04|Fourth/IV|

浏览器对照另在斜杠和域之间输入 `!`，检查保存、刷新、下载、重开后仍显示 `Second/!04`。在 `browser-comparison.json` 的 `body_counts` 核对两个浏览器的四次标记和两份打印结果。另存后的两个简单域应保留指令、字体属性、位置及更新标记，不能把旧页数存回正文。五个失败对照分别漏算补页、用原件 PDF 冒充重开结果、把域移到文字前、显式取消加粗和写回旧值 997。

每个非空白页的页眉、页脚各有两段，距纸边均为 20 磅。空白页不应有任何可见标记。页眉第二段居中，总页数为绿色粗体。页脚先显示居中的两种页码，再显示 Ledger。

|文字|版式|从纸张左边缘量起的预期位置|
|---|---|---|
|Atlas|页眉首段左对齐，13 磅暗红粗体，固定行距 16 磅，段后 3 磅|左页边距 42 磅，加左缩进 18 磅，减悬挂缩进 6 磅，左端在 54 磅|
|页眉竖线|制表位 60 磅，两个制表符分别用于后面的居中和右对齐|102 磅|
|NΩ文Z|第一个制表符后，居中制表位 120 磅|中心在 162 磅|
|East|第二个制表符后，右对齐制表位 240 磅|右端在 282 磅|
|页脚竖线|制表位 120 磅，段落中没有制表符|162 磅|
|Ledger|页脚末段右对齐，11 磅蓝色斜体，最小行距 14 磅，段前 4 磅|纸宽 360 磅，减右页边距 42 磅和右缩进 12 磅，右端在 306 磅|

在原件、删页、保存刷新及另存重开四个阶段，两个浏览器逐页测量四处字形位置和段落格式。原件及重开件的 PDF 逐字检查墨迹、顺序、边距、对齐和字体。制表符两侧的方向控制字符 U+200E、U+200F 不产生墨迹。首次检查误报这些字符不可见，现从测量中扣除控制字符，保留相邻文字和遮挡检查。

N、Ω、文在同一文字片段中指定 Arial、Times New Roman 和宋体。Z 开启 `w:cs`，单独指定 10 磅粗体 Courier New。浏览器检查字素片段的字体、粗细、字号和竖线样式。PDF 检查字形对应的实际字体名，逐行采样两处竖线，检查位置、宽度和连续性。`bands` 中的 `fonts`、`complex_style` 和 `bars_pt` 分别记录这些结果。

另存件检查分节引用、段落和域结果的格式。21 个反例涵盖下列错误。

- 在 DOCX 中合并页眉段落、改变页脚距离、删除域结果颜色、取消悬挂缩进、移动制表位、更改对齐类型、漏写制表符、把最小行距改成固定行距、去掉竖线、替换高位 ANSI 字体或改变复杂文字字号。
- 在浏览器记录中改变第二节页脚对齐、刷新后第一个制表位的实测坐标、竖线数量或中文字体。
- 在 PDF 中平移末页 5 磅、遮盖继承页脚、分别遮盖上下竖线或移动页脚竖线，另用原件的 LibreOffice 记录替换另存件的记录。

正文中的域在编辑模型占一个对象字符。打印时先测量内容页，加上奇偶分节补出的空白页，再用新总数排版。页数变化会重新测量脚注和分节。计数循环或八次测量仍不稳定时，打印报错，编辑器以 `?` 标出无法确定的值。

LibreOffice 26.8.3.1 转换两份原件及各自的另存件后，Atlas 和 Ledger 的样式均保留，页眉总页数缺少绿色粗体（`missing_header_count_style`）。表格分别显示 VI 和 IV，正文也使用 VI 和 IV，未应用补零格式（`body_ignored_picture`）。节页数在原件中为 996，另存后为空。长样本两次转换均未输出空白页。四份 PDF 均未测到两条竖线。NΩ文Z 从页眉竖线位置开始，East 提前至居中制表位。Ω 和 Z 使用 Arial，Z 缺少复杂文字字号和粗体。在 `parity-fields/report.json` 中分别核对 `libreoffice` 和 `libreoffice_reopened`。每页的 `bands` 记录标题、署名和总页数字形的实际样式，另记字形边界距纸边和相邻行的距离。图形边界测得的间隙包含字体自身的留白，不能直接当成 DOCX 段距。

用 `-WriterParity` 在 Word 同时核对原件和 Syntra 另存件。除了打印，脚本还从 Word 对象模型读取两节的段落数、对齐、段距、行距与规则、左右及首行缩进、制表位、距纸边距离、标题文字和第二节的 `LinkToPrevious`，记录在原生报告的 `running` 中。[模拟检查](test_office_fixture.ps1)会断开继承、减少段落及改变位置、对齐、段距、标题、缩进、行距值、行距规则、制表位位置和类型，也会改变或删除页脚竖线。13 项反例只验证检查逻辑，实际效果仍需在 Word 中复核。

#### 页眉制表位

[分节对照](probe_parity_fields.py)从四页的 `body-short` 派生八份样本。页眉去掉竖线，将混排文字换成 North，保留第一节的两个制表符与第二节的继承关系。对照原件与另存件的 XML、四组 SDK 规则、Syntra 打印和 LibreOffice 转换的逐页坐标。下表单位为磅，位置均从纸张左边缘量起。

|样本|两个制表位|预期位置|Syntra 重开|LibreOffice 26.8.3.1 重开|
|---|---|---|---|---|
|running-leader|左对齐 90，带点状前导符的小数点对齐 210|132、252|132、251.99|132.1、252.1|
|running-mid|中点前导符|132、252|132、251.99|132.1、252.1|
|running-hyphen|短横线前导符|132、252|132、251.99|132.1、252.1|
|running-thin|下划线前导符|132、252|132、251.99|132.1、252.1|
|running-heavy|粗线前导符|132、252|132、251.99|132.1、252.1|
|running-rtl|从右向左，距右侧版心起点 90、210|228、108|228、108|227.95、107.91|
|running-grid64|无显式制表位，默认间隔 64|106、170|106、169.99|106.1、170.1|
|running-grid72|无显式制表位，默认间隔 72|114、186|114、186|114.1、186.1|

从左向右的样本取 North 左边界和 18.50 的小数点或 East 左边界。从右向左的样本取 North 和 East 的右边界。用六倍分辨率检查两列间的墨迹。普通点和中点按高度区分，实线检查连续性和粗细，短横线检查间距及每条完整线段的宽度。首轮短横线有一段宽度异常，改为平铺独立线段后，每段宽 3 磅。PDF 在整磅位置铺放，间距为 4 或 5 磅。Syntra 细线和粗线实测厚度分别为 0.67 和 1.33 磅，LibreOffice 26.8.3.1 两者均为 0.83 磅。

十个反例包括遮盖前导点、把点改成实线、只缩短一根短横线、混用中点与普通点、混用短横线与中点、双向交换粗细线、误用从左向右的网格、按 72 磅间隔检查 64 磅文件及替换重开后的网格记录。在 Word 用 `-WriterParity -FixturePattern running-leader.docx` 单测小数对齐及前导点。

#### 页码域组合

`folio-fields.docx` 在两节中共用一对居中的页眉页脚。第一节从大写罗马数字 III 开始。第二节改用十进制并继续计数。页眉在文字之间插入 PAGE、带 `\* Arabic` 的 NUMPAGES 和 SECTIONPAGES，页脚对同一个 PAGE 分别指定十进制和小写罗马数字。简单域和跨 run 的复杂域分别提供错误缓存 997 和 996。检查另存件的域顺序、开关、引用、继承、分页符和分节位置。

|输入|页眉中的页码|总页数|各节页数|最后一页页脚|
|---|---|---|---|---|
|原件|III、IV、V、6、7|5|3、2|F7+vii.|
|删去首段和其后的分页符，另存后重导入|III、IV、5、6|4|2、2|F6+vi.|

[独立判据](../../crates/export/tests/writer_folios.py)逐页检查纸张、正文、居中位置和每个字形的可见性。单独替换 PDF 中的页码、总页数、节页数或罗马数字大小写都必须被检出。浏览器按当前编辑视图测得的节位置和页数显示，继承与域格式规则与服务端共用。编辑视图的纸张高度仍取第一节，混合纸张的精确页码以打印输出为准。

Windows LibreOffice 26.8.3.1 打开原件时所有节页数都显示为 996，打开不带缓存的另存件时该处全部空白。两份文件的其余文字、页码、总页数和位置通过对照。以下命令从分页输出的原件分别改变第二节起始页码与 NUMPAGES 的数字格式，并在默认模式与保留空白页模式各导出一次。命令还用下文的条件域样本执行 Syntra 打印和 LibreOffice 对照，需先准备分页测试使用的 Chrome 和前端资源。使用没有 `folio-pages` 子目录的输出目录。严格模式下，旧值或空白导致非零退出。结果写入 `folio-pages/comparison.json`。

```powershell
python -B tests/office/folio_pages.py "$lo/soffice.com" $out --dotnet $dotnet --require-match
```

四份页码重启对照均通过四组 SDK 规则。第二节延续页码时两种导出均有 5 页。第二节从 11 重启时，默认 PDF 仍有 5 页，保留空白页则可见第 4 页为空白，物理总数为 6。两种导出的总页数字段均按 6 计。未指定格式时首节分别显示 V 或 VI，显式指定十进制时为 5 或 6。四种输入的两轮导出都保留旧节页数 996。Word 还需在相同文件上核对自动补页和域的默认格式。

#### 页码域的数字格式

`folio-pictures.docx` 由 [writer_folios.py](../../crates/export/tests/writer_folios.py) 直接生成。原件首节从 IX 开始，第二节改为十进制，继承同一对页眉页脚。页眉中的 PAGE 使用 `\# "'A&B'000"`，NUMPAGES 使用 `\# "'of '00"`，SECTIONPAGES 使用 `\# 00`。页脚用分节编号和 `\# 00.00` 并列显示同一页码。检查简单域中的 XML 实体、被拆到两个 run 的引号内文本、顺序、分节起点和格式指令。两个错误缓存值都不能进入正文或最终页码。

|操作|页数|各节页数|第一页页眉|最后一页页脚|
|---|---|---|---|---|
|导入并打印|5|3、2|`P[A&B009]/of 05-S03!`|`F13+13.00.`|
|删除首段及分页符，导出 DOCX 后重开并打印|4|2、2|`P[A&B009]/of 04-S02!`|`F12+12.00.`|
|在原件第四页的 Fourth 中插入分页符，保存并重载编辑器|6|3、3|`P[A&B009]/of 06-S03!`|`F14+14.00.`|

前两行逐页核对 PDF 的可见字符、空格和位置。六个反例分别删除页码前导零、更改引号内文字、删除文字后的空格、替换总页数、替换节页数、去掉小数位。第三行使用 `Writer page pictures` 用例在 Chromium 和 Firefox 中核对全部页眉页脚，确认 `nextPage` 分节留白未变成手动分页符。

该样本使用小数点和千位逗号。文档设置另见[域的地区分隔符](#域的地区分隔符)。单元测试另覆盖空格占位、截取低位、正号、零值分支及溢出宽度。格式项含义见 [Microsoft 的域结果格式说明](https://support.microsoft.com/en-au/word/format-field-results)。页眉页脚中的编号引用见[按页引用正文序列](#按页引用正文序列)。正文见[正文序列编号](#正文序列编号)。

Windows LibreOffice 26.8.3.1 忽略数字格式，原件第一页显示 `P[IX]/V-S996!`，删页另存件显示 `P[IX]/IV-S!`。仅当全部页的内容与这组观测相符时，LibreOffice 对照才记录为 `different`。本项目和 Word 的检查均按上表执行。

#### 正文序列编号

[folio-sequences.docx](../../crates/export/tests/writer_folios.py) 按 ECMA-376 第一部分 §17.16.5.56 和 §17.16.4.2 组合 SEQ 和数字格式。首段的 `SEQ Figure \r 9` 从 9 开始。下一页的复杂域在两个 `instrText` 中写入指令，用小写名称引用同一序列，按大写罗马数字显示。表格单元格中的简单域继续计数。最后一页在 NUMPAGES 和 `=12/2` 的数字格式中用反引号引用前序编号。原件故意填入错误缓存 996、997。

|操作|页数|正文与表格编号|总页数字段|算术字段|
|---|---|---|---|---|
|导入后打印|3|9、X、11|`03 Fig 11`|`6@11`|
|删除首段和分页符，另存 DOCX 后重开打印|2|I、2|`02 Fig 2`|`6@2`|
|在原件的 Fourth 中插入分页符，保存并重载浏览器|4|9、X、11|`04 Fig 11`|`6@11`|

前两行逐页核对所有文字、空格和换行。另存件的四个域必须标记为需要更新，缓存为空，单元格里的域仍属于原表格。五个 PDF 反例分别篡改起始编号、表内编号、总页数和两处序列引用。另有四个 XML 反例将递增改为重复、更换引用名、注入旧缓存和取消更新标记。第三行由 Chromium 和 Firefox 的 `Writer body page counts and SEQ` 用例检查。浏览器上传原件和打印原件按 SHA-256 核对。Rust 另测域移动、隐藏、重复、分级重启、引号内原文和未知引用。

Windows LibreOffice 26.8.3.1 在另存件中将未带开关的 `SEQ Figure` 显示为空，单独改成小写仍为空。导出明确写 `\n` 后，表内编号为 2。该版本原件末页的两行是 `Ref=3`、`Value=996`，另存件是 `Ref=2`、`Value=`。对照程序只在逐页符合这组观测时记录相应差异。Word 实机脚本先核对原件 5 个域、另存件 4 个域，再执行 `Fields.Update()`、重新分页并按上表检查打印结果。

#### IF 的书签与表格引用

[folio-references.docx](../../crates/export/tests/writer_folios.py) 故意在域结果中写入 991 至 997 之间的错误值。按 [Word IF 说明](https://support.microsoft.com/en-us/word/field-codes-if-field)验证裸书签名、带引号的文字和嵌套域，按 [Word 表格公式说明](https://support.microsoft.com/en-gb/word/use-a-formula-in-a-word-table)验证 A1 与 RnCn 单元格。书签 `TotalPages` 只包住末页的 `NUMPAGES`，`Fruit` 只包住 Orange。页脚将嵌套的 `REF Fruit` 与 `"Or*"` 比较。

|操作|正文前向引用|页眉|页脚|A1 大于 10|A1 乘二等于 24|
|---|---|---|---|---|---|
|原件三页，A1 为 12|Three|Long|Citrus|High|Double|
|删掉首页，另存为两页|Other|Short|Citrus|High|Double|
|浏览器插入分页符并把 A1 改成 120|Other|Long|Citrus|High|Changed|

分页脚本逐页核对前两行，单独解析另存件中两个书签的范围和域指令树，并分别篡改五处 PDF 结果和六处 DOCX 指令或标记。浏览器用例 `Writer body page counts resolve IF references` 在保存后、刷新后和重新导入 `references-edited.docx` 后检查第三行。Rust 回归另查两侧操作数、中文书签内容的字符边界、嵌套表格作用域、行首空缺列、未分页的占位符、失效引用和循环依赖。

在 Chromium 161.0.8219.4 和 Firefox 162.0.1 中，分页后总页数为 4，正文先切换到 Other。把 12 改成 120 后只改变乘二分支。两份重新导入的下载件字节一致，独立检查器还核对 A1 的内容、三个分页符及五个阶段的域结果。原件、删页另存件及两份下载件均通过 Open XML SDK 3.5.1 的四组检查。

Windows LibreOffice 26.8.3.1 打印原件时，页眉和页脚保留 991、992，表格保留 997、993。另存件显示两页，页眉、页脚和两处表格域均为空，正文仍为 Three。两份均能显示 Name=Orange。只有在 LibreOffice 路径上逐页符合这些观测才记录为 `different`。Word 脚本更新正文和页眉页脚域后按上表核对。

#### 连续编辑视图的自然分页

运行 `./scripts/test-e2e.ps1 -Release -Grep 'Writer body page counts flow'`。独立构造的 [folio-flow.docx](../../crates/export/tests/writer_folios.py) 使用 360 磅的方形纸张，上下各留 60 磅。正文包含一段 320 个词的文本、32 行表格和末段。第 7 到第 9 条数据共用一个纵向合并单元格，第 19 条跨越多页。页眉和页脚各有一个页码域，正文共有 34 个域。

用浏览器的文字选区逐行测量位置，检查所有可见正文位于各页的 80 到 400 CSS 像素内，容差 1 像素。续页表头不能遮住文字或参与编辑。删除前 160 个词后，检查页数减少，再刷新和重新导入下载件。Windows 上两款浏览器都从 10 页变为 8 页，续页表头从 7 处变为 6 处。跨平台检查使用实际行框和页码的对应关系，允许不同字体造成换行差异。

汇总脚本读取 `browser-flow.json`，将页边距、表头、合并行、超高行首尾页码和页数与 `flow-saved.docx` 的逻辑结构分别核对。另存后应只有一个表头、完整的合并标记和原有域，不允许写入硬分页符。用侵入页脚、缺失表头、沿用编辑前的页数、用原件替换下载件和缺少一种浏览器五个反例检查判定。原件和两个下载件也各自经过四组 SDK 校验。

用 `Writer body page counts inside nested tables` 检查 [folio-tables.docx](../../crates/export/tests/writer_folios.py)。外表 X 的同一行并排放置 A、B，A 的跨列单元格再放 C。四表分别有 12、33、20、24 行，每张表的两行表头与第一行数据共用一个纵向合并单元格。正文有 79 个 PAGE 和一个 NUMPAGES。检查每行所处页、相邻表头的位置和宽度、页眉页脚、正文边界和域结果。表头副本只显示两行，编辑区保留三行合并。把 C00 改成 C00! 后依次检查编辑结果、刷新和重新导入。Windows 上 Chromium 与 Firefox 都排出 10 页，X、A、B、C 分别重复 9、8、2、4 次。

[独立检查](nested_tables.py)读取 `browser-tables.json`、`tables-saved.docx` 和编辑前后的服务器 PDF。逐层检查 XML 的列宽、行数、表头、合并、单元格文字、域指令与嵌套位置。按 PDF 正文行号反推每张表的起止页，核对每页表头、页码及所有标记的出现次数。原件和两份下载件另经四组 SDK 校验。服务器打印的原件和编辑件均为 10 页。逐词检查所在纸张区域和实际墨迹。九项反例覆盖白色遮盖、缺少续页表头、行进入页边距、重开后内容回退、原件冒充下载件、XML 缺少表头或纵向延续标记、打印件错配和浏览器缺失。

LibreOffice 的记录保存在 `tables-readback/`，复核结果见 `nested_tables.libreoffice`。Windows 26.8.3.1 和 26.2.7.3 打开三份文件均打印 7 页。X 和 B 的表头齐全。原件 A 在第 2 至 6 页缺表头，两份下载件 A 在第 2 至 7 页缺表头。三份 C 均缺第 3、4 页表头。只单列 A 和 C 的整组续页表头缺失，部分缺失、错误页码、重复或缺行都会使检查失败。

在安装 Microsoft Word 的 Windows 桌面保留汇总文件和同级 `tables-readback/`，执行 `./e2e/tests/check-office-native.ps1 -Folder $out -WriterTables`。逐件核对来源摘要，在副本上重新分页并导出 PDF。检查 `office-native-*.jsonl` 中的 `provider`、`version`、`render`、`pdf_sha256` 和 `tables.ranges`。Word 验收要求所有表头完整。当前仅用服务器打印件模拟三次导出，仍需 Word 实测。

用 `Writer body page counts with tracked breaks` 检查含修订的行内分页。[folio-break-flow.docx](../../crates/export/tests/writer_folios.py) 的同一段落包含三段各 224 个词的文字，中间各插入一次带独立作者标记的分页。检查分页符恰好跨到下一页的正文起点、所有实际行框都在页边距内、页面顺序单调、没有多余空页、正文仍是一个段落且文字完整。刷新后拒绝全部修订，再次分页、检查保存并刷新。Windows 上 Chromium 和 Firefox 均通过，输入件也通过四组 SDK 规则。

`inline-break-readback` 保存独立 LibreOffice 观察记录和两份打印件。Windows LibreOffice 26.8.3.1 和 26.2.7.3 都读到三个普通段落，修订数为零。接受、拒绝均为六页，三组文字各占两页，分别在 N169、M152、S186 后自然换页。汇总把这种结果标为 `untracked_run_breaks`。逐页校验页眉、页脚、正文顺序、段落边界与是否有空页，允许因字体不同改变换行位置。替换作者、漏掉段落或篡改打印件摘要都必须失败。

#### 段落编号与相对位置

[folio-crossrefs.docx](../../crates/export/tests/writer_folios.py) 用同一编号实例连接首页的 Intro 和第二页的 Main。第二级格式只显示字母和右括号。书签 `Tip` 包住第二级的 Leaf。按 ECMA-376 第一部分 §17.16.5.51，位置开关与编号组合时，将相对位置附在编号后。用例故意将缓存设为 996 或 997，并颠倒部分开关的顺序。

|正文|指令|原件|删去首页并重开|
|---|---|---|---|
|Forward|`REF Tip \r \p`|Part 2.a) below|Part 1.a) below|
|Local|`REF Tip \n \p`|a) below|a) below|
|Near|`REF Tip \r \p`|a) above|a) above|
|Full|`REF Tip \w \p`|Part 2.a) above|Part 1.a) above|
|Trim|`REF Tip \w \t`|2.a)|1.a)|
|Title|`REF Tip`|Leaf|Leaf|

另用三级编号验证起始值覆盖、模板已含祖先编号、罗马数字、分支切换和书签内的位置错误。当前层的格式已经包含父编号时，全路径只补缺少的层级。相对编号按同一列表的祖先位置判断公共层级。去掉文字前缀时保留序号生成的字母和标点。互斥开关保留原来的可见文字，并记录导入损失。

浏览器在 Fourth 段内增加分页符，再删除 Leaf 的末字母。刷新和重新导入后仅 Title 变为 Lea。DOCX 检查器核对指令、目标层级、书签两端和缓存清除。Word 对照先更新域，再按页核对打印结果。

Firefox 原先在恢复滚动后把前两个分页间距减为零，导致四页变成五页。现在每次改动分页间距时，按同一次布局中的纸张和内容位置计算差值。用例主动滚动到最后一个分页符，重新加载后还要检查每处间距均大于零。检查器拒绝了 6 个破坏编号模板、指令、书签的 DOCX 反例和 5 个替换编号或位置的 PDF 反例。

Windows LibreOffice 26.8.3.1 打印原件和删页另存件时，带位置开关的四个结果只有 below 或 above。Trim 中保留了 Part，父编号仍从 2 变为 1。Word 脚本把每条指令和实测结果写入 `field_results`，并分别检查字段数量、更新返回值及打印文字。

#### 表格区域与书签位置

[folio-ranges.docx](../../crates/export/tests/writer_folios.py) 在第二页放置四行三列的表格。首行 90、80、70 标记为重复表头。书签 `Fees` 从第一个单元格的文字之前延伸到最后一个单元格的公式之后。表前和表后的 `REF Fees \p` 分别返回 below 和 above。按 ECMA-376 第一部分 §17.16.5.51 的位置语义，域在书签内部时报错。

[Word 表格公式](https://support.microsoft.com/en-gb/word/use-a-formula-in-a-word-table)的方向参数排除表头。ECMA-376 第一部分 §17.16.3.5 还要求遇到非数字或空白时停止，紧邻的首格为空时计零。位置参数用于 SUM、PRODUCT、COUNT、AVERAGE、MIN 和 MAX。另一组测试覆盖整行、整列、当前行列、多个方向、带小数逗号的值、分号参数、公式自身位于选区内、跨表限定和 32 行累计计算。

|单元格或正文|输入|原件与删掉首页的另存件|把 A2 从 2 改成 20 后|
|---|---|---|---|
|C2|`=SUM(LEFT)`|5|23|
|C3|`=PRODUCT(LEFT)`|20|20|
|A4|`=SUM(ABOVE)`|6|24|
|B4|`=AVERAGE(ABOVE)`|4|4|
|C4|`=SUM(A2:B3)`|14|32|
|Total|`=SUM(Fees R2C1:R3C2)`|14|32|
|First|`=Fees A2*2`|4|40|
|Row|`=SUM(Fees R2)`|10|46|
|Column|`=SUM(Fees C2)`|92|92|
|Cell|`=SUM(Fees C2:C2)`|5|23|

独立检查器核对去除缓存后的十二条指令、每个公式所在的单元格、表头属性及书签两端。浏览器在 Fourth 段内增加一个分页符，再编辑 A2。保存后刷新页面并将下载件重新导入，均须符合最右列。人工对照时，Word 先更新正文域并重新分页，再核对每页文字。

[微软说明](https://support.microsoft.com/en-gb/word/use-a-formula-in-a-word-table)列出 RnCn 和 A1 两种写法，未说明重名时哪种优先。Syntra 将聚合函数中独立成参的 `R2` 和 `C2` 分别解释为第 2 行和第 2 列。`C2+0`、`(C2)` 和 `C2:C2` 均指第 3 列第 2 行的单元格。整行和整列也可写作 `2:2` 和 `B:B`。当前位置用 `R`、`C`。显式选区包含表头，并排除公式所在的单元格。

区域样本的 10 份 DOCX 和 8 份 PDF 反例全部被拒绝。上述三个引用样本在 Chromium 和 Firefox 中分别导出的文件摘要逐对相同。6 份下载件、3 份原件、3 份删页另存件通过 SDK 3.5.1 的 Office 2016、2019、2021 和 Microsoft 365 检查。验证器逐一拒绝缺少浏览器结果和用拆页阶段冒充重开结果的证据。

Windows LibreOffice 26.8.3.1 在三页原件和两页另存件都正确打印了 below、above 和 C 列三条公式。A4、B4 的结果为 96、29.33，与包含首行的计算相符。五个跨表字段在原件中交替显示 997 和 996，去掉缓存后均为空。对照器只在 LibreOffice 路径逐页匹配这两份输出时标记差异。Syntra 和 Word 验收仍使用上表。

#### 按书签引用序列编号

[folio-bookmark.docx](../../crates/export/tests/writer_folios.py) 验证 ECMA-376 第一部分 §17.16.5.56 的可选书签参数。表格中只有编号域在书签 `_RefTarget` 的范围内。表格前的引用按罗马数字显示，表格后的引用按十进制显示，并嵌入乘法公式。后面紧接一个重复域，用来检查读取书签是否意外推进了序列。

|场景|表格前的引用|表格前一项|表内目标|表格后一项|反向引用|乘二|重复域|
|---|---|---|---|---|---|---|---|
|从 8 开始，打印 3 页|X|9|10|11|10|20|11|
|删除首段和分页符，另存并重开，打印 2 页|II|1|2|3|2|4|3|
|在 Fourth 中插入分页符，浏览器重载后共 4 页|X|9|10|11|10|20|11|

打印检查逐页核对所有行。另存件的书签起止 ID 必须配对，两个标记必须紧贴单元格中的目标域。五个 XML 反例修改书签名称、终点 ID、前向引用、公式引用和递增开关。五个 PDF 反例修改前向引用、目标、反向引用、乘积和末尾重复值。Chromium 与 Firefox 通过 `Writer body page counts resolve named SEQ` 检查重新分页和保存重载。再在目标前插入一个 🌙，保存后核对书签范围从 [5, 6) 变为 [6, 7)，并检查重载后编号仍为 10。

Windows LibreOffice 26.8.3.1 对原件的前向引用、反向引用和乘积分别输出 997、996、996993，另存后三处均为空。仅该组逐页结果会被记录为已知差异。在 Word 中显示隐藏书签，确认目标范围只含一个域，执行域更新和重新分页，再比对上表的前两行。

#### 按页引用正文序列

[folio-running.docx](../../crates/export/tests/writer_folios.py) 验证 ECMA-376 第一部分 §17.16.5.56 的 `SEQ item \c` 以及 §17.16.4.2 的数字格式。页眉左半用大写罗马数字引用 Item，右半用两位页码和反引号引用同一编号。页脚将 `SEQ Item \c` 的结果乘 2。两节共用同一对页眉页脚，第一节从 8 开始，第二节在奇数页重启为 1。

项目以本页正文结束时的编号为准。同页多次写入取最后一次，空白补页不显示页眉页脚。没有写入的内容页沿用前页编号。页眉页脚只读，正文 IF 仅执行选中的分支。单元测试另查隐藏写入、未定义编号、跨名称隔离及按任意顺序回读。Word 对同页多处写入的选择仍需实测。

|场景|正文编号|各内容页页眉|各内容页页脚|
|---|---|---|---|
|原件，第 4 页空白|4、5/6、Next7、8|HIV/08-4、HVI/09-6、HVI/10-6、HVII/01-7、HVIII/02-8|F8、F12、F12、F14、F16|
|删除首段和分页符，另存 DOCX 后重开|1/2、Next3、4|HII/08-2、HII/09-2、HIII/01-3、HIV/02-4|F4、F4、F6、F8|
|在原件 Fourth 中间插入分页符并重载，第 4 页空白|4、5/6、Reset12、13|HIV/08-4、HVI/09-6、HVI/10-6、HVI/01-6、HXII/02-12、HXIII/03-13|F8、F12、F12、F12、F24、F26|

前两行逐页核对 PDF 的正文、页眉页脚、对齐、字形可见性和空白页像素。另存件检查两节的继承关系和各部件的指令树。六个 XML 反例篡改正文、页眉或页脚指令，五个 PDF 反例改写前序编号、下一页编号、页码重启后的引用、分支或正文尾号。第三行在 Chromium 和 Firefox 验证。Word 脚本分别更新正文与页眉页脚，再重新分页并导出 PDF。

Windows LibreOffice 26.8.3.1 导出原件时少了空白页。Pair 和 Third 两页的页眉编号仍为 IV，页脚是 F4993。另存件这两页显示 II 和 F2。原件与另存件都同时输出 IF 两个分支，尾号为 13。对照程序逐行核对两组已知输出和各页可见文字的位置，仅相符时标记为 `different`。

#### 正文嵌套公式

[folio-nested.docx](../../crates/export/tests/writer_folios.py) 的首段把 Item 设为 9。第二页先在内层公式中把 `NUMPAGES` 与下一个 `SEQ Item` 相加，再由外层乘 2，按三位数显示。紧随其后的 `SEQ Item \c` 检查同一个编号是否被分页重试重复推进。末页 IF 比较总页数的两倍是否至少为 6。输入故意写入 991 至 994、996、997 作为旧结果。

|操作|总页数|Result|Repeat|Branch|
|---|---:|---|---|---|
|原件导入并打印|3|026|10|Long|
|删除首段和分页符，另存 DOCX 后重开并打印|2|006|1|Short|
|在原件的 Fourth 中插入分页符，保存并重载浏览器|4|028|10|Long|

前两行由分页验证器逐页核对 PDF。检查器直接从另存件的 `fldChar` 和 `instrText` 恢复两条指令，检查操作数的归属、更新标记和结果边界。四个 XML 反例破坏结束标记、总页数操作数、IF 阈值或更新标记。四个 PDF 反例引入旧页数、子域旧缓存、多推进一次的序列或错误分支。第三行由 Chromium 和 Firefox 分别执行，核对每个外层域在编辑器中只占一个对象。Word 脚本先更新正文域，再重新分页和打印。

正文、页眉和页脚共享公式及 IF 的指令树。每轮排版从正文开头依次求值，IF 只执行选中的分支。正文域按[正文域的实际落页](#正文域的实际落页)求页码和节页数。Rust 测试还覆盖简单域与复杂域混排、三次保存重开、JSON 往返、纯文本导出、十二层上限及超限拒绝。

Windows LibreOffice 26.8.3.1 原件第二页显示 `Result=310994993`，末页显示 `Branch=3Long`。另存件对应两行是 `Result=21`、`Branch=2Long`。两份 Repeat 均正确。检查器仅将逐行符合这些观测的异常输出标记为 `different`，其他错误仍失败。Word 和本项目均使用表中预期。

#### 正文域的实际落页

[folio-locations.docx](../../crates/export/tests/writer_folios.py) 第一节从 VII 起算。表格公式用十进制页码乘 10 加本节页数。第二节从奇数页开始，重启为 21。正文区高 312 磅，四行各高 84 磅，末行自然换页。Check 在页码为 21 时取 Early，其余取 Late。End 为页码、本节页数和物理总页数之和。

|操作|第一节的 Here、Cell、Span|空白页|第二节的 Start、Check、End|
|---|---|---|---|
|导入并打印|VIII、82、2|无|21、Early、28|
|删除首段和分页符，另存 DOCX，重新导入并打印|VII、71、1|第 2 页|21、Early、28|
|在原件 Fourth 中间插入分页符，保存并重载编辑器|VIII、82、2|无|21、Late、28|

三种情况总页数均为 4。打印时，临时链接标记外层域的实际落页。每轮排版都按所在节重算页码、节页数和数字格式，重排出现循环或八轮仍不稳定时返回错误。重复表头按源单元格求值一次。没有分页信息的纯文本转换保留未求值对象。编辑器用段落和单元格在内容页中的位置求值，奇偶补页由同一套分节规则计算。

前两行逐页核对文字，另存件还检查空白页像素、域指令树、表格归属、起始页码和数字格式。四个 XML 反例改写操作数或重启值，八个 PDF 反例分别改写六个结果、在空白页绘图或加入测量链接。第三行由 Chromium 和 Firefox 的 `Writer body page counts follow field positions` 用例执行。Word 脚本更新正文域并重新分页，按前两行核对。

Windows LibreOffice 26.8.3.1 在表格内显示 `** Expression is faulty **`，原件的 Span 和 Check 保留 996、991，End 显示 229964992。另存件缺空白页，Span 和 Check 为空，End 显示 224。对照程序只把逐行吻合相应观测的结果记为 `different`。

#### 条件分支与序列编号

[folio-branch.docx](../../crates/export/tests/writer_folios.py) 先将 Item 设为 7。总页数为 3 时，IF 选择 Next 并递增一次。否则选择 Reset 并重设为 20。Repeat 读取当前编号，Value 通过数字格式引用该编号，Tail 再次递增。若先算完两个分支再选文字，原件的 Repeat 和 Tail 会分别变为 20、21。

|操作|页数|Pick|Repeat|Value|Tail|
|---|---:|---|---:|---|---:|
|导入并打印|3|Next8|8|6@8|9|
|删去 First 和首个分页符，另存 DOCX 后重开打印|2|Reset20|20|6@20|21|
|在 Fourth 中插入分页符，保存并重载浏览器|4|Reset20|20|6@20|21|

前两行检查 PDF 每一行和另存件的 XML 指令树。四个 XML 反例分别改写总页数阈值、重设值、递增和重复开关。四个 PDF 反例替换选择结果、分支后的计数、数字格式引用和末尾编号。Chromium 和 Firefox 分别检查第一页开始到插入新分页符和重载后的五个域。Word 脚本执行正文域更新和重新分页。

纯文本没有物理页数。若因此无法选定分支，保留对象占位，并将该分支可能写入的序列标为待定，直至明确重设或按标题重启。已选定的分支里，如有一个域缺少页数，同级后续编号操作仍会执行。Rust 测试另查多次分页、嵌套死分支和条件计算失败时的序列。

Windows LibreOffice 26.8.3.1 显示 `Pick=820991`，随后是 `Repeat=20`、`Value=997`、`Tail=21`。另存件显示 `Pick=820` 和空的 `Value=`。对照程序只接受逐页完全符合这些观测的差异，均记录为 `different`。

#### 页码域的嵌套条件

`folio-conditional.docx` 由 [writer_folios.py](../../crates/export/tests/writer_folios.py) 构造。页眉在第一页显示总页数，其余页再比较 PAGE 与 NUMPAGES，区分中间页和末页。页脚按 SECTIONPAGES 是否大于 2 选择长节、短节，再追加独立的 PAGE。两节沿用同一套页眉页脚，没有页码重启或数字格式覆盖。原件将 IF 指令拆到多个 run 中，各级域分别写入错误缓存 991、992、993 和 996。

|操作|第一页页眉|倒数第二页页眉|最后一页页眉|第一节首页页脚|第二节首页页脚|
|---|---|---|---|---|---|
|原件打印|`[A&B-5]`|`[Mid-4/5]`|`[Last-5]`|`Long-3/1`|`Short-2/4`|
|删去首段和分页符，另存后重开打印|`[A&B-4]`|`[Mid-3/4]`|`[Last-4]`|`Short-2/1`|`Short-2/3`|
|编辑器在 Fourth 段内插入分页符并重载|`[A&B-6]`|`[Mid-5/6]`|`[Last-6]`|`Long-3/1`|`Long-3/4`|

前两行核对每页的文字、位置、字形和纸张，以及另存件中的域嵌套、比较符、分支顺序、引用与分节边界。四个 PDF 反例分别回填过期缓存、让末页提前出现、让末页继续显示中间页文字、沿用删页前的节页数分支。第三行用 `Writer conditional headers` 在 Chromium 和 Firefox 中验证，保存前后各检查一次。

按 [Word IF 域说明](https://support.microsoft.com/en-us/word/field-codes-if-field)区分整数比较、带引号的字符串比较及 `?` 和 `*` 匹配。测试覆盖省略假分支、转义引号、含数字格式的子域，以及未知子域只保留外层缓存并报告位置。字段的开始和结束在 XML 中可以平级出现，导入及导出另限 12 层。书签求值见[引用用例](#if-的书签与表格引用)。邮件合并数据尚未覆盖。算术与逻辑运算见[页码域的算术公式](#页码域的算术公式)。

Windows LibreOffice 26.8.3.1 的五页原件均显示 `[991]`，页脚以 `996996996Long-/` 开头。无缓存的四页另存件页眉变成 `[]`，页脚以 `Long-/` 开头。检查器仅在 LibreOffice 路径上将整份吻合上述现象的结果记为 `different`，不在不同页间混用预期。Word 检查仍要求完全命中逐页预期。

[页码域组合](#页码域组合)的 `folio_pages.py` 命令还固定相同的五页正文和两节边界，分别生成有错误缓存、无缓存的九对最小样本。页脚另放独立 PAGE 作为对照。下表省略页眉外层的方括号，LibreOffice 两列是每一页的实测值。

|页眉测试|五页预期|LibreOffice 无缓存|LibreOffice 有缓存|
|---|---|---|---|
|常量比较 `1 = 1`|全为 Y|Y|Y|
|PAGE 等于 1|Y、N、N、N、N|空|991|
|PAGE 等于 NUMPAGES|N、N、N、N、Y|空|991|
|SECTIONPAGES 大于 2|Y、Y、Y、N、N|Y|996Y|
|恒真分支中追加 PAGE|Y1、Y2、Y3、Y4、Y5|Y|Y|
|首页分支中追加 NUMPAGES|Y5、N、N、N、N|空|991|
|页码除以 2 的余数等于 1|Y、N、Y、N、Y|1 至 5|1991 至 5991，步长 1000|
|总页数减页码大于 0|Y、Y、Y、Y、N|51Y 至 55Y|51Y 至 55Y|
|AND 判断页码大于 1 且小于总页数|N、Y、Y、Y、N|115、225、335、445、555|每个值后追加 991|

[Syntra 打印测试](../../crates/server/tests/writer_print_probes.rs)分别导入样本和重新导出的 DOCX，两轮共 36 份 PDF、180 页均符合预期。检查 `folio-pages/comparison.json` 的 `conditions`，按样本核对原件、另存件、PDF 摘要与每页标签。四份重启对照、十八份条件域原件和十八份另存件均通过四组 SDK 规则。LibreOffice 只有两份常量样本通过，严格模式退出码为 1。

#### 页码域的算术公式

按 [Word 公式域说明](https://support.microsoft.com/en-us/word/field-codes-formula-field)构造 `folio-arithmetic.docx`。页眉通过 `MOD({PAGE},2)` 判断奇偶。页脚用 `{NUMPAGES}-{PAGE}` 判断是否到末页，非末页再次计算剩余页数并以 `\# 00` 补零。斜杠后为两倍节页数。文档不重启页码。

|操作|两节页数|第一页|第二节第一页|最后一页|
|---|---|---|---|---|
|原件|3、2|`[Odd-1] More-04/06`|`[Even-4] More-01/04`|`[Odd-5] End/04`|
|删去首段和分页符再另存、重开|2、2|`[Odd-1] More-03/04`|`[Odd-3] More-01/04`|`[Even-4] End/04`|
|在 Fourth 段内分页再重载|3、3|`[Odd-1] More-05/06`|`[Even-4] More-02/06`|`[Even-6] End/06`|

前两行逐页检查打印 PDF，并独立检查导出 XML 的域层次、公式、格式开关和缓存。反例分别篡改奇偶分支、剩余页数、末页位置和节页数乘积。第三行用 Chromium 和 Firefox 的 `Writer page arithmetic` 用例检查编辑前、编辑后和重载后的每个页眉页脚。单元测试另查比较、逻辑函数、运算顺序、错误传播及未知引用。公式内嵌的域只能提供一个数值，不能引入运算符。当前不支持书签和表格引用。带符号及小数的公式结果见[公式数字格式](#公式数字格式)。

Windows LibreOffice 26.8.3.1 在原件第一页显示 `[1991]` 和 `5151More-/996993`，末页为 `[5991]` 和 `5555More-/996993`。重开件变成 `[1]` 和 `4141More-/`，末页为 `[4]` 和 `4444More-/`。只有逐页命中该版本的完整输出才记录这组差异。混用两个读取器的页面会失败。严格检查也会拒绝两份带有上述差异的 PDF。

#### 公式数字格式

`folio-decimals.docx` 在页眉计算 `({PAGE}-3)/4`，格式为 `\# "+0.00;(0.00);'zero'"`。页脚将当前页除以总页数，用 `0.0x` 保留两位。斜线后将节页数除以八，用 `0.0` 保留一位。两页的节得到 0.25，检查是否进位为 0.3。格式项按 [Word 域结果说明](https://support.microsoft.com/en-au/word/format-field-results)构造。对于恰好处于中点的值，按绝对值向上舍入。仍需在 Microsoft Word 实测负数中点和地区设置。

|操作|第一页|第三页|末页|
|---|---|---|---|
|原件|D(0.50) R0.20/0.4|Dzero R0.60/0.4|D+0.50 R1.00/0.3|
|删去首段和分页符后重开|D(0.50) R0.25/0.3|Dzero R0.75/0.3|D+0.25 R1.00/0.3|
|在 Fourth 内分页再重载|D(0.50) R0.17/0.4|Dzero R0.50/0.4|D+0.75 R1.00/0.4|

前两行核对原件、导出 XML 和实际打印的每一页。五个反例分别替换负数分支、沿用旧总页数、漏用零值分支、向下舍入中点和删除正号。第三行由两种浏览器的 `Writer signed decimals` 核对。另有单测覆盖小数向整数进位、千位分组、截位、可选空格、分支内的分号和负零。

Windows LibreOffice 26.8.3.1 原件第一、五页分别显示 `D1991 R15992/996993`、`D5991 R55992/996993`。无缓存另存件首末页显示 `D1 R14/`、`D4 R44/`。这些显示值泄露操作数，原件还沿用了旧缓存。只在该项 LibreOffice 对照中逐页全部吻合时记为差异。严格检查拒绝这两份输出。

#### 域的地区分隔符

[ECMA-376](https://ecma-international.org/publications-and-standards/standards/ecma-376/) 第一部分 §17.15.1.23 和 §17.16.4.2 分别规定域的小数符号与数字格式。文档级的 `w:decimalSymbol` 适用于公式常量、嵌套域的数值、IF 比较和 `\#` 数字格式。`w:listSeparator` 分隔函数参数。千位分组由格式中的符号给出。单元测试另查阿拉伯小数和分组符、窄不换行空格、引号内的原文、非法分组及重复设置。缺少任一设置时，按导入者的偏好补齐该项，再解析域。显式小数逗号与地区参数逗号冲突时使用分号分隔参数。反过来，显式参数逗号与地区小数逗号冲突时使用小数点。文档同时写入两个相同的分隔符时拒绝解析。

个人资料页的“Word 域的小数符号和参数分隔符”按账号在本浏览器保存。默认读取浏览器 `Intl.NumberFormat` 的小数符号，点号、逗号和阿拉伯小数符号分别配逗号、分号和阿拉伯分号。浏览器没有提供单独的系统参数分隔符接口，因此选择框允许手动指定组合。API 客户端可在上传 DOCX 的表单中提供 `writer_field_symbols`，值为 JSON 字符串，例如 `{"decimal":",","list":";"}`。缺少客户端偏好时，未声明的小数符号使用点号。服务端不读取宿主机设置。

导入后，符号随文档模型和另存的 DOCX 保存。改变偏好不重算旧文档。根据[微软实现说明](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/fdae3e41-bf95-49de-8c19-4dfc98f3ddf4)，Word 会忽略显式小数符号而读取系统值。Word 对照应分别在两种地区环境下记录实际结果。

[folio-regional.docx](../../crates/export/tests/writer_folios.py) 在设置部件指定小数逗号和分号参数。页眉计算 `SUM(1.234,25;{PAGE})`，格式为 `0.000,00`。页脚以 `0,00` 显示页码加 7,5 的子域，再与 10,50 比较。若按文本排序，8,50 会错误地提前进入 Late 分支。斜线后为 `NUMPAGES`，格式为 `00,0`。

|操作|第一页|末页|
|---|---|---|
|原件打印|H1.235,25 · Early/05,0|H1.239,25 · Late/05,0|
|删除首段及分页符，另存后重开打印|H1.235,25 · Early/04,0|H1.238,25 · Late/04,0|
|在 Fourth 插入分页符，保存并重载|H1.235,25 · Early/06,0|H1.240,25 · Late/06,0|

前两组逐页检查 PDF 字形、位置和正文，核对另存件的设置、域指令和嵌套结构。分别改错小数符号、千位分组、比较分支和总页数均须失败。第三组由 Chromium 与 Firefox 检查编辑前后及重载后的每页标签和保存的设置。三组从第三页起才显示 Late。

[folio-fallback.docx](../../crates/export/tests/writer_folios.py) 保留了相同的域指令，省去设置部件。PDF 回归按小数逗号和分号导入，删页另存后用无偏好的读取器重开，结果须与上表前两行相同。浏览器用例单独指定 `de-DE`，采用文件选择器依次打开该样本、手动改为小数点后导入的 `folio-decimals.docx` 和首件导出的 `fallback-saved.docx`。汇总检查三次实际输入、四组逐页结果和另存件的设置与嵌套域。错误地区、缺少一个浏览器及偏好追溯改变旧文档均须失败。

两个浏览器生成的另存件摘要相同。两份原件经删页和另存后的文件也逐字节相同。Open XML SDK 3.5.1 对上述六份 DOCX 按四组版本规则检查，均无错误。Word 脚本会记录应用程序的小数、千位、参数分隔符，更新页眉页脚域后再核对实际 PDF。

Windows LibreOffice 26.8.3.1 对两组样本给出相同结果。原件第一页为 `H1991`、`1Late/5`，删页另存件为 `H1`、`1Late/4`。四份文件均回显页码并丢失数字格式，原件还保留错误缓存 991。仅在 LibreOffice 路径逐页匹配这些结果后记为 `different`。

#### 奇偶页分节与页码

[奇偶补页对照](probe_parity_fields.py)在同一份页码域组合上只改变分节类型、是否移除第一页和第二节页码起点。Syntra 计入实际补出的空白页来计算 NUMPAGES 和后续连续页码，两节的 SECTIONPAGES 各自只统计内容页。对原件和另存件各做四组 SDK 校验，打印后检查每个页眉、页脚的编号与位置、各页正文和空白页的像素。交换等总页数的重开结果、把补页算进第一节都应使汇总失败。

|样本|补出的物理页|总页数|第一节和第二节页数|第二节起始页码|
|---|---|---|---|---|
|odd|4|6|3、2|7|
|odd-short|无|4|2、2|5|
|even|无|5|3、2|6|
|even-short|3|5|2、2|6|
|odd-restart|4|6|3、2|11|

用 LibreOffice 26.8.3.1 转换五份原件时，总页数、页码与表中一致，但五份均保留旧节页数 996。三份含补页的文档导出 PDF 后都少一张空白页。查看 `parity-fields/report.json` 中的 `cached_sectionpages` 和 `omitted_parity_page`。用安装了 Word 的 Windows 测试机运行 `./e2e/tests/check-office-native.ps1 -Folder $out -WriterParity`，交叉检查五份分节原件、两份[正文总页数域](#正文总页数域)原件、八份[页眉制表位](#页眉制表位)原件及对应的十五份另存件。核对失败时保留已生成的 PDF 和原生检查记录，可用 `-FixturePattern odd-short.docx` 单测一组。

[三节样本](../../crates/export/tests/writer_folios.py)使用 `nextPage`、`oddPage` 和 `evenPage`。首页、偶数页、默认页眉页脚独立继承。第二节只替换默认页眉，第三节不再指定任何部件。简单 PAGE 域和跨两个 run 的复杂 PAGE 指令分别放入过期结果 998 和 999。检查另存件的引用、分节位置、页码起点和域，禁止把过期结果写成正文。

服务端在正文和脚注排稳后，用一次临时打印测出各节的物理起页。奇偶页起点决定是否插入空白页，逻辑页码独立计算。空白页计入页序且不印页眉页脚。首页优先于奇偶页。按页核对文字、字形可见性、位置、纸张和无测量链接。反例删除空白页、在空白页画黑块、替换空白纸张、遮住页码或混入旧页码。测量记录缺失必须失败。

[浏览器用例](../../e2e/tests/writer-revisions.ui.spec.ts)用 `-Grep 'Writer mixed paper sizes'` 单独运行。Chromium 和 Firefox 都在 Cover 中间插入分页符。原件有 8 页，拆分后有 10 页。第 4 页是横向空白页，第 7 页是纵向空白页，North 仍从 21 起算。插入后刷新页面、另存 DOCX 并重新上传，检查每页的纸张尺寸、居中位置、正文距纸张左边 42 磅、上边 60 磅，以及页眉和页脚。文档应只有 5 个手动分页符，分节从正文块索引 5 和 8 开始。

`browser-comparison.json` 的 `folios` 记录两种浏览器在原件、插入、刷新和重开时读到的每页内容，并对照原件、插入后、重开后的三份 PDF。另检查 DOCX 内的正文、分页符、分节属性、页码域与继承关系。分别删除一种浏览器的证据、改写刷新后的页眉、调换空白页纸张、用原件 PDF 冒充重开件，汇总均须失败。

[连续分页符测试](../../crates/export/tests/docx_revision_import.rs)独立构造分节边界在两个分页符之前、之间和之后的三份 DOCX。修改第二段并连续另存两次，检查正文块数量、分页符所属节、页码起点、相邻插入与删除修订的位置。分别接受、拒绝全部修订，再次另存并重开，检查两段文字和分节边界。

Windows 上 LibreOffice 26.8.3.1 默认导出的原件只有 7 页，South 已标为 24，但没有前一张空白纸。两份样本在 UNO 的 `writer_pdf_Export` 中单独设置 `IsSkipEmptyPages=false`，按 8 页复核。以实际导出为据，补出的空白页使用下一节纸张。原件第 5 页为 360 × 450 磅，编辑件第 2 页为 432 × 324 磅。此处比较 Syntra 服务端 PDF 与 LibreOffice 的分页、印出文字及对齐方式。Word 验收沿用相同预期，差异须单独复核。

#### Writer 下载件的失败定位

真实下载件的每个 `*-readback` 目录都保留内容记录、`uno-<sample>.jsonl` 和 `uno-<sample>.bridge.json`。进程活动采样含单调时钟时间，Windows 在权限允许时记录进程累计周期数和读取、写入字节数。连接释放记录来自本次读取进程收到的 UNO 通知。关闭卡住时按同一进程的纳秒时间对齐它与应用退出码和退出信号。累计周期数与进程 I/O 计数不能单独说明等待原因。

父进程在读取程序正常返回、输入及脚本摘要相符、退出记录完整后，才写入 `uno-<sample>.exit.json` 绑定三份记录的摘要。离线重放缺少凭据或摘要不符就停止。读取已成功、随后关闭超时的内容不能重放成通过。Windows 进程记录必须连续保留已跟踪的子进程标识与程序名。即使重算摘要，删除末次采样中的跟踪信息、替换进程名或让应用以非零状态退出都会使复核失败。真实 PyUNO 异常的测试另查失去连接后再次关闭失败时，调用方仍收到原始的 `DisposedException`。

LibreOffice 26.8.3.1 重开两种浏览器的八组下载件后，八组均有退出凭据。接受关闭到观察到连接释放用时 92.88 至 262.55 毫秒，随后到进程树回收用时 141.17 至 561.65 毫秒。负偏移样本分别为 104.98 和 161.73 毫秒。该次没有复现此前的关闭超时。

[字体](../../e2e/tests/writer_fonts_uno.py)、[分页符](../../e2e/tests/writer_breaks.py)、[段落修订](../../e2e/tests/writer_review.py)和[表格及分页](../../e2e/tests/writer_boundaries.py)共用[读回流程](../../e2e/tests/writer_downloads.py)。`font-readback/writer-fonts.json` 和 `break-readback/writer-breaks.json` 在开档、读取、处理修订、打印和关闭前更新 `position`。分页、表格及修订使用同一个开档和关闭流程。失败时在 `boundaries-evidence.json` 或 `writer-evidence.json` 中查看位置和错误，成功后检查结果摘要以及读回脚本、操作脚本的摘要。异常时查看文件名、输入摘要、动作、阶段和位置。读字体时位置含从 1 起算的段落和文字片段序号。处理修订时记录命令和剩余修订数。注释读回记录集合、从 1 起算的对象序号及操作。表格内的路径交替记录单元格地址和块序号，例如 `["B3", 2, "A2"]` 指向 B3 的第二个块中内表的 A2。关闭前先保存原始错误。关闭异常和首次错误同时出现时，分别检查 `cleanup_error` 与 `error`。超时或进程中断可能留下 `running`，只有 `passed` 可供离线复核。

Windows 并行编译和并发打印期间，两次 `--phase calc` 在跨格式重开检查中完成了修订处理，但关闭 LibreOffice 时触发 15 秒硬截止。线程记录分别停在 `process.wait` 和 `taskkill` 的子进程等待，清理程序报告目标进程已无可终止的实例。两轮结束后，重跑该阶段通过。未将这两次中断计作 Calc 通过，也未更改截止时间。

同一修订文件按不同操作重开时，首次快照与后续读取不一致会在 `repeat-open` 阶段停止。预期比对另写 `writer-comparison.json` 和 `boundaries-comparison.json`。检查 `difference` 中的文件、操作、阶段、路径和两侧值。路径按 JSON 数组从 0 起算。例如 `["tree", 2, 1]` 对应第三个块的文字，`block` 另列单元格或列表位置。`["changes", 1, 1]` 指向第二条修订的作者。缺项单独标记，不与空串或空值合并。

`--phase writer` 的末步用 `python -B tests/office/test_writer_readback.py $out` 在内存中分别替换三处重开记录，包括逐条处理后的作者、全部接受后的 B1 文字以及全部拒绝后跨单元格批注的锚点。LibreOffice 26.8.3.1 的实测记录中三处替换均被定位，原文件及采集结果不变。另测六类修订偏差与关闭异常同时发生。

运行 `python -B tests/office/test_writer_readback.py` 模拟正常读取以及打开、段落属性、文字片段、注释查找、嵌套单元格读取、打印和关闭七种故障。另测修订复查的开档、另存和关闭三种故障，要求记录首次异常，关闭只执行一次。实际内容比对见[字体](font_readback.py)、[分页符](break_readback.py)和[注释表格](note_tables.py)。UNO 的字体或字号不符时，报告要给出文档、段落、片段、文字、字体槽、预期值和实际值。分页符反例需命中指定的文档、修订动作和检查项。在联合验证失败时，从 CI 的 `office-comparison` 产物查看 `browser-comparison.json` 的脚本、行号、函数和错误详情，再回查两份读回记录。

#### 四级编号和分节网格

[独立生成器](../../crates/export/tests/make_writer_numbering.py)写入 17 个段落。两个编号实例共用四级十进制定义。第二级连续计数，第三级仅在顶级段落出现时重启，第四级使用默认重启规则。两个实例的第三级各从 8 和 2 开始。判定依据见 [Word 的重启规则](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/140a2cd9-2f26-456d-9760-ae6ecef4e8b5)和[实例起始值](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.wordprocessing.startoverridenumberingvalue?view=openxml-3.0.1)。

运行 `cargo test --locked -p syntra-export --test docx_typography_regressions`。检查每段的编号和行高、上级跳级、非法重启值、实例覆盖、文本编辑和两次另存。三节用例中第一节和末节的网格为 14 和 19 磅，1.5 倍行距应得到 21 和 28.5 磅。中间一节无网格。文档保留自动行距、字距、固定值、最小值和显式禁用网格的属性。

运行工作区证据收集后，[独立读取器](../../crates/export/tests/writer_numbering.py)按段落解析编号引用和定义，核验两次编辑以及八项损坏对照。运行 `python tests/office/numbering_pages.py <soffice> <证据目录>`，逐段读取三份十进制编号和两份混合编号 PDF，在 `numbering-pages.json` 中核对文字、编号和纵坐标。两次另存的编号与位置须相同。LibreOffice 26.8.3.1 打印的三份十进制编号文件中，各段正文的纵坐标逐一相同。与预期不符的编号标为 `differences`。Word 实机应在原件和两份另存件上分别核验以下各段，再在第 6 段后添加同级段落，检查下一级继续从 9 计数。

|段落|预期|LibreOffice 26.8.3.1 原件|LibreOffice 两份另存件|
|---|---|---|---|
|7|`<9>`|`<2>`|`<8>`|
|9、10|`1.`、`1.3`|`2.`、`2.3`|符合|
|12|`<10>`|`<3>`|`<9>`|
|13、14|`2.`、`2.5`|`3.`、`3.3`|`2.`、`2.3`|
|15|`<8>`|`<2>`|符合|

#### 混合编号与段落合并

同一生成器的 `mixed()` 写出 [writer-list-overrides.docx](../../crates/export/tests/fixtures/writer-list-overrides.docx)。首个实例覆盖第二级的字母大小写、分隔符、字体、粗斜体、字号、语言、制表位、悬挂缩进和起始值，第二个实例仍用小写。第三级使用 [isLgl](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/0953b25e-15cc-4461-a50e-cc5d8585f6ff)，上级罗马数字和字母在该级显示为十进制数。分别核对 [Word 对覆盖层起始值的处理](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/8f145055-5422-4df0-933d-e67a81c633cd)和[重启条件](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/140a2cd9-2f26-456d-9760-ae6ecef4e8b5)。另存时每个实例独立写出有效定义，段落保留原生编号引用。

用 `-Grep 'Writer reviews mixed numbering'` 运行双浏览器用例。待审时有 17 段，接受删除标记合并 item1 和 item2，拒绝插入标记合并 item4 和 item5。两条路径均从待审文件开始，重开后各有 16 段。核对 `browser-comparison.json` 中的 `lists.rust` 与 `lists.browsers`，比较三次重开的每行文字、DOCX 段落与层级定义，再检查两个审阅结果的单页 PDF。编号与正文须同一行且互不重叠。缺浏览器、编号与正文重叠、缺行、提前拒绝修订、交换审阅结果的 PDF、漏掉斜体、多余空格和反向制表位偏移均应失败。

编号末尾的 [w:suff](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.wordprocessing.levelsuffix?view=openxml-3.0.1) 决定正文前的字符。罗马数字跟一个空格，项目符号与正文直接相连，其他层级用制表符。普通文本下载也按此规则检查。PDF 逐字读取边界框，核对第一个正文字形与编号起点的距离，并检查只有大写字母层级加粗倾斜。制表位按段落书写方向的前缘计算，见 [TabStop](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.wordprocessing.tabstop?view=openxml-3.0.1) 和[悬挂缩进的隐含制表位](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.wordprocessing.donotuseindentasnumberingtabstop?view=openxml-3.0.1)。

|受测段落|预期排版|
|---|---|
|item1 和 item5|编号从左侧 18 磅开始，短编号后的正文落在 36 磅处|
|item9|从右侧起排，越过 3、9 磅两站，正文向左移 48 磅|
|item10|越过 4、11、21 磅三站，推进至 43.5 磅。后面还有 60 磅一站|
|item11|按字形实际宽度检查 6、14、26 磅三站，超出后回到文档默认网格。打印时短编号可落在 26 磅，较长编号落在 36 或 72 磅|
|item16|正文缩进 27 磅，首行悬挂 12 磅，编号起点在 15 磅。越过显式位置 19、26、32 磅和默认位置 36 磅，在 72 磅处开始正文，相对推进 57 磅|
|item13|清除 54 磅的继承制表位，增加 72 磅制表位。长编号越过悬挂位置后，正文离编号起点 54 磅|
|其他阿拉伯数字层级|默认每 36 磅一站。实际字体下编号和 1 磅间隔放不下时跳到下一站，双浏览器预览中的 1.6.10 推进 72 磅|

先合并段落和层级的制表位，排除清除项和竖线，再按设置加入悬挂位置。浏览器根据实际字形宽度和 1 磅留白选择第一处容得下的制表位。最后一站之后按文档默认间隔从页边距重新计算。Chromium 在排版时计算字形宽度，Firefox 在字体就绪后复测。校验时直接读取编辑器文字边界和 PDF 字形坐标。另有两个对照只改变正文和间隔，保留字形宽度，分别跳过第四站和忽略首行起点。

Chrome 159 打印拒绝修订的文件时曾将 II-F 后的正文放在 18 磅处，与编号相接。修复后，Firefox 162、Chromium 161 的编辑器和 Chrome 159 的 PDF 都推进了 54 磅。PDF 中 II-G 留白 34 磅，II-F 留白 36 磅。

单独的 Rust 测试将文档默认制表位改成 27 磅，切换是否采用缩进制表位，连续两次另存，核对段落标记的显式斜体关闭和第二个实例的样式。

[制表位对照脚本](probe_list_tabs.py)从接受全部修订的 DOCX 派生六份文件。前四份保持文字与字体相同，只改变编号层级和段落的制表位。后两份只指定文档默认制表间距。检查 `numbering-tabs/report.json` 及汇总的 `numbering_tabs`。每组使用四套 SDK 规则，重读 PDF 后要求编号文本和正文纵坐标与同次打印的已审文件一致。下表距离均为从 item13 的编号起点向正文推进的磅值。

|文件|层级位置及段落清除位置|段落新增位置|预期推进|LibreOffice 26.8.3.1 实测|
|---|---:|---:|---:|---:|
|baseline|54|72|54|36|
|move-level|60|72|54|42|
|move-direct|54|90|72|36|
|direct-only|移除两者|72|54|54|

移动已取消的层级位置时，实测也移动 6 磅。仅移动新增位置时，实测保持原值。此版本 LibreOffice 的排版与仍采用层级制表位相符。在 Word 测试桌面运行 `./e2e/tests/check-office-native.ps1 -Folder $out -WriterListTabs`，核对六份文件的原生列表和 PDF 中的相对距离，验证 `w:val="clear"` 是否生效。

item16 的首行起点在 15 磅处。LibreOffice 未指定间距时推进 55.9 磅，指定 36 磅后推进 57 磅，指定 32 磅后推进 49 磅。后两者分别落在 72 磅和 64 磅处。差异只出现在没有写出默认间隔时。另两个不等距位置 item9、item10 实测分别为 48.1 磅、43.5 磅。

脚本使用 [Writer 打印测试](../../crates/server/tests/writer_print_probes.rs) 导入、另存并重开每个对照文件，检查六份另存件的默认间距以及逐段和逐级的制表位。按文件查看 `syntra.original`、`syntra.reopened` 的 PDF 摘要与逐行结果。拒绝两次打印字形间距、粗体和斜体标记或纵坐标不同的结果。六组共 12 份 PDF 的逐行检查通过，六份原件与六份另存件均通过四套 SDK 规则。

在隔离的 Windows 测试桌面上关闭 Word，运行 `./e2e/tests/check-office-native.ps1 -Folder $out -WriterLists`。脚本校验 Rust 产物摘要，分别打开三份十进制文件和两份已审混合编号文件。再对混合编号原件和待审另存件各取两份副本，分开执行接受与拒绝。共九次，核对修订作者、类型、剩余修订数和每段的原生编号，再与 Word 打印的 PDF 逐行对照。核查 `office-native-*.jsonl` 中的实际应用、版本、输入摘要、决策、编号和 PDF 摘要。注册为 WPS 时结果应为 `blocked`。用 `./tests/office/test_office_fixture.ps1 -Folder $out` 测试脚本，涵盖编号变成普通文本、漏段和大小写错误。模拟结果不计入 Word 验收。

在 Word 中重开 `list-pending.docx`、`list-accepted.docx`、`list-rejected.docx`，检查下表和末段第二个实例的 `1.3.3`。在 item13 后回车，核对新段延续同一字母序列。LibreOffice 26.8.3.1 在两份已审文件中均从 E 重新计数，其他 14 段符合预期。待审文件会显示修订前后的编号，未计入这两份 PDF 的对照。

|审阅状态|item13 预期|item14 预期|LibreOffice 的 item13、item14|
|---|---|---|---|
|待审|`II-G`|`2.7.8`|未比较|
|全部接受|`II-G`|`2.7.8`|`II-E`、`2.5.8`|
|全部拒绝|`II-F`|`2.6.8`|`II-E`、`2.5.8`|

#### 双向正文制表位

[制表位样本](../../crates/export/tests/writer_tabs.py)生成六段正文和一张七行表格，按[Word 对 ST_TabJc 的说明](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/5c5c4a0a-02ba-44d7-a0f2-c101221ce4a8)在段落书写方向上解释左右对齐。位置从版心起始边计算，单位为磅。首行缩进只影响首行起点。小数跨两个不同字重的文本段，整数带单位时核对数字与单位之间的边界。

|行|定位点|验证内容|
|---|---|---|
|A、B|27、96、186、282、393|相反书写方向的起点、左侧或起始侧、居中、右侧或结束侧、小数点|
|C|0、156、312|取消 72 磅处的制表位，将 ABC 改为 ABCDEF，42kg 的 k 仍在 312 磅|
|D|0、105、216、340|从右往左排版时显式 right 和 left 的顺序及小数点|
|E|0、30、60|按文档设置的 30 磅网格推进|
|F、G|0、189、360|手动换行后重新使用居中和结束侧制表位|
|表格第 1 至 3 行|180|同一列的短数、长数和带单位整数。小数可跨两个字重，包内没有显式制表符|
|表格第 4 行|180|从右侧单元格内沿到小数点，数字跨两个字重|
|表格第 5 行|180|已有一个显式制表符，按一个间距定位，保留原字符|
|表格第 6 行|0|两处制表位且无显式制表字符，不自动缩进|
|表格第 7 行|0、360|连续 34 和 22 个 W 之间自动折行，第二行使用第一处制表位。源文本没有换行符|

运行浏览器回归中的 `Writer aligns bidirectional body tabs`。在 `browser-comparison.json` 查看 `body_tabs`。按每个字的实际位置检查两个编辑器的原件、编辑后重新导入件和独立 HTML，容差 0.6 磅。打印件按字形检查，容差 0.85 磅。另在无文本区以 288 dpi 检查点线、短横线、细线、粗线、居中点线和空白。九个反例分别删除浏览器记录、移动小数点、换回旧 HTML 测量值、篡改导出文件中的制表位置、替换居中点线、抹掉打印件中的点线、向单元格插入额外字符、重复计算显式制表位和丢失软换行。打印件中的表格按实际边框内沿定位，边框与文字位置分开检查。

本机两个浏览器的原件、重开件和独立 HTML 实测最大偏差约 0.01 磅，下载的 PDF 约 0.02 磅。另运行 `./scripts/test-e2e.ps1 -Release -SkipBuild -Grep "Writer measures localized tabs"`，直接加载公共排版模块。根据[微软对小数制表位的说明](https://support.microsoft.com/en-us/word/use-decimal-tabs-to-line-up-numbers-with-decimal-points)，小数符号由渲染环境的地区设置决定。编辑器和独立 HTML 使用浏览器的默认数字格式，PDF 使用打印进程的默认数字格式。浏览器与打印进程的地区配置可能不同。文档语言用于文字和字体选择。DOCX 的 [decimalSymbol](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/fdae3e41-bf95-49de-8c19-4dfc98f3ddf4) 规定域代码求值所用的小数符号。此处不把该元素用作制表位设置。

两个浏览器分别创建美国英语、德国德语、法国法语和埃及阿拉伯语上下文，指定与上下文不一致的页面语言。对显式制表字符与单元格隐式间距、两种段落方向、含小数和分组整数分别变更字号与数字长度，重复布局后分隔符或单位起点仍须在 180 磅处，原文和显式制表字符数保持不变。另在两种方向下将段落宽度从 260 磅改为 550 磅再改回。自动折行时目标为 108 磅，单行时为 300 磅。另在同一单元格中插入和删除显式制表符，将单个小数制表位改为两处、清空再恢复。检查文字和制表字符数，确认隐式间距与显式间距互斥，移除时不留样式。两种浏览器共 12 项专项回归。

在安装 Word 的 Windows 测试机运行 `./e2e/tests/check-office-native.ps1 -Folder $out -WriterBodyTabs`。脚本核对横排和竖排共四份输入的摘要，对两份横排文档记录 Word [当前地区的小数和千位符号](https://learn.microsoft.com/en-us/office/vba/api/word.wdinternationalindex)，逐行读取单元格文字和[自定义制表位](https://learn.microsoft.com/en-us/office/vba/api/word.tabstop.customtab)，再导出 Word 实际打印页面。核对[对齐类型](https://learn.microsoft.com/en-us/office/vba/api/word.wdtabalignment)与磅数时排除默认制表位。脚本不会改动系统配置。先在使用句点作小数符号的环境核对基准，再对照其他地区打印结果。模拟检查会拒绝小数和千位符号相同、文本多出显式制表符、位置错误、对齐类型错误和第二个制表位丢失五种情况。LibreOffice 的原件和重打包件另用 `repacked_pages.py` 生成，汇总时实测定位点并保留差异。两件相同只表明重打包未改变该读者的输出。LibreOffice 26.8.3.1 在两件中均将 B、D 两行数字的左边缘放在目标位置，实际小数点距右侧版心边缘为 379.75 和 326.75 磅，分别比目标少 13.25 磅。表格第 4、5 行分别排在 16.75、223.4 磅处，需用 Word 核对右起隐式对齐及显式制表符的推进方式。其余定位点的偏差不超过 0.12 磅。

#### 横排东亚文字旋转与表格样式

[rotated_text.py](rotated_text.py) 生成两节原件。第一节使用 [lrTbV](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/ad8ec7f9-73a3-41aa-b193-562caeda1103)，在横行中将东亚字形顺时针旋转 270°，拉丁字母和数字保持直立。第二节恢复普通横排。`Writer rotates East Asian text` 在“文”和“中”之间连续输入“字”和 X，验证重排后光标仍在插入点。两款浏览器都要检查原件、编辑后、重新打开及独立 HTML。另用 `Writer rotates by grapheme` 检查组合字符、嵌套表格和重复排版。

|单元格|方向来源|预期|
|---|---|---|
|A1|直接设置覆盖首行规则|旋转日文|
|B1|派生样式的首行规则|普通横排|
|A2|父样式，固定行高 60 磅|旋转汉字|
|B2|直接设置覆盖父样式|普通横排|

导入时解析有效方向，另存时把结果写到四个单元格，不再保留样式继承链。SDK 3.5.1 的四组规则在原件的基本样式和条件样式中均拒绝 `w:textDirection`。ECMA-376 第四部分 Transitional 架构接受正文与样式，分别篡改这两处方向值时均拒绝。核对 `schema.rotated_text_source` 的原件摘要、部件、错误类别与两条路径。任一缺失或出现额外错误均需重新调查。编辑件须通过全部 SDK 检查。

PDF 按页、行和单元格核对逐字方向、文字和墨迹。反转旋转方向、将旋转扩散到 B1、删除另存件 A2 的方向、在前一页底部留下墨迹均须报错。LibreOffice 26.8.3.1 连续打开原件和两份编辑件后，正文、表格和页数保持一致，但原件 7 个、两份编辑件各 8 个应旋转的字形均保持水平。参见 `rotated_text.libreoffice.cases` 的逐字记录。

Microsoft 记录了 Word 对[表格样式](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/9e742550-b438-4b9d-9606-4ae34d83830f)和[条件样式](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/348cf5dd-492c-4e2b-9fe3-c4996f8c52e5)中单元格方向的限制。在装有 Word 的 Windows 测试机上完成浏览器汇总后运行以下命令。脚本核对两组原件、Chromium 与 Firefox 编辑件共六份输入的摘要，再调用 Word 重新分页和导出。若中途发现差异，按 `office-native-*.jsonl` 的文件名与 PDF 定位，用 `-FixturePattern` 单独复测。模拟检查只验证分派和错误处理。

```powershell
./e2e/tests/check-office-native.ps1 -Folder $office -WriterTextFlow
```

#### 竖排正文自动分页

运行双浏览器用例 `Writer paginates vertical text` 和 `Writer reflows vertical paragraphs`。前者由 [vertical_flow.py](vertical_flow.py) 生成 `vertical-flow.docx`，另存为 `vertical-flow-edited.docx`。正文宽 124 毫米，固定行距 24 磅，每页容纳 14 行。A、B、C 三节各有 2、30、1 行的三个段落。每节均应分为 14、14、5 行，末页另有横排 END。后者检查没有换行符的 500 个单词在加宽和恢复纸张后，文字完整、无溢出、页数可恢复。

|页码|文字|段内方向|行推进方向|
|---|---|---|---|
|1 至 3|A00 至 A32|向下|从右至左|
|4 至 6|B00 至 B32|向下|从左至右|
|7 至 9|C00 至 C32|向上|从左至右|

在第二页将 A18 改成 A18X。分别检查编辑前后、重新导入和独立 HTML 的位置。在 DOCX 中核对十个原始段落、换行符及节方向。对 PDF 逐行核对标签、方向、坐标和可见像素。偏移续页文字、换回未编辑的 DOCX、交换两页 PDF 均须被拒绝。浏览器汇总的 `vertical_flow.libreoffice` 记录原件及两款浏览器编辑件的回读，`vertical-flow-readback` 留存输入、UNO 记录和 PDF。重放时核对进程退出凭据及文件摘要。

LibreOffice 26.8.3.1 三份文件的段落、页数和逐页标签均符合预期。第 7 至 9 页按向下、从右至左排版。三个竖排节中编号 01、31、32 的段末行均向左偏约 4.45 磅。检查 `cases.*.differences` 时分别核对方向和坐标。仅允许外部读取器报告这两类已知差异。

#### 竖排正文与单元格制表位

运行 `./scripts/test-e2e.ps1 -Grep 'Writer aligns vertical tabs|Writer measures localized tabs'`。浏览器汇总中的 `vertical_tabs` 关联独立生成的 [DOCX 原件](../../crates/export/tests/vertical_tabs.py)、Rust 编辑件、两款浏览器编辑件及各自的 HTML 和 PDF。另用 `-WriterBodyTabs` 在 Word 中核对横排与竖排四份文档。按 [Microsoft 对文字方向的实现说明](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/ad8ec7f9-73a3-41aa-b193-562caeda1103)分别检查分节和单元格。未指定方向的单元格采用 [Word 默认横排](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/d1912b80-1754-49d4-a2f6-10af9470ec26)。

|位置|检查点|
|---|---|
|第一节 `tbRl`|首列在右侧版心。插入 More 后重新上传，保留首行 OneMore 和两个制表字符。首字、首个制表字段和小数点距版心顶部为 12、96、216 磅。|
|第二节前两格 `tbRl`、`btLr`|行高 360 磅。第一格从上往下，第二格从下往上，按各自起点核对相同的三个距离。|
|后两格 `tbLrV`、`tbRlV`|第三格从左起列，第四格从右起列。小数点距上边缘均为 216 磅。两格都不写入制表字符。|

检查编辑前、修改后、重新导入和独立 HTML 的实际字形位置，容差 0.65 磅。PDF 逐字检查两页中的位置、方向和文本，纵向容差 1.3 磅，另核对所在列。单独切换两种段落方向、四种排版模式、显式和隐式制表以及字号。反例覆盖错误方向、重开后小数点位移、HTML 制表位改动、PDF 裁切、整列横移、漏掉一个浏览器。读者清单还改变方向、行高、制表位和编辑文字。导出时 `tcMar`、`textDirection`、`vAlign` 必须依次出现。

先用 `repacked_pages.py` 生成原件及重打包件的 PDF，再运行 `python -B tests/office/vertical_readback.py $soffice $out`。检查 `vertical-native/results.json` 及汇总中的 `vertical_tabs.libreoffice`。脚本从另存件重新提取文字、制表字符、制表位置和文字方向，逐字测量实际 PDF，对照重打包前后的布局。方向变化、第三格未显示和定位偏差单列，不计入 Word 通过记录。另有两个反例检查第二格定位被改写和第一格方向被误报。

LibreOffice 26.8.3.1 打开原件和编辑件后各输出两页。正文及第一格的英文制表字段起点约在页顶以下 150 磅。第二格从下边缘起算，Six 起点与小数点分别在 18 和 41.5 磅，目标为 96 和 216 磅。第三格在两份 PDF 中均为空白。另存 DOCX 后仍有 78.50 和六个制表字符，前两格方向不变，第三格丢失 `tbLrV`，第四格从 `tbRlV` 变为 `tbRl`。文末的 `lrTb` 属于第二节。并行编译期间，编辑件首次写出 PDF 后进程未在 90 秒内返回。使用独立配置重测，四次 PDF 或 DOCX 转换均在 29.6 至 32.3 秒内正常退出。

该组只验证单行表格和单页竖排正文中的制表位置。跨页与旋转另见[竖排正文自动分页](#竖排正文自动分页)和[横排东亚文字旋转与表格样式](#横排东亚文字旋转与表格样式)。

#### 表格固定行高与溢出裁切

运行 `./scripts/test-e2e.ps1 -Grep 'Writer clips exact rows'`。用[独立脚本](../../crates/export/tests/writer_rows.py)构造四行三列表格。编辑首段 Keep 为 KeepEdit，下载并重新上传 DOCX，再导出 HTML 与 PDF。浏览器汇总中的 `row_heights` 对照编辑前、编辑后、重开、独立 HTML 四组几何数据，保存实际文字位置和文件摘要。

|场景|检查方法|
|---|---|
|第一行固定 36 磅|左格上边距 2 磅，五段只显示前两段。中格居中。右格的六段竖排文字从右向左逐列推进 16 磅，溢出部分不得侵入邻格。|
|第二行最少 36 磅|五段按 16 磅行距排完，末段 Reach 与邻格底部 Tail 对齐。独立 HTML 和编辑器实测行高约为 80.7 磅，包含折叠边框。|
|末两行各固定 36 磅|左格跨两行合计 72 磅。PDF 检查 M5 上半部的墨迹和下边框外的空白像素。若跨行范围含自动或最小行高，内容仍参与表格高度计算。|
|内容保全|DOCX 检查四段红字 Hidden、Buried、V6、OffGrid，打印后无红字。反例改变固定行高规则、最小行高规则、上边距、合并格文本、重开后的行高、HTML 裁切及合并格边界外像素。|

在 LibreOffice 26.8.3.1 分别打印原件与 Chromium、Firefox 两个下载件，均为一页。Keep 或 KeepEdit 到 Grow 相距 34 磅，RowThree 到 RowFour 相距 36 磅。原件最小行高为 80 磅，编辑件为 80.5 磅。另按重打包对照检查同一原件改变包布局后的文字、位置和可见页面。用 `./e2e/tests/check-office-native.ps1 -Folder $out -WriterRowHeights` 在 Word 核对原件和 Rust 编辑件的隐藏段落、实际行距和打印内容。该入口需独立验收。

Windows 开发构建分两批执行，Writer 106 项、Calc 和演示文稿 60 项，均首轮通过。两批构建摘要相同。分别验证 138 份 DOCX（含 2 份换主题输入）、28 份 XLSX 和 62 份 PPTX 的实际包关系、摘要和四组 SDK 规则。三种同格式替换均被检出。两批报告的服务实例不同，只用于专项核验。完整联合验收仍要求每个浏览器的全部工作流来自该项目的一份首轮报告。

#### 跨栏和绕图后的制表位

上面的 `Writer measures localized tabs` 用例还在 Chromium 和 Firefox 中检查左右两种书写方向。两栏中同一高度的两行分别从第一个制表位开始。强制换栏或换行后，下一行文字不计入前一个居中字段的宽度。段内浮图、前段浮图和缩进轮廓在宽度变化时会改变行首位置。连续调用两次排版后，核对字段位置、引导符和原文。

在仓库根目录运行 `python -B tests/office/probe_flow_tabs.py <新目录> --dotnet <dotnet路径> --soffice <soffice路径>`。需要项目的 PDF 打印环境和 Arial。脚本对跨栏、方形绕图和双向制表位三份原件及其另存件执行 Open XML SDK 四组检查，核对原始 XML 与实际打印结果。前两组另用 LibreOffice 分别打开原件和另存件。`report.json` 记录 PDF 摘要、读者版本、打印尝试次数和实测坐标。以下位置均从纸张左边起算，容差 0.6 磅。

|场景|自动折行条件|检查点（磅）|
|---|---|---|
|两栏|每栏宽 240，栏距 24，版心高 42，行距 18。第二行的 22 个 W 将 Next 挤到下一栏|第一栏起点 54，第二栏起点 318。Next 与 Intro 等高，Last 和 End 分别从 408、480 开始|
|方形绕图|版心宽 240，左侧图片宽 75，右侧留白 6。14 个 W 将 Next 挤到第二行，文字仍在图片旁|两行均从 135 开始。Next 已越过 144，Last 从 216 开始，End 在 264 结束|

Chrome 打印前的脚本仍按屏幕布局测量。用各节纸宽减去左右页边距后，两组原件与重开件的定位偏差均小于 0.01 磅，LibreOffice 26.8.3.1 最大偏差 0.108 磅。按窗口宽度测量时，两组 Last 分别落在 356.64 和 157.66 磅，四份旧 PDF 均触发坐标断言。

#### 混排字体和继承

用 `-Grep 'Writer mixed script fonts'` 运行[浏览器用例](../../e2e/tests/writer-revisions.ui.spec.ts)。[原件生成器](../../crates/export/tests/writer_fonts.py)从 `render-audit.docx` 取主题模板，独立构造正文、样式、语言设置及包关系。Chromium 和 Firefox 在组合重音后按一次退格，检查服务端保存的第一段只剩 Latin、Ω、中文和 āǎɑ。撤销后核对原文字和样式，再在最后一个词尾输入 Z。等待服务端保存，刷新、下载、重新上传，再从新文档打印。在首次打开、撤销、保存刷新、重开、修改样式和再次另存重开六个时点，读取 DOM 的实际文字、计算样式和方向。

|原件文字|字体来源|预期生效值|
|---|---|---|
|Latin、e 加组合重音|默认样式的 minorAscii|Arial 12 磅，重音跟随基字符|
|Ω|同一 run 的 majorHAnsi|Times New Roman 12 磅|
|中文|minorEastAsia 与 zh-CN 对应的 Hans 映射|SimSun 12 磅|
|āǎɑ|东亚提示、日语文字和声明为 GB2312 的主题字体|SimSun 12 磅，切换字符集后为 Arial 12 磅|
|Base|Child 继承 Base 的 ASCII 字体，Accent 字符样式设置斜体|Courier New 14 磅斜体|
|É|Accent 只覆盖 hAnsi，沿用 Child 字号|Arial 14 磅斜体|
|שלום|minorBidi 与 he-IL 对应的 Hebr 映射，启用 rtl|Arial 16 磅粗体，从右到左|
|CS42|cs 指定整个 run 使用复杂文字格式|Courier New 18 磅斜体|
|Direct → DirectZ|直接设置 ASCII 字体和粗体，继承 Child 字号|Times New Roman 14 磅粗体|

原件故意在 e 与 U+0301 之间切换 run。[字素处理](../../crates/doc-engine/src/writer/graphemes.rs)对同一段连续文字做 Unicode 字素分割，把跨 run 的字素交给开头字符的样式。后续文字保留自己的样式，码点顺序和批注、修订计数保持不变。图片、注释引用和不同超链接隔开两侧文字。导入、修改纯文本、拒绝修订和合并段落共用此规则。Rust 回归枚举带重音的拉丁字母、两面旗帜、带肤色和连接符的表情及末尾 X 共 11 个码点的 1,024 种分片方式。[编辑器](../../crates/frontend/src/pages/writer-surface.js)在浏览器只打算删除一个字素的一部分时扩展删除范围。此处理限于同一文字节点内的光标删除，显式选区及输入法组合过程仍交给浏览器。

[导入器](../../crates/export/src/docx_fonts.rs)参考 [MS-OI29500 的 rFonts 选择规则](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/aef3c9a6-5d6c-434b-90b7-85e761fd8e62)，在字素边界按不同生效字体拆分。[导出器](../../crates/export/src/docx_styles.rs)分别保存文档默认值、字体主题、所用段落和字符样式及其父样式、局部指定的字体属性。为适应将高位 ANSI 和 ASCII 合并处理的读者，必要时把高位 ANSI 的字体引用也写入 ASCII 槽。复杂文字片段同步写普通与复杂文字的字号和粗斜体。此处也验证样式继承，不涵盖主题配色。[Rust 回归](../../crates/export/tests/docx_typography_regressions.rs)另查繁体中文、东亚提示、韩文字母、扩展汉字及含连接符的表情。

**段落方向对照**在同一份文件中独立检查段落方向和片段方向。[段落布局规则](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.wordprocessing.bidi?view=openxml-3.0.1)中，段落的 `w:bidi` 改变对齐与缩进的起算边，单独的 `w:rtl` 仍由文字片段指定。文档模型用 `start_indent_pt`、`end_indent_pt` 保存逻辑缩进，记录方向是否继承自样式。编辑器、HTML 和 PDF 都要按方向放置两侧边距。DOCX 导出保留父样式上的方向和段落上的显式关闭，重开时重算继承。

样本纸宽 612 磅，左右页边距各 72 磅。起始端缩进 36 磅，结束端缩进 12 磅。表中坐标从纸张左边算起。按 PDF 文字边界核对位置，允许 1 磅的测量误差。

|段落|格式来源|首次打印|修改父样式后打印|
|---|---|---|---|
|BaseÉ|Child 继承 Base 的右向左布局，西文片段未设置 rtl，首行缩进 18 磅|右边界 486 磅|左边界 126 磅|
|שלום|段落直接指定右向左且靠结束端对齐，片段指定 rtl|左边界 84 磅|左边界 84 磅|
|Direct → DirectZ|同样引用 Child，段落显式关闭右向左，首行缩进 18 磅|左边界 126 磅|左边界 126 磅|

核对 `fonts.browsers` 各阶段的 `layout`，依次记录段落方向、物理对齐、左右外边距、首行缩进、实际文字相对段落边界的距离（CSS 像素）以及片段是否显式设置 rtl。另查 `fonts.libreoffice.cases` 中的 `layout` 与各方的 `pdf.paragraph_edges`。UNO 的左右缩进仍按逻辑顺序记录，单位为百分之一毫米。用打印坐标交叉验证实际位置。对照只覆盖水平段落、首行和悬挂缩进、对齐及样式切换，未涵盖制表位和垂直排版。

Chromium 和 Firefox 首次另存后打印的第 2、3、5 段边界均为 485.99、84、126 磅，切换并再次另存后均为 126、84、126 磅。LibreOffice 26.8.3.1 的原件对应 485.95、84.05、126.10 磅。查看 `fonts.rust` 中的 8 项排版回归，另查表格内悬挂缩进、标题、段落属性的修订旧值、十进制列表及中文自定义编号。

**字体字符集对照**使用 ā、ǎ、ɑ 分别覆盖拉丁扩展 A、拉丁扩展 B 和国际音标。三个字符的文字语言为 ja-JP，西文字体固定为 Arial，东亚字体由 minorEastAsia 和主题语言 zh-CN 选出 SimSun。在东亚提示生效时，U+0100 到 U+02AF 的选字还取决于东亚字体的字符集。参见 [Word 选字规则](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/aef3c9a6-5d6c-434b-90b7-85e761fd8e62)。字体表的 `w:charset` 以十六进制 86、88 分别标识 GB2312、Big5。若同时给定 `w:characterSet`，按名称处理。参见[字符集编号](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-wmf/0d0b32ac-a836-4bd2-a112-b6000a1b4fc9)、[字体字符集属性](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.wordprocessing.fontcharset?view=openxml-3.0.1)和 [IANA 字符集名称](https://www.iana.org/assignments/character-sets)。

Rust 回归用关系指向 `word/metadata/faces.xml`，在通常的部件路径放置未引用的干扰数据。核对提示关闭、缺少声明、中文语言、名称与编号冲突、区段两端的相邻码点和无效编号的错误位置。单独修改另存件的字符集并重新导入时，检查 U+02AF 与 U+02B0 的选择是否分开。这里验证文件中的字符集声明，不推断本机安装字体的字符覆盖范围，也不嵌入字体文件。

对两份实际下载件各生成一份 `*-switch.docx`。只修改主题、样式和字体表，保留正文。把 SimSun 的字符集从 86 改为 00，āǎɑ 回到 Arial。替换主次拉丁字体后，Ω 变为 Courier New，Latin 和带组合重音的 e 变为 Times New Roman。将父样式 Base 的 ASCII 字体改为 Arial，关闭其右向左布局，将 Child 字号改为 15 磅，移除 Accent 的斜体。Base 和 É 都变为 Arial 15 磅正体，DirectZ 跟随新字号，同时保留局部指定的 Times New Roman 和粗体。中文、希伯来文和 CS42 保持原样。两种浏览器分别重开并再次导出为 `*-resaved.docx`。

[独立检查](font_readback.py)读取原件 XML、下载件 XML、浏览器报告、[UNO 文字片段](../../e2e/tests/writer_fonts_uno.py)和 PDF。查看 `browser-comparison.json` 的 `fonts.declarations`、`fonts.browsers`、`fonts.libreoffice.cases`、`schema.font_source` 和 `schema.font_switches`。两份换主题的输入件单列，独立校验摘要和四组 SDK 规则。核对首次下载、换主题和再次另存的正文部件逐字节一致，并核对换主题与再次另存的样式、设置、主题和字体表 XML。七份 DOCX 及其 LibreOffice 打印件保存在 `font-readback/`。另用 python-docx 读取七份文件的样式链、字号和局部属性，将结果写入 `fonts.python_docx.cases`。对照时按样式类型和 ID 解析引用，字符样式误标为段落样式时应失败。每份 PDF 必须为一页五行，行内基线偏差至多 1 磅，字号误差至多 0.1 磅。只在 PDF 比较时以 NFD 分解文字，允许组合重音的等价形式。UNO 按码点追踪所在的文字片段，重音和基字符在不同片段时逐个检查字体。保留实际字体名，允许 Linux 使用 Liberation 字体和已列出的中日韩替代字体。替代字体不算原字体命中。

在 Windows 上，LibreOffice 26.8.3.1 直接打开原件，把 Ω 印成 Arial、É 印成 Courier New 斜体、CS42 印成 Arial 12 磅正体。最后一项在 UNO 的复杂文字属性中仍为 Courier New 18 磅。对于原件和两份首次另存件，LibreOffice 的 UNO 记录同时给出西文 Arial 和东亚 SimSun，实际把 āǎɑ 印为 Arial 12 磅。这一差异单列在 `fonts.libreoffice.cases` 的 `print_differences` 中。两种浏览器首次另存后的 Syntra 打印为 SimSun。将字符集改为 00 后，Syntra 和 LibreOffice 都印为 Arial。

旧导出只写复杂文字字号时，CS42 在 LibreOffice 中退回 Courier New 10 磅正体。新导出在同一片段写入两组一致的格式，重开后为 18 磅斜体。

`pdf.baselines` 记录每行第一个片段的基线，`pdf.substitutions` 列出允许的替代字体。[44 项反例](font_readback.py)分别检查父样式方向、直接覆盖、缩进、首行实测位置、打印边界、字体表和主题关系、语言与字符集、字素分割及撤销、样式继承、编辑和重开、UNO 字体槽及打印结果。把 Syntra 打印中的单个 ɑ 改为 Arial，必须定位到 āǎɑ 的字体错误。同一份修改在 LibreOffice 对照中必须列为差异。

在装有 Microsoft Word 的独立 Windows 桌面运行 `./e2e/tests/check-office-native.ps1 -Folder $out -WriterFonts`。脚本按联合报告的 SHA-256 打开七份文件的独立副本，重新分页并导出 PDF。它不接受 LibreOffice 在原件或首次另存件中的字体差异。也可运行 `python -B tests/office/font_readback.py source.docx <PDF 路径>` 单独核对原件打印结果，编辑件使用相应的文件名，例如 `chromium-switch.docx` 或 `firefox-resaved.docx`。单独检查 PDF 无法证明应用来源。

#### 分页符修订

[生成器](../../crates/export/tests/writer_folios.py)直接构造两节的 `folio-breaks.docx`。同一段中，Ada 在 North 后插入分页符，Ben 删除 Mid 后的分页符。两个修订各自只包住一个 `w:br`。下一节从 11 起编，沿用上一节的页眉和页脚。用 `-Grep 'Writer tracked page breaks'` 单独运行[浏览器用例](../../e2e/tests/writer-revisions.ui.spec.ts)。

|下载件|操作|重开后待审|按物理页列出正文|页眉|
|---|---|---|---|---|
|`breaks-pending.docx`|保留修订|Ada 和 Ben|North、MidSouth、Closing|Title1、Title2、Title11|
|`breaks-partial.docx`|只拒绝 Ada 的插入|Ben|NorthMidSouth、Closing|Title1、Title11|
|`breaks-rejected.docx`|继续拒绝 Ben 的删除|无|NorthMid、South、Closing|Title1、Title2、Title11|
|`breaks-accepted.docx`|从原件接受全部|无|North、MidSouth、Closing|Title1、Title2、Title11|

Chromium 和 Firefox 分别核对审阅按钮、修订作者与类型、下载前和重新上传后的实际文字位置及页眉。联合验收用 XML 核对分页符顺序、修订范围、作者、时间与节界，用 PyMuPDF 检查重开后打印的逐页正文、页眉和页脚 Intro。原件和八份下载件都要通过四组 SDK 规则。[Rust 回归](../../crates/export/tests/docx_revision_import.rs)另查同一修订里的正文和分页符、嵌套表格、批注端点、格式及分栏符。

[外部复核](break_readback.py)把原件和两种浏览器的八份实际下载件写入 `break-readback/`。每个有待审修订的文件打开两次，分别接受全部和拒绝全部，已定稿的文件只重开。保留 14 份 PDF 及 `writer-breaks.json`。核对 `browser-comparison.json` 的 `breaks.libreoffice`，逐项记录操作前后的修订、正文和打印结果。八项反例覆盖漏掉一个浏览器、提前接受、恢复位置错、漏页、漏操作、作者错、正文错和打印件错配。

Windows 上 LibreOffice 26.8.3.1 和 26.2.7.3 各自重开四份定稿均符合预期。每版另十次操作打开文件时都读到零条修订，接受与拒绝后的正文相同。原件和两份待审另存件打印为四页，依次是 North、Mid、South、Closing。只拒绝 Ada 后的两份文件打印为三页，依次是 NorthMid、South、Closing。汇总把这一特定差异记作 `untracked_run_breaks`，其他未识别的偏差会使验收失败。尚需在 Word 中复核。

在装有 Microsoft Word 的独立 Windows 桌面，保留联合验收的 `browser-comparison.json` 和同级 `break-readback/`、`inline-break-readback/`，运行 `./e2e/tests/check-office-native.ps1 -Folder $out -WriterBreaks`。只复测一份时可加 `-FixturePattern 'source-pending.docx'`。脚本按汇总摘要核实输入，用独立副本检查作者和修订类型，接受或拒绝后检查剩余修订数，导出 PDF 并逐页比对。检查 `office-native-*.jsonl` 中的 `decision`、`marks`、`render` 和 `pdf_sha256`。全组共 16 次开档。单测连续正文时加 `-FixturePattern 'inline-pending.docx'`。必须读到 Ada、Ben 两次插入。接受后 `manual_breaks` 应为 2，分别位于 N223 和 M223 后，M000、S000 在新页开头。拒绝后应为 0，N223 紧接 M000，M223 紧接 S000。自然换页可能恰在同一位置，故同时检查 Word 正文和打印件。模拟测试只验证审阅分支与错误检测，WPS 注册拦截也不计入 Word 实测。

### DOCX 分栏与浮图

运行 `python -B crates/export/tests/make_writer_columns.py` 重建[独立样本](../../crates/export/tests/fixtures/writer-columns.docx)。三页的纸宽为 600 磅，左右页边距均为 36 磅。第二、三节在同一个文本串中插入分栏符，第一节的两张图分别锚定在各自栏的外缘。

|节|栏宽（磅）|栏距（磅）|相对纸张左边缘的文字起点（磅）|
|---|---|---|---|
|双栏，显示分隔线|252、252|24|36、312|
|三栏|168、168、168|12|36、216、396|
|两栏不等宽|180、330|18|36、234|

- 在 Chromium 和 Firefox 中用菜单从 West! 中间分页，再用工具栏在下一节 Alpha 段首分页。保存并重开，核对两个分页标记。检查两次保存的节起点和未编辑块，防止分页跑到文末或改变后续节归属。
- `cargo test --locked -p syntra-export --test writer_columns` 检查两轮另存、修改栏距、分页与分栏的区别、非法参数定位和分栏计划。编辑器、HTML 和 PDF 根据实际栏宽测量换行。分栏符结束当前栏，剩余文字先填满整页，在末页的可用栏间平衡分配。硬分页后从首栏重新排版。
- `./scripts/test-e2e.ps1 -Release -SkipBuild -Grep 'Writer columns'` 在两种浏览器里修改首栏的 West，保存、重载、下载，再上传 DOCX 并导出 PDF。检查栏距、分隔线和文字首字符与浮图的相对位置。LibreOffice 的 `boundaries` 步骤从原件和编辑件分别导出 PDF。
- [独立验证器](../../crates/export/tests/writer_columns.py) 检查三页的文本顺序、各栏首行对齐、300 磅处的分隔线、两张图片的链接框和像素，以及 18 行文字的绕排。左图宽 75 磅，右、下间距均为 6 磅。其右侧的首行起点应为 117 磅。分栏符如果单独占段，下一栏会多出一行。汇总检查 `columns` 下的浏览器和 LibreOffice 记录、10 项 `DOCX.COLUMNS.*` 破坏测试及 4 项跨应用负对照。
- 在安装 Microsoft Word 的独立 Windows 桌面运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern '*columns*.docx'`，分别检查原件和编辑件的页数、分节、图形、首段、分隔线、栏宽和间距。需核实输出的应用提供者和版本。当前 Word 实测待补。

本轮 Chromium 和 Firefox 重导出的三页 PDF 均符合上表。LibreOffice 26.8.3.1 的原件和编辑件各栏起点相同，与表中预期最多相差 0.1 磅。此对照只覆盖显式换栏和按指定一侧绕排的浮图。

#### 同页混合换栏与自动流排

[三页样本](probe_columns.py)在同一节中交替使用部分和全部强制换栏。纸宽 600 磅，左右页边距各 36 磅。三栏宽度依次为 120、180 和 180 磅，栏距为 18 和 30 磅。第 1、3 页只有一个分栏符，首栏独立，后两栏平衡分配六行文字。第 2 页有两个分栏符，每栏单独排版。每次硬分页都从第一栏重新开始。

- `./scripts/test-e2e.ps1 -Grep 'Writer columns'` 在 Chromium 和 Firefox 中读入长页、短页和跨页三份 DOCX，对编辑器与独立 HTML 逐字定位每行开头。相对版心左边缘的三栏起点为 0、138、348 磅。
- `python -B tests/office/probe_columns.py <新目录> --dotnet <dotnet路径> --soffice <soffice路径>` 对原件和另存件检查分栏符、分页符、栏宽与 SDK 四组规则。打印检查三栏起点 36、174、384 磅、18 磅行距和 165、369 磅处的分隔线。按实际像素检查线条，避免把裁剪区外的绘制指令当成可见内容。五个反例分别遮住第二条分隔线、删除一行、交换页面、截短分隔线和让分隔线伸入页边距。
- `mixed-overflow` 共四页。第一段在 Lead1 后手动换栏，后两栏各排三行。Spill0 自动进入第二页首栏，Spill3 和 Spill6 各换一次栏。接下来的两次硬分页将 Lead2 和 Lead3 分别放回第三、四页首栏。检查第一页分隔线延至版心底部 96 磅，末页分隔线只延至 90 磅。Syntra 与 LibreOffice 26.8.3.1 的原件、另存件都通过。
- 短页版心高 60 磅，每栏只能容纳三行。原件和另存件在 Syntra 与 LibreOffice 26.8.3.1 中均按三行进入下一栏。长页版心高 408 磅，Syntra 仍把六行均分到后两栏，LibreOffice 把第 1 和第 3 页的六行都留在第二栏，Cell13 和 Cell33 落在 174.05 磅。两份文件共四处偏差，需用 Word 复核。

### DOCX 连续节与共享页

[二十六组样本](probe_sections.py)的正文和页眉都按顺序显示 PAGE、SECTIONPAGES、NUMPAGES。原件的字段缓存故意填 999。以下是 Syntra 的回归预期，Word 实机结果待核对。

|样本|物理分页与字段预期|
|---|---|
|shared|A、B 共用第 1 页，B 从 7 重新编号。第二页的 B、C 均显示页码 8，节页数分别为 2、1。第 3 页是无页眉的奇偶补页，D 在第 4 页显示页码 10。三页正文的页眉依次取 A、B、D。|
|overflow|版心高 96 磅，前五行占 90 磅。下一节的 18 磅行自然移到第 2 页，使用 B 页眉，A、B 各占一页。|
|resize|纸宽从 360 改为 420 磅，连续节从新页开始。|
|signed|上下边距从 60 改为 −60 磅，版心边界不动，两节共用一页。|
|single|单栏的下一栏分节符使 B 从新页开始。|
|chain|A、B、C 分别在第一页的第一至第三栏。B 从 7 重新编号，C 沿用 7，D 换到第 2 页首栏并显示 8。|
|equivalent|B 用三个显式栏宽代替等宽设置。实际宽度和栏距不变，分页、栏位和页码与 chain 相同。|
|different|A 双栏，B 换成三栏并重新编号。B、C 栏定义相同，C 的两行分配到第二、三栏。D 换回双栏。三页页眉依次取 A、B、D，页码依次为 1、7、8。|
|unequal|与 switch 使用相同的分节、文字及页码。双栏宽 180、324 磅，三栏宽 126、230、130 磅。核对 228、168、419 磅处的分隔线。|
|variable|一个段落用八次换行分成九行，在三栏各占三行。下一节从同页左边距开始，页码为 7。|
|variable-soft|单段无换行符。左中右三栏分别容纳 3、6、3 个词，每栏三行。后续单栏的位置与 variable 一致。|
|mixed|A 手动换到第 2 栏，B 从第 3 栏开始。B 再手动换栏到第 2 页首栏，C 在第 2 栏。B 的节页数为 2。|
|hard|A、B 在第 1 页的前两栏。B 用硬分页回到第 2 页首栏，C 从第 2 栏开始。两页分别使用 A、B 页眉。|
|switch|A 节单栏。B 节从 7 重新编号，两栏各两行，间距 24 磅。C 节三栏各一行，间距 18 磅。D 节回到单栏，首行仍在第一页，第二行在下一页，页眉取 D，末行显示 8/2/2。|
|flow-six|第一节 6 个单行段落，首栏 5 行、次栏 1 行。B 占第 3 栏，第二页从 C 起，页码为 8。|
|flow-lines|一个段落包含 7 个段内换行，前 5 行在首栏，后 3 行在次栏。B、C、D 与 flow-six 相同。|
|flow-long|A 节单段 18 行，前 15 行填满第一页，末 3 行在第二页首栏。B 和 C 在第二页的后两栏从 7 开始，D 在第三页显示 8。|
|flow-soft|与 flow-long 占用相同的栏和页。整段不含换行符，依靠单词间的空格自动换行。|
|flow-deep|A 节单段 33 行，占满两页后延至第三页首栏，节页数为 3。B 和 C 在第三页，D 在第四页。|
|flow-offset|B 节从第一页次栏起排 13 行。第二页页眉取 B，末行显示 8/2/2，C 和 D 在同页的后两栏。|
|flow-eleven|第一节 11 个单行段落，分别占 5、5、1 行。B 从第二页首栏开始，B、C、D 同页显示 7。|
|flow-sixteen|第一节 16 个单行段落占满第一页并延至第二页首栏，节页数为 2。第二页页眉用 A，B、C 的正文页码为 7，D 在第三页显示 8。|

固定等宽三栏样本纸宽 600 磅，左右边距各 36 磅，栏宽 164 磅，间距 18 磅。逐行检查横坐标 36、218、400 磅。用灰度像素核对 209 和 391 磅处已使用的栏间分隔线。纸张、版心和栏定义相同的节共用剩余栏，手动换栏和下一栏分节均占用一道栏间距。等宽连续换栏的样本按实际行高流排，版心高 96 磅，每栏容纳 5 行 18 磅的正文。

对于下一栏分节，Syntra 按栏数、分隔线、栏宽比例和内部栏距判断是否共享版面。最后一栏之后的间距不参与计算。栏布局改变时从下一页首栏开始，这是项目的分页规则，仍需在 Word 核对。连续节可以在同页更换版面。不等宽三栏起点为 36、174、434 磅，间距为 12、30 磅。

- 运行 `./scripts/test-e2e.ps1 -Grep 'Writer body page counts distinguish continuous|Writer columns|Writer body page counts follow field positions|Writer body page counts bind footnote'`，在 Chromium 和 Firefox 核对字段文本、段落所在页、纸宽、页眉和补页标志。三栏样本另测编辑器和独立 HTML 的栏起点。在 chain 的 A 节末插入换栏符，检查第二栏留空、B 位于第三栏、C 和 D 移至第二页。在 mixed 修改 B 的正文，在 flow-sixteen 修改 A 的第二页首行，分别等待保存、导出并重新导入。8 个单段样本逐行检查文字所在的栏与页，并把独立 HTML 窗口从 736 缩至 720 像素，确认栏宽保持不变。对跨页单段编辑末行，flow-soft 另跨第一页和第二页替换选区，确认保存后的段落 ID 和分节不变。导出并重新导入，检查段落数、全文和分页。switch 和 unequal 核对原件和重新导入件在同一页连续改变栏数、栏距及分隔线，下载的 HTML 在 1000 和 650 像素窗口中检查栏起点和行高。
- 在 different、variable、variable-soft 和 variable-long 的末栏编辑，核对段落 ID、分节和重新导入后的文字。将独立 HTML 的窗口宽度改为 730 和 1050 像素，检查各栏的起点、宽度和行序。variable-soft 未指定字体，编辑器和独立 HTML 的正文默认使用与打印相同的 11 磅 Arial。
- 独立 HTML 导出时按文档纸张和实际排版计算正文、脚注和尾注中的页码域，结果以静态文字保存。下载件不包含固定纸张的页眉和页脚，调整浏览器窗口或重新打印时不会改写域值。无页码依赖的 HTML 不启动浏览器。有页码依赖时服务端需要与 PDF 相同的打印浏览器，测量失败或结果不收敛时返回错误。直接使用 Rust 库时通过 `syntra_export::writer_to_html` 传入打印回调。
- 在脚本运行前解析 HTML，逐段核对 26 组样本的三个域。另用 `folio-locations` 检查总页数保持 4 时正文条件从 Early 变成 Late、罗马数字 VIII、表格 82 和末行求和 28。用 `note-fields` 核对正文、两条脚注和尾注的页码与序列独立计数，检查脚注表格公式为 39。
- 运行 `python -B tests/office/probe_sections.py <新目录> --dotnet <dotnet路径> --soffice <soffice路径>`。逐份核对原件和另存件的节属性、页眉关系、字段指令、分页位置和四组 SDK 规则。实际打印后逐页核对纸张、行坐标与完整文本，要求两次打印坐标一致。空白页另查像素。十二个反例中，前八个分别删除页眉、删除补页、在补页上画框、交换前两页、遮住第二条栏间线、只移动次栏首行、擦除 switch 的双栏分隔线和 unequal 的第三栏前分隔线。另四个反例检查续页丢失栏间线、下一节起点偏移、宽栏同行第二个词偏移和连续节未跟随末页平衡高度移动。
- 把含 26 组原件和另存件的整份输出目录复制到装有 Microsoft Word 的 Windows 测试机，运行 `./e2e/tests/check-office-native.ps1 -Folder <输出目录> -WriterSections`。先核对原件、两轮哈希、文档结构和 SDK 结果，再通过 Word 分页并打印副本。按同一组预期检查页面、页眉、字段、坐标和分隔线。遇到差异时保留输出 PDF 和 JSONL，可用 `-FixturePattern mixed.docx` 单独复核该样本。
- `report.json` 中的 `lo_original` 和 `lo_reopened` 分开保留外部读者的实测结果。缺页记作 `actual=null`，空白页记作 `actual=[]`。LibreOffice 26.8.3.1 的 shared、overflow、resize、signed、single 两轮共 22 条逐页差异。SECTIONPAGES 在原件中保留 999，在另存件中为空。shared 的第二页使用 C 页眉，B 的重编号到第二页才出现，导出的 PDF 只有三页。overflow 的第二页仍用 A 页眉，resize 仍为一张 360 磅宽的纸。chain、mixed 和 hard 两轮均输出四页，共 24 条逐页差异。flow-six、flow-lines、flow-eleven 打印四页，flow-sixteen 打印五页，这四组共 34 条。flow-long、flow-soft 打印五页，flow-deep、flow-offset 打印六页，这四组共 44 条。十一组固定三栏样本每页均用 A 页眉。switch 两轮各打印两页，页眉均取 A，页码为 1、2，原件的节页数保留 999，另存件为空，另有 4 条差异。另五组有 24 条差异。equivalent 四页都用 A 页眉。different 输出四页，页眉依次为 A、B、B、D，页码为 1、7、8、9，NUMPAGES 显示 5。unequal 两页都用 A 页眉。variable 和 variable-soft 的文字分配相同，但 B 节仍显示第 1 页。上述 22 组有 152 条逐页差异。加上以下四组共 190 条，仍需 Word 对照。

#### 不等宽分栏跨页

|样本|Syntra 的物理分页与字段预期|
|---|---|
|flow-tracks|三栏宽 126、230、130 磅。单段 33 行填满前两页，第三页首栏排 Row30 至 Row32。B、C 在第三页第二、三栏显示页码 7。D 在第四页显示 8。|
|flow-gaps|栏宽均为 160 磅，间隔 12、36 磅。B 从第一页第二栏开始，先排 10 行。第二页首栏末行显示 Row12/8/2/2，C、D 在第二、三栏。|
|flow-wrap|与 flow-tracks 同宽，段内没有换行符。第一页依次放 5、10、5 个词，第二页首栏放余下 3 个词，B、C 紧跟在第二、三栏。D 在第三页开始。|
|variable-long|与 flow-wrap 第一页相同。第二页按 3、6、3 个词平衡到三栏，每栏三行。连续节 Beta 在同页回到左边距，纵坐标为 117 磅。页眉显示 HeadA/2/2/2，正文显示 Beta/7/1/2。|

打印坐标从纸张左边缘量起。不等宽样本的栏起点为 36、174、434 磅，分隔线为 168、419 磅。flow-gaps 的栏起点为 36、208、404 磅，分隔线为 202、386 磅。按词检查宽栏内的第二个词，计入前一词的实际字宽和空格。浏览器用例同时检查末行编辑、保存和重新导入后的分栏。

LibreOffice 26.8.3.1 在原件和另存件中均将 flow-tracks、flow-gaps、flow-wrap 分别打印为 6、6、5 页，始终沿用 A 页眉。variable-long 为两页，但 Beta 显示第 2 页。四组两轮共 38 条逐页差异。用 `-WriterSections` 在 Word 复核 52 份文件，重点看下一栏分节在自然换页后的位置和重编号。

#### 分栏变化后的浮图锚点

[四组样本](probe_column_anchors.py)的纸宽为 600 磅，纸高为 216 磅。左右边距各 36 磅，上下边距各 60 磅。三栏宽 126、230、130 磅。前一节自然排版，下一栏分节后的 Mark 段落同时放三幅 30 × 24 磅的带链接图片。

|样本|前一节行数|Mark 所在页、栏|段落起点 x|栏右对齐图 x|上页边距内按栏居中图 x|
|---|---:|---|---:|---:|---:|
|anchor-middle|1|第一页第二栏|174|374|274|
|anchor-last|6|第一页第三栏|434|534|484|
|anchor-next|11|第二页第一栏|36|132|84|
|anchor-return|16|第二页第二栏|174|374|274|

横纵坐标从每页纸张左上角量起。栏右对齐图片从段落顶部 60 磅开始。第二幅图片横向相对页边距右对齐、纵向相对段落下移 32 磅，四组均在 (534, 92)。第三幅图片的纵坐标为 18 磅。以实际栏宽计算居中位置。打印测量分节时先隐藏尚未定位的图片，以免图片越出栏边界改变分页。试算栏高时复制含图片的段落曾使 Chrome 无头打印超时。测量副本跳过绝对定位的图像，保留行内图片的外框。

- 运行 `./scripts/test-e2e.ps1 -Grep 'Writer anchors follow'`。在 Chromium 和 Firefox 检查编辑器及 740、1050 像素宽的独立 HTML。除坐标外，逐一核对 HTML 图片中心命中的链接。给首个样本增加 10 行，检查三图随段落移到第二页第一栏，保存、导出、重新上传后再次核对。
- 运行 `python -B tests/office/probe_column_anchors.py <新目录> --dotnet <dotnet路径> --soffice <soffice路径>`。逐件核对分栏、三个锚点的参考系、图片尺寸、链接关系与 SDK 四组规则。打印后检查文字、页序、链接框和绿色图块像素。五个反例分别横移链接框、遮盖图片、删除链接、交换两页和替换网址。用 `--verify` 复验归档。
- LibreOffice 26.8.3.1 把四组 Mark 分别放在第 2、2、2、3 页，全部从首栏开始。栏右对齐图片的横坐标均为 534 磅，按栏居中的图片均为 285 磅。原件和另存件共八处样本差异。用 `./e2e/tests/check-office-native.ps1 -Folder <目录> -WriterColumnAnchors` 在 Microsoft Word 检查两轮文件。

### 复验归档的打印结果

在 Word 测试机上把各自归档目录传给 `./e2e/tests/check-office-native.ps1 -Folder <目录>`。连续节、混合换栏、分栏浮图、奇偶页浮图分别选 `-WriterSections`、`-WriterColumns`、`-WriterColumnAnchors`、`-WriterBindingWrap`。各组复用打印检查器的 `--word-inputs` 校验原件、另存件和 SDK 记录，`--word` 校验 Word 生成的 PDF。用 Syntra 参考 PDF 回放这两个入口只验证检查器。实机验收还需 Word 应用身份、版本及真实输出。

在仓库根目录运行 `python -B tests/office/probe_sections.py <原输出目录> --verify`。混合换栏、分栏浮图、奇偶页浮图及制表位样本分别替换为 `probe_columns.py`、`probe_column_anchors.py`、`probe_binding_wrap.py`、`probe_flow_tabs.py`，使用各自的完整目录。复验需安装 PyMuPDF，保留原始 DOCX、打印日志、两轮 PDF、另存件、反例及 `report.json`。应使用生成归档时的测试程序版本，打印测试源码也会参与摘要比对。

复验只读取本地文件。它重算文件摘要、打印次数、坐标、页面差异及总数，重读两轮文档结构和 SDK 记录，逐份确认反例仍会失败。缺少证据或结果不一致时退出失败。复验沿用报告中记录的外部程序版本和 SDK 结果，不启动 Office 或重新执行 SDK 验证。要更新外部程序实测结果，请用原生成命令指定新目录。

### DOCX 自然分页与混合锚点

在仓库根目录运行 `python crates/export/tests/writer_pagination.py "$out"`。使用装有 Chrome 或 Chromium 的机器，按需设置 `SYNTRA_PDF_BROWSER`。脚本生成独立 DOCX，调用服务端生产打印路径，另存并重新导入删除前 12 段后的文档，再用 PyMuPDF 检查两份三页 PDF 和一份十六页手动分页对照。脚本在 `pagination.json` 中记录实测坐标、测试日志和样本摘要。CI 汇总阶段重新打开这些文件核对。

检查脚注时沿 `word/_rels/document.xml.rels` 中唯一的内部脚注关系读取目标。原件使用 `word/notes/footnote-entries.xml`，仅另存也可改为 `word/footnotes.xml`。反例 `wrong-footnote-part` 保留原脚注文件，将关系改指正文，检查器必须拒绝。

纸张 432 × 360 pt，版心高 276 pt。原件有 34 个段落，共 48 行，行高 16 pt，每页排 17 个整行。F22 至 F36 属于同一段落，中间只有换行符。两张图片的锚点都在 F35 文字前，已进入该段第二页，定位仍以段首 F22 为准。F38 含一张无链接的版心图片且左缩进 20 pt。以下坐标为 Windows Chrome 实测，从纸张左上角起算，单位为磅。

|对象|原件页码与位置|删除前 12 段、另存重开后|
|---|---|---|
|F22 简单页面坐标|第 2 页 (96, 90)|第 1 页 (96, 90)|
|F22 段落相对位置|第 2 页 (270, 128.25)|第 1 页 (270, 207.75)|
|F38 版心右下对齐|第 3 页 (327, 228)|第 2 页 (327, 228)|

检查逐页文本、链接矩形、图片原始范围、裁切后四个色块与框外空白。分别构造错误原点、遮住无链接图、遗留测量链接、多出空白尾页四个负对照。缺失、重复、越界的测量编号须使打印失败，不能交付测量页。

只有存在按页面或版心定位且不绕排的图片时，服务端才会先用临时链接测量段落所在纸页的原点。两遍打印共享 35 秒浏览器时限。测量件走现有 PDF 检查器的 32 MiB、500 页及对象数限制。该检查覆盖服务端 PDF，不涵盖独立 HTML 的打印、双侧绕排或 Word 实机分页。

### DOCX 表格网格与分页

`python crates/export/tests/make_writer_grid.py` 由手写 XML 生成 `writer-grid.docx`。汇总时逐字节比对生成结果和仓库样本。`DOCX.GRID.*` 的十项负对照分别检查首尾省略列、横向跨度、纵向合并、嵌套内容、零边距、表头重复、行分页限制、链接和编辑结果。用 `cargo test --locked -p syntra-export --test writer_grid` 检查两次读写、无效跨度、合并区域重叠、悬空延续格和会被隐藏的内容。历史行、网格与单元格属性不覆盖当前属性。

`./scripts/test-e2e.ps1 -Release -SkipBuild -Grep 'Writer table grid'` 覆盖 Chromium、Firefox 编辑和重开。第一行是重复表头，第二行的中间两列纵向合并到第三行。第二行两端各省略一列，第四行省略首列。浏览器检查单元格边界和内边距，将第四行的 `EditHere` 改为 `EditHere!`。重开后独立读取导出的 DOCX 和 PDF，核对嵌套表链接、可点击区域、每页表头、12 个应在同一页的段落和 50 个允许跨页的段落。PDF 链接矩形至少覆盖标签文字包围框的 85%。分页检查按段落归属和顺序断言，允许不同阅读器使用不同字体和页数。

使用 `office_fixture_smoke` 生成原件和编辑件，再运行下文的 `boundaries` 实机脚本。LibreOffice 用独立配置打开这两个文件并导出 PDF。`browser-comparison.json` 的 `grid` 字段记录每份样本的分页和链接覆盖率。汇总时分别篡改行首偏移、目标地址、表头属性和 PDF 链接位置，验证检查能检出这些差异。

Windows 本机实测，LibreOffice 打开的原件和编辑件、Chromium 与 Firefox 下载的打印件均为 5 页。12 段同页内容都在第 2 页，另 50 段分布在第 2 至 5 页。嵌套表链接覆盖率在 LibreOffice 导出的 PDF 中为 100%，两种浏览器下载的 PDF 中均为 97.69%。

### DOCX 多作者修订

[双作者样本](../../crates/export/tests/fixtures/review-mixed.docx)由[独立生成器](../../e2e/tests/writer-revision-docx.py)写入五处修订。Alex 删除正文里的 draft 和表格 B1 末尾的 X，Blair 插入正文里的 final、A1 末尾的加号和二级列表末尾的感叹号。固定 ZIP 时间与平台字段，生成结果必须与仓库原件逐字节一致。

Writer 的 Changes 面板提供逐条和全部接受、拒绝。运行 `-Grep 'Writer reviews'`，两种浏览器都从原件分别开始三次审阅，等服务端保存后刷新页面并导出。单条分支拒绝加号、接受感叹号，再导出三处未决修订。全部接受时必须得到 Review final、North+、South、Stage!，全部拒绝时必须得到 Review draft、North、SouthX、Stage。两条路径均保留 Milestones 与 End。

上面的 `review` 命令在 LibreOffice Writer 通过 UNO 实际选中修订并执行审阅。原件、未审阅导出件及部分处理件各执行两种批量操作，原件另做单条处理。重新打开七份另存件，另读两份已全部处理的导出件。[独立校验](../../crates/export/tests/writer_cases.py)核对 `writer-evidence.json` 和 DOCX 内的标准 XML，检查段落顺序、表格坐标、列表层级、修订方向、文本、作者、时间与编号唯一性。破坏性对照包括移除整条删除记录。交叉验证还会将全部拒绝的文件冒充全部接受的文件，更新摘要后仍应被拒绝。当前样本未覆盖批注和跨段标记。

### DOCX 段落标记与批注

[段落样本](../../crates/export/tests/fixtures/review-boundaries.docx)包含正文、两个相邻单元格和两级列表。每处都有一个插入和一个删除段落标记。批注部件由主文档关系指向 `feedback.xml`。在 Changes 中按标记左侧的正文选择 `paragraph break after Parent` 并接受。ParentChild 合并为一级项，Sibling 变成第一个子项，Child 原来的批注仍只选中小写 l。

|审阅|正文|A1 和 B1|列表|
|---|---|---|---|
|全部接受|AlphaBeta、Gamma|NorthEast 与 South、West|ParentChild 保留一级，Sibling 保留二级|
|全部拒绝|Alpha、BetaGamma|North、East 与 SouthWest|SiblingNext 和 Leaf 都在 Parent 下，Last 仍为一级|

[独立检查](../../crates/export/tests/boundary_cases.py)从标准 XML 读取段落、编号级别、标记类型、修订作者和日期、批注内容、两端的 Unicode 位置及引用。比较源码生成件、Rust 重存件、逐条处理件、两种批量处理件和两个浏览器的下载件。负对照把批注终点从 Be 移至 Beta，保留文字、作者、编号和标记数并更新摘要，比较仍须失败。

[UNO 观察脚本](../../e2e/tests/writer_boundaries.py)在原件和无批注对照件中执行相同的批量操作，另在原件选中第三处删除标记并接受。另存后重新打开，读取实际段落和批注选区，再独立解析保存的 DOCX。LibreOffice Writer 26.8.3.1 在无批注样本识别六个标记。有批注时，原件和 Syntra 重存件均漏读 Beta、South 后的插入标记，全部拒绝后两处没有合并。Syntra 已处理完成的文件在 Writer 中重开，两处均已合并。对照记录在 `boundaries-evidence.json`，摘要的 `boundaries.libreoffice.missing_inserted_separators` 列出实际差异。仅外部读者允许记录上述差异，Syntra 导出件缺任一标记都会失败。

[列表边界样本](../../crates/export/tests/fixtures/review-transitions.docx)在列表首尾及嵌套子项后放置四个标记。接受 Intro 后的删除标记，IntroFirst 保留正文格式，Second 成为列表首项，Child 仍是子项。全部接受还会得到编号项 LastAfter。全部拒绝应得到二级项 ChildTail 和普通段落 LeadSolo，原来的单项列表消失。检查四条批注的起止位置，尤其是合并后落在同一段内的选区。

[表格边界样本](../../crates/export/tests/fixtures/review-edges.docx)在表格前、两个单元格末尾及表格后的第一段设置标记。逐条接受 Before 后的删除标记时，只清除这一条标记，两个单元格仍分别为 East 和 West。全部接受和逐条接受的可见文字相同，待审标记数分别为零和三。全部拒绝只合并表格外的 AfterEnd。检查从正文进入 A1 和从 B1 回到正文的两条批注。

LibreOffice Writer 26.8.3.1 在列表边界样本上的结果符合预期。在表格边界原件和重存件中只读到 After 后的标记，遗漏 Before、East、West 后的标记。进入表格的批注保留，离开表格的批注丢失。Syntra 导出的全部拒绝件在 Writer 重开时可见两条批注。逐份差异记在 `edges.libreoffice.table_differences`。在 Word 复核时，从原件分别执行单条、全部接受和全部拒绝，另存重开后比较标记、批注选区和表格结构。

### XLSX 动态数组

用外部 [XlsxWriter 样本](../../crates/export/tests/fixtures/generate_spills.py) 同时检查动态和固定数组。C2 的 `SEQUENCE(A1,2,5,B1)` 生成两列，F1 为 `SUM(C2#)`，F2 直接读取 D2 加一。H2:H3 始终是固定数组，J2 的文字 `C2#` 应原样保留。

|导出文件|A1|预期区域|F1|D6|
|---|---|---|---|---|
|spill.xlsx|2|C2:D3|32|STOP|
|spill-grown.xlsx|3|C2:D4|60|STOP|
|spill-shrunk.xlsx|1|C2:D2|12|STOP|
|spill-blocked.xlsx|5|仅锚点报错|#SPILL!|STOP|
|spill-restored.xlsx|5|C2:D6|140|23|

运行 `-Grep 'Calc dynamic spills'`，两种浏览器每一步都等待服务端保存、下载、重新上传，并把新文档作为下一步输入。清除 D6 后再把步长从 2 改成 3，要求 D6 为 32，F1 为 185。独立脚本 [dynamic_cases.py](../../crates/export/tests/dynamic_cases.py) 使用 openpyxl 读取缓存，另查 XML 公式、区域、关系和 XLDAPR 元数据。受阻时 XLSX 的两个错误缓存均为 `#VALUE!`，浏览器重开必须重算出 `#SPILL!`。交叉验证把受阻件替换到恢复件的位置并重算摘要，要求按内容拒绝。

LibreOffice 每个文件分别执行开档、改成 3 行、收缩为 1 行、改成 5 行、清除已有障碍并改变步长。输入、障碍和固定数组必须正确。查看 `calc-evidence.json` 的 `stages` 和 `print-evidence.json` 的 `spills` 逐格差异。26.8.3.1 和 26.2.7.3 在五份文件的全部 25 个阶段中，F1 的 `ANCHORARRAY` 均返回 525。原件增至三行后 C4:D4 仍为空，缩至一行后 C3:D3 重复第一行的 5 和 7。执行并记录成功不代表结果相同。

两版有四份样本的读数完全相同。差异集中在 `spill-blocked`。26.8.3.1 在 C2 先报 541，改为三行后生成 C2:D4，随后缩小或清障仍没有正确更新范围。26.2.7.3 在五个阶段均只给出 C2 的 5，F2 为 1。清除 D6 并改变步长后仍没有第二个数值。按原始溢出预期比较，五份文件分别有 97 和 102 处单元格偏差。严格公式检查同时汇总普通函数和动态数组，按文件列出地址。两版分别通过 87 项开档与操作检查和 40 项汇总反例，严格检查保留失败状态。把任意阶段的 D2 改为 123、把初始 C2 改为 6 或沿用清障前的结果，都不能通过这组已知差异的校验。

在 Microsoft Excel 桌面运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'spill*.xlsx'`，检查 Formula2、HasSpill 和 SpillingToRange。每个文件都先收缩再主动设置障碍，要求锚点和依赖都报溢出，清除后重新计算所有输出。

### XLSX 多字段透视表

用 `report-pivots.xlsx` 检查共享同一份缓存的 Sum、Count 和 Average 三张报表。源区域为 Data!A1:D9。Channel 单选 Web，State 多选 Open、Paid 并隐藏 Void。单选项目的排列与缓存字典相反，按 [MS-OE376 的 pageField 规则](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oe376/a7a4a735-5351-4b3f-b1d3-8bafcd09dc23)先解析项目，再取缓存值。原始 East 有两笔金额和一段文本，West 有一笔金额和一处空值。

|阶段|East 求和、计数、平均值|West|North|Other|
|---|---|---|---|---|
|打开原件|24、3、12|20、1、20|无|无|
|B3 改成 30，追加 North，刷新 A1:D10|44、3、22|20、1、20|9、1、9|无|
|在编辑件中把 B3、B8 改成 50、8，D6 改成 Open，C7 改成 Web，再次刷新|72、3、24|420、2、210|9、1、9|800、1、800|

- `office_fixture_smoke` 生成 `report-pivots-edited.xlsx` 时还交换源表第 2、5 行，导出后重开、刷新并再次导出。openpyxl 按类型解码每条缓存记录，逐个字段对照实际源行，同时核对筛选、聚合、分组索引和结果区域。九个负对照覆盖筛选单选与多选、三种聚合、记录值、源范围、输出和行项目。
- 在 Calc 数据表选中含表头的 A1:D10，点击 Tools → Data tools → Refresh pivot。检查三张表同时更新，并且撤销、重做和重载后结果一致。两种浏览器分别导出、上传并重新打开，单独在 Average 表刷新 B3 改成 50 后的结果，应为 32。跨应用检查还会用原件替换浏览器导出件并同步改写摘要，拒绝内容过时的报告。
- LibreOffice 通过 UNO 调用三张表各自的 `DataPilotTable.refresh()`，记录源区域和实际结果。对原件也做最后一步改值，此时仍无 North。检查 `calc-evidence.json` 中的 `opened`、`changed` 和 `print-evidence.json` 的 `stale_pivot_refresh`。
- 在装有 Microsoft Excel 的独立桌面运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'report-pivots*.xlsx'`。原件和编辑件应有 8、9 条缓存记录。若 Excel COM 实际由 WPS 提供，显式加 `-WpsPivots` 可单独核对工作表从 A5 开始的结果和改值刷新。WPS 12.0 返回的 RecordCount 和 DataBodyRange 与实际记录数和数据行不符，WPS 结果仅用于验证显示和刷新。

### XLSX 跨表图表与结构编辑

`linked-series.xlsx` 的 Report 表在 B2 放置一张双系列柱形图。Sales 和 Returns 的系列名与数值来自 `Q1's Data` 的 B、C 列，分类来自 Places 的 A 列。直接取用原件和编辑件可分别检查三种来源的变化。

- Rust 生成 `linked-series-edited.xlsx` 时，在两张来源表的第 3 行插入新点，再删除原末行。在数值表 B 列前插列，将 Sales 改成 Revenue，表名改为 `Q2's Net` 并移至末尾。Report 的图表仍锚定 B2。编辑后分类为 East、North、West，Revenue 为 10、15、20，Returns 为 1、8、2。
- openpyxl 检查两个系列的引用、缓存索引、点数和单元格。七个负对照改动系列名引用、分类所在表、系列列、范围终点及三类缓存。Rust 另查单个系列使用固定值、整列删除、删除后同名重建、越界插入和打印 SVG。两个客户端分别修改数值表和分类表后，两端应收敛，撤销只回退各自的修改。
- LibreOffice Calc 通过 UNO 读取图表对象。将首个系列名改为 Adjusted，第二系列中间点改为 −4.5，分类改成 Other。检查 `calc-evidence.json` 中两份文件的 `chart` 与 `changed_chart`。在独立的 Microsoft Excel 桌面运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'linked-series*.xlsx'` 复核。
- 浏览器在原件的数值表前插入 B 列，将 C1 改成 Revenue，D3 改为 7.5，Places!A3 改为 Central。检查编辑器 SVG、保存重开、再次上传和下载件。openpyxl 应从实际下载的 XLSX 读到三处改值，分类仍来自 Places，两个系列分别引用 C、D 列。

当前模型以工作表 ID 绑定跨表来源，复制图表所在表时本表引用随副本移动。来源完全删除后保留 `#REF!`。带公式的命名区域和外部工作簿仍需单独验证。

### XLSX 命名区域图表

`named-series.xlsx` 与跨表图表使用同一组数据。标题 DisplayName 的作用域是 Report，单元格却在数据表上。分类 Regions 指向 Places。数值系列分别引用工作簿级 `[0]!Amounts` 和数据表级 `'Q1''s Data'!Amounts`。图表只保存作用域和名称，坐标随名称定义更新。标题支持单个单元格，分类和数值支持单行、单列、跨表有序区域的并集及下述 OFFSET 和 INDEX 形式。外部工作簿及其他引用表达式仍须另测。

- 运行 `cargo test --locked -p syntra-export --test xlsx_render_fidelity named`，检查修改定义、复制工作表、删除作用域后同名重建、缓存失效和超预算引用。前端的 `cross_sheet_chart_history_moves_only_the_referenced_coordinates` 同时覆盖直接引用和名称，核对插删、改名、移表、删除和历史回放。
- `named-series-last.xlsx` 是只改变标签页顺序的手写对照。独立读取器逐部件核对只有工作簿内的表顺序和名称所属表序号发生变化。`named-series-edited.xlsx` 经 Syntra 插删、改值、改名和移表。八个导出反例分别破坏定义范围、作用域、分类、标题、系列引用或缓存，另一个反例让换序后的局部定义仍指向原序号。
- 通过 `calc-evidence.json` 和 `print-evidence.json` 的 `named_chart` 复核 LibreOffice。Windows 上 Calc 26.8.3.1 在末表样本中偶尔将第一个系列解析到同名局部区域。换序对照读出 1、2、3，预期是 10、20、5。编辑件读出 1、8、2，预期是 10、15、20。把第二系列中间值改为 −4.5 后，两个系列同时变化。只有这一精确偏差记为 `diverged`，其他错误必须拒绝。验证脚本成功表示证据齐全，差异仍需单列。
- 同名区域对照使用 `named-series.xlsx`。`baseline` 保留全局和局部的 `Amounts`，`unshadowed` 只将局部名称及图表中的对应引用改成 `LocalAmounts`。两者在改值前都应读出 10、20、5 和 1、2、3，改值后中间值分别是 37 和 −4.5。两组都必须通过。篡改图表引用摘要、让两组都读取局部数值，验证都应失败。
- 保留各轮 `calc-evidence.json`，用 `python -B tests/office/compare_calc_series.py run1/calc-evidence.json run2/calc-evidence.json` 核对相同输入下的版本、脚本、部件摘要及三个阶段的观测值。稳定性和正确性分别判断。完整批次曾在输入摘要相同的情况下，仅 `baseline` 发生串用。另有 60 次短序列开档未复现。下方控制实验直接标识解析作用域。
- 浏览器用例在源表插列并改值，保存页面并重新载入，再下载并上传新文件。检查名称作用域、公式、实际单元格和缓存。独立 Microsoft Excel 测试机运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'named-series*.xlsx'`，核对三份文件的两个系列，改值后把全局 Amounts 改指 F2:F4，要求第一组为 41、42、43，第二组保持其修改结果。

#### Calc 图表作用域实验

先完成常规 Office 验收。`scope-fixtures` 下的十三份工作簿与下方重开实验共用生成器，`schema.scope_fixtures` 单独记录 SDK 结果。`calc_scope_probes_preserve_the_workbook_and_local_chart_series` 在 Syntra 中核对初值、改值、导出公式与重导入。所有样本期望三个系列的中间值从 20、2、20 变为 37、−4.5、37。

在原有图表后追加第三条系列 `[0]!ScopeProbe`。在工作簿、数据表和 Places 上分别定义同名标记，三者都指向 B2:B4。工作表内容、关系、前两条系列的数据缓存保持原样。用 UNO 的 `getSourceRangeRepresentation()` 读取标记系列的实际限定名，可以直接观察名称解析采用了哪个作用域。每次开档都记录工作簿摘要、首次读取、完整重算和修改源单元格后的引用、分类及数值。

|输入|数据表作用域|Places 作用域|
|---|---|---|
|全局与局部都叫 Amounts|两列都取局部 C 列|取全局 B 列和局部 C 列|
|局部改为 LocalAmounts|两列正确|两列正确|
|全局定义改用 OFFSET 或 INDEX|两列都取局部 C 列|丢失全局系列，只剩局部系列和标记|
|局部 Amounts 使用并集|两个原始系列均丢失，只剩标记|丢失局部系列|
|改名为 LocalAmounts 后使用同一并集|丢失局部系列|丢失局部系列|

Windows 上 LibreOffice 26.8.3.1 用默认并发、单线程和两线程分别做 250、45、150 轮。前九份输入共开档 4,005 次，严格检查拒绝了 2,220 次差异，其中重复局部列 1,328 次、遗漏全局系列 892 次。三阶段都观察到相同的绑定。下表为定向实验的计数，不能外推到普通文件。

|固定输入|记录|
|---|---|
|固定区域，数据表居中|443 次正确，2 次串用。两次都读到数据表级标记|
|固定区域，数据表在末位|438 次串用，7 次正确。7 次都读到 Places 标记|
|局部名称改名|两种顺序共 890 次均正确，标记仍会变化|
|图表页从第一位移到第二位|445 次均为全局标记，数值正确|
|OFFSET，数据表居中或在末位|分别漏掉全局系列 445 次和 3 次。末位另外 442 次串用|
|INDEX，数据表居中或在末位|分别漏掉全局系列 442 次和 2 次。其余分别串用 3 次和 443 次|

单线程下各输入的作用域稳定，仍有 225 次错误。Syntra 在同一批九份文件上均按显式作用域正确解析。

首次在没有标记系列的同名并集样本中观察到两列数据都消失，源单元格和分类仍能更新。为区分同名和多区域的影响，新增同名与异名各两种表序，随前九份一起重测。单线程、默认并发与双线程各 10 轮，严格检查分别检出 90、90、90 次差异。390 次开档中，同名并集且数据表居末的 30 次只剩标记。其余三种并集输入共 90 次均只丢局部系列。首次读取、完整重算和改值后结果一致。标记列与全局列数值相同，必须逐阶段验证列数及限定名称。新读者按全局名称正确解析全部 13 份输入时可以通过严格检查，无需复现旧版表序依赖。

源码与上述现象一致。本机 LibreOffice 26.8.3.1 的[工作表导入任务](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/sc/source/filter/oox/workbookfragment.cxx#L322-L361)在[初始化时写入当前表号](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/sc/source/filter/oox/worksheethelper.cxx#L934-L938)。[图表转换](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/sc/source/filter/oox/excelchartconverter.cxx#L77-L90)取工作簿共享的当前表号作为公式基准，[每张表的绘图处理完才清空它](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/sc/source/filter/oox/worksheethelper.cxx#L1001-L1007)。编译器[跳过 `[0]!` 前缀](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/sc/source/core/tool/compiler.cxx#L2451-L2462)，随后[优先查基准表的局部名称](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/sc/source/core/tool/compiler.cxx#L3828-L3844)。据此推断，第一张表的图表可继承最后初始化的工作表作用域。顺序和并发都会影响它。动态名称还有独立限制，图表构建数据序列时[跳过无法解析为区域的令牌](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/sc/source/ui/unoobj/chart2uno.cxx#L2597-L2606)，[名称转换要求可直接取出引用](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/sc/source/core/tool/reftokenhelper.cxx#L176-L185)。实验能确定错误已在首次读入时出现，未直接记录上游每个工作线程的调度顺序。

Windows 上用同一份输入在 26.2.7.3 和 26.8.3.1 各做三组，每组 10 轮，分别以默认并发、单线程、两线程运行。六组进程均正常退出，计数相同。每组 130 次开档有 30 次重复局部列、20 次缺全局系列、30 次缺局部系列、10 次仅剩标记。另 30 次数值正确，但标记解析成局部名称。只有图表移至第二张表的 10 次同时通过绑定和数值检查。合计 780 次开档，540 次有系列差异，720 次标记未指向全局。两者有重叠。

每组最后再打开六份不带标记的[名称刷新对照](#calc-名称刷新对照)，避免新增标记本身掩盖系列缺失。六组共 36 次开档，均复现下表中的分类并集内部缓存、动态数值或局部并集各丢一列。严格模式返回 1。

以下命令沿用上文的 `$lo` 和 `$out`。每次写新文件，保留中断或失败的原始记录。`MAX_CONCURRENCY` 限制 LibreOffice 的[线程池并发数](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/comphelper/source/misc/threadpool.cxx#L134-L150)。核对结果时 `varying` 列出相同文件重复开档出现不同绑定的样本，`differences` 统计不满足全局与局部独立引用的开档次数。`non_global` 统计标记没有绑定到全局的次数，`refresh` 逐项报告未加标记时的改值结果。默认模式核对记录完整性及上表中的对应关系。加 `--strict` 同时要求三个检查均无差异。跨版本时将两版采集的日志路径合并到 `$logs`，使用 `python -B e2e/tests/series_scope.py $source @logs --matrix --strict`。每个版本必须恰好覆盖三种并发设置且所有组轮数一致。

```powershell
python -B tests/office/test_series_scope.py
if ($LASTEXITCODE) { throw 'Scope controls failed' }
$source = Join-Path $out 'named-series.xlsx'
$run = [guid]::NewGuid()
$oldLimit = $env:MAX_CONCURRENCY
try {
    $logs = foreach ($limit in 'default','1','2') {
        $env:MAX_CONCURRENCY = if ($limit -eq 'default') { $null } else { $limit }
        $log = Join-Path $out "scope-$run-$limit.jsonl"
        $rounds = 10
        & "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" $source scope --rounds $rounds --scope-output $log | Out-Host
        if ($LASTEXITCODE) { throw "Scope capture failed for $limit" }
        $log
    }
} finally {
    $env:MAX_CONCURRENCY = $oldLimit
}
python -B e2e/tests/series_scope.py $source @logs --strict
if ($LASTEXITCODE) { throw 'Scope evidence mismatch' }
```

#### 动态与多区域来源

手写的 `dynamic-series.xlsx` 刻意保留三点缓存 10、20、5。全局 Amounts 用 OFFSET 和 COUNT 计算长度，实际只有 10、20。局部 Amounts 取 C2:C3 和 C7，分类取 A2:A3 和 A7。C4 的 96 和 A4 的 Skipped 不能进入图表。插列后写入 C4 并改动 D3 和分类，期望两个系列分别为 10、20、17 和 1、7.5、3。

- 运行 `cargo test --locked -p syntra-export --test xlsx_render_fidelity dynamic_names`，核对追加和删除、改名、逆序区域、负偏移、SUM、扫描预算和旧缓存。图表刷新和聚合共用范围计算。单个名称最多 64 个有序区域，每段须位于一张表中。OFFSET 可指定正整数尺寸或继承基准大小。INDEX 可在同表多个候选区域中选择，取单元格、整行、整列或作为矩形终点。偏移量、尺寸和选择参数可用整数、跨表整数单元格、COUNT 或 COUNTA，后三种还可以加减整数。运行 `cargo test --locked -p syntra-export --test xlsx_render_fidelity dynamic_index`，核对参数表与数据表分别插列、插行和改名后的图表与合计。这里验证的是名称定义，普通单元格里的 OFFSET、INDEX 函数调用不在此范围内。
- `cargo test --locked -p syntra-export --test xlsx_render_fidelity nested_names` 验证双 INDEX 端点正向、反向与重合，检查局部名称优先、显式限定不回退、全局名称的作用域和结构编辑后的导出重开。循环、缺失名称、跨表端点、非单格参数及超额展开必须失败。用 `named_index_history_rebases_independent_area_owners` 复核两端分别编辑源表、合并和撤销后的图表及合计。
- openpyxl 核对名称表达式、各段来源、图表引用和缓存。四个负对照分别改坏计数范围、分类末段、数值末段和新增点缓存。两个浏览器都要重新打开导出件。检查 `browser-comparison.json` 中的 `series.dynamic-series`。
- 在 Windows 的 LibreOffice 26.8.3.1 上，原件和编辑件中四处修改都能回读为 Adjusted、31、−4.5、Other，但图表仍显示对应缓存。核对 `print-evidence.json` 的 `dynamic_chart`，只有完整的预期结果计作匹配。精确复现缓存未刷新的情况单列为差异，其余异常导致检查失败。
- 在 Excel 测试桌面运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'dynamic-series-edited.xlsx'`。追加 31 并修改第二个区域，核对第一组变为四个点，第二组最后一个点为 −6，最后一项分类为 Remote。

`index-series.xlsx` 中，分类的最后一个单元格在数据表 E7，第二组数值的末项在 Places 的 C7。原表同坐标有干扰值。全局 Amounts 终点由 INDEX 按 Places 的 B 列计数。插列后写入 C4，直到在 Places!B4 添加标记，第三个点才出现。

- 运行 `cargo test --locked -p syntra-export --test xlsx_render_fidelity index_and_union` 和 `cargo test --locked -p syntra-frontend --features ssr --lib named_index_history`。核对跨表聚合、复制局部名称、同名表删除重建及并发插行插列后的双向撤销重做。
- 运行 `./e2e/tests/check-office-native.ps1 -Folder $out -FixturePattern 'index-series-edited.xlsx'`。先单独改值，保持三点，再追加计数标记，核对四点、跨表末项和最后一项分类。

浏览器负对照把 INDEX 的导出件换成显示值相同的 OFFSET 导出件，同时重算摘要。独立校验应能发现定义和来源表错误。

#### Calc 名称刷新对照

`e2e/tests/series_probe.py` 从 `named-series.xlsx` 生成六份包。保留同名原件，另将局部名称和对应图表引用一同改为 LocalAmounts。在异名对照上分别改变四个区域表达式，每次只改 `xl/workbook.xml` 中的一个定义，修改前的逻辑值不变。写入 B3 = 37、C3 = −4.5 和 Places!A3 = Other 后，回读三处输入、图表数据和 UNO 的 `hasInternalDataProvider()`。原始值见 `calc-evidence.json` 的 `name_probes`。`print-evidence.json` 和 `browser-comparison.json` 分别核对名称定义摘要、实际数据源及改值结果。

|仅改变的定义|Windows Calc 26.2.7.3 和 26.8.3.1 数据源|观察结果|
|---|---|---|
|同名原件与异名对照|工作表|本次两组数据和分类都更新，同名原件另有表序差异，见作用域实验|
|全局 Amounts 改为 OFFSET 或 INDEX|工作表|第一组缺失，第二组与分类仍更新|
|局部 LocalAmounts 拆成两个区域|工作表|第二组缺失，第一组与分类仍更新|
|分类 Regions 拆成两个区域|图表内部|整张图保留旧缓存，数据与分类均未更新|

已验证分类使用并集足以触发内部缓存。单变量结果不说明其他版本或其他类型图表一定有相同表现。验证器接受正确刷新，另行记录表中精确复现的差异，拒绝其他输出和混用的对照结果。

### XLSX 与 PPTX 独立散点坐标

手写样本 `scatter-axes.xlsx` 从另一张表的 A/B、C/D 列读取两组 X、Y，`scatter-axes.pptx` 使用数值字面量。横轴从 10 递减到 −2。第一组为 (−2,2)、(2,5)、(6,8)，第二组为 (10,4)、(0,6)。编辑件只把 (10,4) 改为 (4,4)，其余四点应保持原位。

1. 用 `cargo test --locked -p syntra-export --test scatter_axes` 检查两种文件在编辑和重开后的打印坐标，以及中间和末尾缺少 X 时的点索引。`cargo test --locked -p syntra-doc-engine --lib scatter_extent` 检查自动范围覆盖后续系列，折线在缺失坐标处断开。另运行 `cargo test --locked -p syntra-export --test pptx_render_fidelity scatter_workbook`，单改嵌入表而保留旧缓存，检查新值和空位能否覆盖旧坐标。
2. `office_fixture_smoke` 生成四个文件。独立读取器检查两个数值轴、四段引用、源单元格和缓存。PPTX 导出的嵌入表每个系列占两列。每种格式的六个负对照分别改动来源列、缓存值、轴方向、范围、空值策略和标记开关。
3. 在 LibreOffice 的 `pages` 步骤读取四份文档的图表对象和反向刻度。只允许 Impress 在较短系列末尾补空。Calc 另改 C2 为 −1.5 并重算，再核对全部坐标。取改值前的四份 PDF，检查第一页恰有三个蓝点、两个橙点。显式指定空值为间断，防止补出 (0,0)。
4. 浏览器检查幻灯片预览、缩略图、工作表改值前后和保存重开后的图像。对照程序从两种浏览器的图片及服务端 PDF 读取五个点的颜色和中心，用第一组的两个端点标定比例，要求各点与预期的横纵偏差均小于两个采样像素。反例把重开图片换成改值前的图片。

以上只验证线性数值轴及圆点样本。平滑线段目前在编辑器和打印中近似为直线，非数字 Y 值仍可能按零绘制。Excel 和 PowerPoint 的实机验证另计。

### PDF 混合扫描与编辑

用 Chromium 和 Firefox 分别上传两份样本，从 PDF 查看器转换到 Writer。核对转换警告、原始字节、ETag 和实际提供服务的 `pdf-ocr.js` 摘要。将浏览器提交的文字逐页与持久化的 Writer 段落、分页符及[独立读者](../../crates/export/tests/mixed_pdf.py)的预期比较。

- [五页样本](../../crates/export/tests/fixtures/mixed-chinese.pdf)的第 1、3、5 页是可选择的英文和带前导零的编号，第 2、4 页各是一幅两行中文扫描图。检查原生页文字和四个分页符。扫描页按原顺序逐行去除分隔空白，计算替换、删除和插入的最小次数。字符错误率是总编辑距离除以 39。曾经两种浏览器都将“图书馆”读作“图书坨”。现在固定样本要求 39 个字全部正确。
- [同页混排样本](../../crates/export/tests/fixtures/layered-chinese.pdf)的两页都有文字层，内容流按页脚、页眉的逆序写入。第一页扫描图有两处相同的 Repeated 123，只有第一处叠加了不可见的可搜索文字。两处必须各出现一次，中间保留一行中文。第二页旋转 90 度，只在局部包含扫描图，要求中文正文仍在页眉和页脚之间。PyMuPDF 核对不可见文字的类型、原件图像范围、旋转角度及页面数。

本地 OCR 在原生文字和图像共存时遮住已可搜索的字形，按显示位置合并识别行。对重叠片段或置信度低于 70 的行，裁出局部做单行识别。每页最多复识八次。普通低置信度行仅在复识结果的置信度提高时替换。相同文字出现在不同位置时分别保留。固定样本只验证这两种版式，不覆盖任意多栏、竖排和手写扫描件。

运行 `node --test crates/frontend/tests/pdf-ocr.test.mjs` 检查分区、取消和识别上限。用 `-Grep 'PDF workflows'` 检查浏览器完整流程。重建两份样本时执行 `python crates/export/tests/mixed_pdf.py <syntra-cjk.ttf 的路径>`，人工检查图像和文字层后再更新固定文件。

在 Chromium 中给第二页加中文文字，顺时针旋转 90 度并移到第一页，保存重开后再加文字。[PyMuPDF 检查](../../e2e/tests/verify_pdf_exports.py)比较两页原文字框和方向，将点击坐标换算到 PDF 点，复核两次添加文字的基线起点，允许 1.5 点误差。两处文字写入页内容流。另核对图像像素摘要、位置及旋转后四角颜色。用过期 ETag 提交旧字节应返回 409，当前 ETag 和已保存的字节都保持不变。核对恢复版本 0、密码阅读和只读限制。

### PDF 页序与撤销

用 `./scripts/test-e2e.ps1 -Grep 'PDF history|PDF preview, Chinese' -Workers 2` 检查页面编辑。用 `-RepeatEach 4` 复测时另存报告。首次运行的附件才用于 Office 汇总。

|场景|检查点|
|---|---|
|换页和历史回放|将第二页旋转 90 度，前移，删除。反复撤销和重做，每步核对页数、缩略图数量和文字。保存两页的版本后重做再撤销，检查保存按钮、原件、重新开档后的页序。整个编辑过程只启动一个 Rust/WASM PDF 工作线程。|
|解析失败|撤销删除后，故意让下一次旋转生成无法读取的字节。原页和重做记录必须保留。重新执行一次成功的旋转后，重做分支应清空。|
|绘制失败|在撤销时让预览画布报错。已解析的两页内容、重做按钮和保存状态必须一致，下载件逐字节等于原件。重做后重新绘制一页，清除错误提示。|

[浏览器输入核对](browser_inputs.py)按实际上传的摘要关联 `source.pdf`。用 PyMuPDF 读取 Chromium 和 Firefox 的 `restored.pdf`、`branch.pdf` 和 `download.pdf`。独立旋转原件，逐页核对文字、角度、尺寸和栅格摘要。每份输出分别删页、换序、改旋转角和添加色块。两份下载件还修改元数据，要求 26 个反例分别触发预期断言。

Windows 并行编译期间，Firefox 的一轮从发出读取请求到发出保存请求相隔 1.330 秒，期间执行了换页、删除和多次撤销重做。保存请求返回 HTTP 200 用了 32.822 秒，其中响应首字节前等待 32.822 秒。历史测试分别检查 PUT 请求和界面确认。保存响应上限为 60 秒，响应后的提示和撤销后的页数分别限时 5 秒。复测时按同一条请求核对服务端各阶段和浏览器时间，不用重试结果覆盖慢请求。

### PDF 保存分段计时

扩展脚注拼写后与 Firefox 启动回归并行，第一次运行的 16 项 PDF 测试通过，两项脚注测试遇到上文的[波斯语提取顺序问题](#docx-脚注和尾注)。修正检查器后重跑 18 项通过。21 次保存和恢复请求有 10 次成功、11 次预期拒绝，服务端最长 62.688 毫秒，客户端最长 131.984 毫秒，写队列最长等待 113 微秒。46 个打印请求对应 92 条进程记录，62 次发布成功退出码，30 次直接观察到成功退出。回执后最长等待 655 毫秒，92 个工作目录全部首次清理成功。本轮没有系统采样，无法据此解释此前的长等待。

与 Calc 交互基准同机并行的一轮发布构建中，两个工作线程执行 `PDF workflows|Writer inline notes stay attached` 共 18 项，首轮全部通过。21 个保存和恢复请求均按 ID 对上，含 10 个成功请求和 11 个预期拒绝。最慢的服务端请求耗时 67.525 毫秒。写队列最长等待 4 微秒。本次未复现此前的秒级延迟。

用 `./scripts/test-e2e.ps1 -PdfSaveTrace -Grep 'PDF workflows' -Workers 2` 验证本地存储。并行编译期间另跑 `-Grep 'PDF history|PDF preview, Chinese' -Workers 2 -RepeatEach 5`，保留每次请求。需要 Chrome 的项目按正常运行方式传入 `-PdfBrowser`。脚本输出实例目录，成功后在其中生成按客户端耗时降序排列的 `pdf-save.json`。在实例目录外可用以下命令重算。

```powershell
python -B scripts/inspect-pdf-save.py "$instance/server.stdout.log" --report "$instance/playwright/first-run.json"
python -B scripts/test_pdf_save.py
```

权限与版本测试先用同一个 ETag 并发保存两次，再恢复版本 0。拒绝负数、尚不存在的版本和过期 ETag，确认文件未变。接着用恢复后的 ETag 让旋转 180 度的新编辑与恢复旋转 90 度的版本 1 并发提交。两轮并发均须一次 200、一次 409。重读当前文件与版本 0 至 3，逐一比对字节、版本号和 ETag，版本 4 须返回 404。五轮独立复测共核对 70 次请求，第二次竞争中保存成功 2 次、恢复成功 3 次。

按响应头 `x-request-id` 一一配对。浏览器记录发起请求到收到完整响应的时间，API 测试记录调用耗时。服务端从进入 HTTP 中间件开始使用单调时钟。各时钟只比较时长。失败的请求列出停止阶段，缺失、重复、顺序错误及客户端与服务端成败不符均使检查失败。若浏览器未收到响应，可去掉 `--report` 单查服务端。若服务端未完成，按报错给出的 ID 和最后阶段查看原日志。

|字段|范围|
|---|---|
|`phases_us`|访问和并发许可、前置条件、读取原件、核对当前版本、读取请求或历史文件、解析与计算摘要、配额、暂存、提交|
|`outside_phases_us`|HTTP 中间件总耗时减去上述各阶段，含处理函数外的认证与响应构造|
|`local_us`|暂存中的预留、准备数据、等待工作线程、检查目录、创建、写入、关闭、异步恢复和标记就绪|
|`db_us` 与 `transaction_us`|请求中的连接等待、SQL 和写队列，另列版本提交事务。这些计时已包含在请求内，不重复相加|

Windows 本机调试构建与 Rust 工作区并行编译时，五轮 35 次保存最慢为 329.022 毫秒。另一次 Chromium 和 Firefox 分实例并行，三次中文批注保存分别用时 2.876、5.410 和 9.543 秒，对应文件创建至关闭用时 1.205、4.207 和 7.907 秒。最慢一次服务端共用 9.382 秒，其中暂存 8.106 秒，提交 0.602 秒。该轮还未拆分创建、写入和关闭。调用耗时含线程未得到调度的时间，不能据此认定为磁盘耗时，也无法倒推上次 Firefox 的 32.822 秒。

拆分后，在 Windows 工作区集中链接测试程序时，分别用独立实例、一个 worker、五轮重复执行 Firefox 的 `PDF history` 和 Chromium 的 `PDF preview, Chinese`。20 项测试全部通过，共核对 25 次保存。下表每行对应一次请求，按服务端计时，单位为毫秒。

|场景|HTTP 总计|预留记录|创建文件|写入内容|关闭文件|标记就绪|
|---|---:|---:|---:|---:|---:|---:|
|Firefox 撤销后保存|14,370.480|11,511.135|0.201|95.762|0.138|2,104.829|
|Chromium 批注保存|18,470.476|14,312.971|0.073|2,108.687|0.180|188.756|
|Chromium 另一次批注保存|17,433.917|0.927|11,914.086|4,507.282|0.107|90.184|
|Firefox 解析失败后新建编辑分支|5,833.855|97.133|0.075|3,409.289|0.046|93.653|

前两次预留在不同数据库中重叠，写队列等待分别是 7、12 微秒。两份同时间段的 SQLite 日志均采到 `blob_reservation` 处在 `write_commit_wait`，事务开始等待仅 34、59 微秒。该采样没有请求 ID，不能据单个采样确定整个提交等待时长。后两次请求分别在创建、写入阶段耗时最长。后续同时采集文件 I/O 与线程调度，按进程和时间窗核对预留事务提交及文件创建、写入期间的系统事件。

### PDF 打印字体与冷启动对照

[字体构建](../../crates/frontend/build-pdf-assets.mjs)用固定版本的 HarfBuzz 从已有的静态字体生成 `syntra-compact.ttf`，并校验两份字体的 SHA-256。生成的打印 HTML 在正文和页眉页脚 CSS 中都直接保留非 ASCII 字符。[服务端](../../crates/server/src/services/pdf_renderer.rs)在嵌入字体前检查整份 HTML。没有 U+3000 及以上字符时使用 234,764 字节的紧凑字体。超出范围或缺少紧凑字体时照常使用 10,539,216 字节的完整字体。两份字体都保留隐藏的“文”字，以便 Chrome 在只有页眉需要中文时仍加载字体。每次选用紧凑字体，写入的 Base64 减少 13,739,268 字节。原有 CSP、写出确认、退出码和总时限不变。

在 Windows 上重建两次的子集摘要相同。用 fontTools 对照完整字体的 cmap、hmtx 和分解后的轮廓，1,145 个保留字符的映射范围、轮廓与水平度量均相符。使用发布版网页资产和真实 Chrome 再做以下对照。输出目录需为新目录。

```powershell
$target = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory
$env:SYNTRA_STATIC_DIR = Join-Path $target 'syntra-web-release'
$env:SYNTRA_PRINT_FONT_OUTPUT = Join-Path $target ("print-fonts-" + [guid]::NewGuid())
cargo test --locked --workspace --features syntra-frontend/ssr --lib services::pdf_renderer::tests::compare_print_fonts -- --ignored --exact
python -B tests/office/print_fonts.py $env:SYNTRA_PRINT_FONT_OUTPUT
Remove-Item Env:SYNTRA_PRINT_FONT_OUTPUT
```

[打印对照](../../crates/server/src/services/pdf_renderer/tests.rs)交替选择先打印原件或对照件。仅在对照件末尾加入带汉字的 HTML 注释，强制走完整字体路径。打印前核对工作目录中的 HTML 长度。[独立检查](print_fonts.py)核对输出摘要、页数、文字、逐字位置和 144 DPI 的整页像素，另要求检出裁切、不可见文字和绘图变化。CI 在测试作业和下载归档后各执行一次检查。

实测脚注、分栏、图片、浮图和混排符号走紧凑路径，中文页眉和中文正文走完整路径。7 组共 25 页逐页相符。5 组紧凑样本合计少写入 68,696,340 字节，单次打印中位数从 694.160 降至 507.657 毫秒。双浏览器发布回归 18 项通过，共 102 次打印，全部收到写出确认，无重印。

### PDF 冷启动

集中链接期间，窄行样本 `note-narrow-restart` 首次试印在第 8 次测量耗尽 35 秒。第 7 次在 2423 毫秒确认写出，5467 毫秒请求终止，替代进程在 3855 毫秒退出。第 8 次只剩 9036 毫秒，2921 毫秒确认写出，110 次查询仍处于活动状态。停止请求在 9041 毫秒发出，20483 毫秒确认退出。更早一次成功测量在 1962 毫秒已发布退出码 0，句柄到 33800 毫秒才发出信号。按进程与许可编号关联日志，避免将提前返回后的回收时间叠加到请求耗时。随后复测同一窄行样本及[五组完整输入](#注释浮图的页面定位)均在时限内完成，仍需复现链接高峰下的进程退出延迟。

一次 Windows 发布版回归中，`Writer inline note` 用例 21 项通过、3 项失败。按 Playwright 网络记录中的请求 ID 关联 `writer_layout` 日志，三次 `note-preview` 都在 35 秒后返回 HTTP 400。以下是复用稳定图框前的结果。

|用例|浏览器|响应耗时|超时位置|
|---|---|---|---|
|编辑后重开注释域|Firefox|35.046 秒|一次重印在 4447 毫秒收到写出确认，19834 毫秒退出。最后一个进程只剩 1652 毫秒，未写出 PDF。|
|`note-exclusion` 预览|Firefox|35.015 秒|前 22 次测量完成，第 23 次只剩 561 毫秒，未写出 PDF。|
|`note-exclusion` 预览|Chromium|35.016 秒|含重试共启动 24 次。最后一次在 1107 毫秒收到写出确认，1792 毫秒请求终止，2266 毫秒确认退出。|

首次复用稳定图框时，独立运行的 24 项用例全部通过。并行编译期间单跑打印探针仍有一次重试，最后一次启动只剩 680 毫秒，未能写出 PDF。

随后复用续注后的换页位置，并省去编号不受落页影响时的重复测量。用两名并发工作线程和相同的 35 秒服务端时限复测，Chromium 与 Firefox 共 24 项通过，无跳过或用例重试。按两种浏览器的原件和重开件分别统计，`note-exclusion` 四次预览各需 16 次测量，四次导出各需 18 次打印，均无进程重试。下载件和预览的 48 个反例都被拒绝。各轮机器负载不同，仍需在编译高峰复测。

加入 `note-restart` 后，发布构建用两个工作线程运行 `Writer inline note`，Chromium 和 Firefox 共 26 项通过，没有跳过或用例重试。两种浏览器的原件与重开件共四次预览，每次测量 18 次，四次导出分别成功打印 22 次。一次导出触发了进程重试。同轮另有一个预览进程重试，两次均在请求时限内完成。`note-exclusion` 仍为 16 次和 18 次。实际下载件与预览的 64 个反例都被拒绝，包括把第三页的 PAGE 结果改成 1 和删掉一个 IV。五组原件和重开件及浏览器编辑后下载的六份页面定位样本共 16 份，均通过 Open XML SDK 的 Office 2016、2019、2021 和 Microsoft 365 检查。

重跑整组分页对照时，需要保留首次失败和每次复测的 `syntra.log`。一次复测在列表制表位的 `grid-32` 重开件上耗尽预算。原打印和重印都收到写出确认，重印随后 563 次查询仍处于活动状态，30,638 毫秒时终止，57,912 毫秒时回收。仅凭文件尾标记或写出确认不能算成功。

若只有渲染日志，使用 `python -B scripts/inspect-pdf-exit.py <目录> --print-probes --log-only` 分开核对输出确认、退出状态、终止请求与进程回收。输出标为 `unobserved`，不能据此推断操作系统等待原因。有同步进程采样时去掉 `--log-only`。

对完整的分节打印日志运行 `python -B scripts/inspect-pdf-exit.py <目录> --print-probes --permits`。按序号回放名额的取得、转交和释放，拒绝缺失的事件。用 `--print-probes --log-only` 按样本和阶段核对同一名额的 `workspace_cleanup_ms`。22 组连续分节样本的一轮记录有 184 次进程启动，涉及 44 份原件和另存件，10 次触发重印，无名额等待超时。150 次目录清理中最长为 1,974 毫秒。

Windows 并行负载下，奇偶页测试的首轮 `body` 重开件在第 1,353 毫秒确认末次输出，第 1,816 毫秒请求终止，等待回收阻塞 86,280 毫秒。单独复测时换成 `body-short` 原件，末次输出在第 1,598 毫秒确认，第 2,961 毫秒终止，等待回收阻塞 75,864 毫秒。同一用例中更早发起的重印在第 27,257 毫秒已发布退出码 0，等到第 103,168 毫秒才回收。两次均缺少同步进程采样。上述时间从对应浏览器启动计算，剩余预算随同一文档前面的打印次数变化。

注释浮图的发布构建与分页测试并行时，`folio-locations-edited` 首印在 794 毫秒收到写出确认，3,809 毫秒请求终止。终止调用只用 1 毫秒，后台回收在 36,470 毫秒结束。重印可用时间只剩 3,660 毫秒，在 1,066 毫秒收到写出确认，终止前连续 49 次读到 259。两次都没有按时取得成功退出状态。编译结束后用原时限重跑，分页测试在 220.29 秒完成。

Windows 下并行运行 183 项浏览器工作流和独立分页检查，分别收到 163 和 160 次写出确认。确认到退出耗时的中位数均为 50 毫秒，p95 分别为 304、203 毫秒，最大值为 767、1,070 毫秒。最慢的浏览器请求在 15,322 毫秒时首次观察到输出，15,335 毫秒收到写出确认，15,535 毫秒退出。这次延迟主要出现在写出前，未复现下述退出长尾。

构建发布版网页资产，在仓库根目录运行以下命令。`SYNTRA_PDF_BROWSER` 可指向指定的 Chrome 可执行文件。

```powershell
$target = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory
$env:SYNTRA_STATIC_DIR = Join-Path $target 'syntra-web-release'
cargo test --locked -p syntra-server --lib services::pdf_renderer -- --include-ignored --nocapture
```

`prepare_ms` 记录准备输入的时间。`capacity_ms` 单列启动前等待浏览器名额的时间。`spawn_ms`、`first_output_ms` 和 `exit_ms` 均从调用浏览器启动命令开始计算，首次写出为每 50 毫秒轮询文件时首次发现非空数据的时刻。启用 `RUST_LOG=syntra_server::services::pdf_renderer=info` 可观察正常请求。改为 `debug` 同时记录名额事件，`test-e2e.ps1` 指定打印浏览器时已开启。服务端从进入 PDF 转换开始计时，等待工作线程、读取关联图片、等待浏览器名额、分页测量、最终打印、一次可能的重印及合并图层共用 35 秒。上传文件、排入后台任务队列后尚未开始转换的时间和客户端传输耗时不在此限。`timeout_ms` 是本轮启动浏览器时剩余的预算。按 `browser_pid` 匹配进程。超时时，`stop_ms`、`kill_return_ms`、`exit_ms` 分别记录调用终止、系统调用返回和等待进程结束的时刻。`kill_ok` 标识终止请求结果。`longest_poll_ms` 是相邻两次观测间隔的最大值。重印进程也记录仍在运行时观察到的写出确认，不能再触发重印。`test-e2e.ps1 -PdfBrowser` 自动在独立实例的 `server.stdout.log` 中保留正常和超时记录。CI 将这些计时行收进 `playwright-first-run` 的 `pdf-render.log`，便于按实例对照浏览器首轮记录。

[Chromium 的文件写出代码](https://chromium.googlesource.com/chromium/src.git/+/main/components/headless/command_handler/headless_command_handler.cc#267)在写出成功后向标准错误报告字节数和文件名。服务端要求该行与实际文件大小、完整路径一致，并检查 PDF 尾标记。这三个条件同时满足后开始观察退出状态。若浏览器再过 3 秒仍未退出，且剩余预算还有至少 3 秒，成功请求终止后，用同一份 HTML 和全新的浏览器配置、日志和输出路径重印。整份文档限一次。日志的 `receipt_ms` 和 `restart` 分别记录观察到写出确认的时间和是否重印。没有匹配确认时按原期限等待。非零退出、缺件、超时或重印失败都不会返回旧文件。

Windows 的[进程终止请求](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-terminateprocess)可在进程实际退出前返回。服务端在启动浏览器前预留运行名额，最多四个。等待者按文档剩余时限阻塞，释放名额时立即唤醒。终止请求已经返回但进程未退出时，仍持有原名额。

Windows 上，只有字节数、文件名、文件尾都匹配，系统已报告退出码 0，且后台任务可用时，才能将等待句柄发信号的工作转给独立回收池。回收池最多保留两个进程的资源。满载时后续成功进程暂用运行名额，回收池空出后按确认顺序转移仍在等待的进程。转移和归还在同一把锁内完成。`retired_ms` 记录即时转移，后续转移见 `promoted` 事件。运行名额都被占用时，已写完的进程继续等退出，避免终止原进程后又排在自己的回收任务之后。名额空出时再按剩余预算判断能否重印。两池合计最多保留六个进程的资源，运行名额上限仍为四个。进程及关联任务都结束后才清理临时目录。文档总时限、重印次数和 PDF 内容校验保持不变。

用 `published_waits_free_capacity_only_for_success_and_stay_bounded` 同时挂起四个回收任务，验证只有两次成功退出能让出名额，后续两次成功退出会继续占用原名额，第七次申请不会获准。`saturated_cleanup_bounds_admission_and_retains_workspaces` 检查满载超时、请求标识、无进程记录、名额恢复及目录生命周期。`pdf_deadline_includes_queue_and_never_abandons_worker_capacity` 检查超时后仍在执行的任务继续持有工作线程名额。

#### 并发导出的总时限

在同机链接工作区测试程序、运行两组 Writer 回归时，Chromium 和 Firefox 的 `Writer inline notes stay attached` 均在请求 PDF 期间用完 120 秒用例预算。该实例中两个浮图缩进编辑用例通过。服务端记录到 34 次正常退出和 1 次停止后重启。各阶段最大值分别为准备 10,009 毫秒、等待名额 9,582 毫秒、首批输出 7,118 毫秒，这些最大值来自不同调用，不能相加。

请求 `3945889c-de0f-4214-b89f-436360d7745d` 的首批输出在 1,435 毫秒出现，1,533 毫秒时收到写完回执。4,544 毫秒时请求停止，8,840 毫秒时退出。该调用发生在链接高峰，不能单凭这一调用解释两份完整用例的耗时。

链接结束后，按原超时、同一发布构建和两个 worker 复测，4 项均通过。Firefox 与 Chromium 的连续打印用例分别耗时 41.655 秒和 38.647 秒，58 次打印进程均正常退出。准备时间最长 32 毫秒，等候名额最长 1 毫秒，首批输出最长 3,248 毫秒。复测结果单独归档。

运行 `./scripts/test-e2e.ps1 -Release -SkipBuild -PdfStall`。发布验收使用发布版服务端。脚本在独立实例内编译[停滞进程](../../scripts/pdf-stall.rs)，只用于此项测试。前两个请求各自写出带文件尾和写出确认的无效文件，进程保持运行。两个请求都进入重印后，第三个请求排队，其浏览器在输出前停滞。检查三次 HTTP 400、每个请求的耗时在 34.9 至 37 秒内、五次启动分属三个请求、三个临时目录消失和后续 DOCX 导出。把五个进程号逐一对齐到启动标记，每个请求必须恰有一次成功清理，清理名额须属于该请求。时间窗口给 HTTP 传输和调度留出余量。验证器拒绝提前返回旧文件、排队后重新获得 35 秒，以及重印超过一次。正常 PDF 的内容由真实 Chrome 打印另测。

`pdf-deadlines.json` 附件保留各请求的偏移、响应时间、状态、错误和服务端生成的 `x-request-id`。按同一实例的 `pdf_export{request_id=…}` 关联重印和延迟回收日志。CI 的 `playwright-first-run` 保留首轮报告和对应的 `pdf-render.log`。命令行复核方法见下文 `--trace`。

用 [真实 Chrome 并发测试](../../crates/server/tests/pdf_capacity.rs) 单独验证打印池。HTTP 层只允许两个转换任务并行。此处 12 个线程直接调用生产渲染器，每个线程连续输出 8 个不同编号的文档。每次使用新目录，保留失败报告。示例在仓库根目录运行。

```powershell
$target = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory
$probe = Join-Path $target ("pdf-capacity-" + [guid]::NewGuid().ToString("N"))
$env:SYNTRA_OFFICE_OUTPUT = $probe
cargo test --locked -p syntra-server --test pdf_capacity -- --ignored *> "$probe.log"
python -B scripts/inspect-pdf-exit.py $probe --permits
python -B scripts/inspect-pdf-exit.py $probe --check-prints
```

如需 Windows 线程采样，测试创建 `capacity.pid` 后在另一终端用同一目录运行 `./scripts/watch-pdf-exit.ps1 -Instance $probe -Capacity -IntervalMs 150`。脚本核对 Cargo 日志、测试程序、启动时间和进程标识。`--permits` 按锁内记录的单调时钟和序号复原名额占用，包括未能启动浏览器的超时。日志在解锁后写出，排队起点在申请结束后才写入。必须等测试进程退出再核验。拒绝漏项、重放、超限、错误转移、跳过等待者和缺少释放事件。`queued_joint_full_ns` 只统计两个池同时满载且有请求排队的交集。每个窗口的编号是申请标识，`processes` 可查进程号。`--check-prints` 还要求实测到该交集、无超时或失败文件，96 份 PDF 均为未修复的单页文件且文字逐一匹配编号。仅有排队记录不算通过。

#### 相同并发文档的字体对照

使用同一个 Windows 测试程序和 Chrome，按上一步的 96 份单页文档命令执行，每次用新目录。紧凑组将 `SYNTRA_STATIC_DIR` 指向发布版网页目录。完整组在单独的临时目录下创建 `assets/pdf-vendor`，仅复制同一份 `syntra-cjk.ttf`，将 `SYNTRA_STATIC_DIR` 指向该临时目录。两组都不改 Chrome 参数。带采样时用 150 毫秒间隔，等观察器和打印进程都结束后，再用 `inspect-pdf-exit.py` 读取同目录记录。下表为一次执行记录，“写出”从启动进程算起，“确认后”从确认写出到观察到最终状态。后四列为各组 96 次的中位毫秒数。

|字体|系统采样|总耗时（秒）|准备|等待名额|写出|确认后|
|---|---|---:|---:|---:|---:|---:|
|完整|关|27.77|48|1891.5|833|75.5|
|紧凑|关|24.67|2|1695.5|630|100|
|紧凑|关|24.78|2|1892.5|634|125.5|
|完整|关|31.39|51|2253|899|101|
|完整|开|39.05|52.5|2821|970|202|
|紧凑|开|24.54|2|1733.5|679|101|

不采样时两轮紧凑组的合计时间比两轮完整组少 16.4%。另一次紧凑组在 Clippy 并行运行时开启采样，耗时 21.71 秒。七轮共 672 份 PDF 全部读回正确，均有写出确认，未发生超时、重印或插队，全部工作目录已回收。三轮采样覆盖 288 个 Chrome 进程。紧凑组的输入准备耗时较短，确认后的等待没有稳定下降。未固定后台磁盘负载，以上数据不能解释 Windows 退出延迟的起因。

正常退出的进程与 Windows 已发布成功退出码的进程共用两个回收名额。若名额已满，仍占用四个运行名额之一，按确认成功的顺序递补。失败、终止和状态 259 均不能转入回收池。只有进程成功后才读取并校验 PDF，读取结束后交给后台等待进程句柄和清理目录。没有 Tokio 运行时时就地清理。重印与首印共享输入，最后一个持有者删除工作目录，删除完成前保留名额。

Windows 对共享冲突、锁冲突和目录暂时非空分别识别错误码 32、33、145。最多追加六次删除尝试，退避从 20 毫秒倍增至 640 毫秒，累计等待上限 1.26 秒，文件系统调用本身另计。用独占删除权限的真实文件句柄验证前两次重试仍被拒绝，第三次重试前释放句柄。另用阻塞线程保留六个待清理目录，确认第七个申请按时超时。终止后重印的 Chrome 实测中，五页网格和单页脚注分别启动两次和三次，各重印一次。

`--permits` 以 `slot_id` 关联 `workspace_cleanup_ms`、`workspace_retries` 和 `failed_cleanup`。缺少记录时不能视为耗时为零。`--check-prints` 要求每个编号都有成功退出的记录，且首印与重印合计恰好成功清理一次，拒绝未清理、重复清理和清理失败。

|Windows 并发测试|成功打印和清理|系统采样匹配|两个池同时满载且有请求排队|最长排队|最长清理|递补次数|
|---|---|---|---|---|---|---|
|首轮|96|64|8.039 秒|3.559 秒|1.926 秒|7|
|复测|96|92|6.655 秒|3.729 秒|1.840 秒|11|

两轮均无插队、超时、重印或文件锁重试。首轮和复测分别有 40、48 次在句柄已发信号时收到成功退出状态，其余先读到退出码 0。表中名额数据来自完整的服务日志。系统采样只覆盖匹配到的进程。

同一版本的 Windows 调试和发布构建各跑一组 HTTP 失效对照。Playwright 跟踪中的三次超时分别为 35.003 至 35.005 秒和 35.002 至 35.004 秒。每组五个进程均未转入回收池，三个目录全部清理。另复测 27 组不等宽栏原件和另存件，168 次打印全部成功且目录清理记录完整，165 个进程匹配系统采样。最长一次从写出确认到退出状态为 855 毫秒，最长目录清理为 1,341 毫秒。54 份 PDF 共 106 页，尺寸、文本和像素与改动前一致。

同版服务端另用 `-Grep 'all four editors export real PDFs|Writer body page counts inside nested tables|Writer inline note'` 回归。29 项浏览器流程均在首轮通过，其中一段时间与工作区测试重叠。按日志核对 640 次打印和 640 次目录清理，均未重印或清理失败。确认写出后最长 1.982 秒才观察到退出状态，单个目录清理最长 6.112 秒。两个回收名额均有同时占用的记录。

在 Windows 同时运行 114 项 Writer 浏览器回归和独立分页测试时，`note-grid-edited` 在 35 秒内未完成。用 `inspect-pdf-exit.py --pagination --log-only` 复查，首次停滞进程在启动后 2.596 秒确认写出，5.615 秒收到停止请求，19.612 秒回收。重印进程在启动后 2.284 秒确认写出，14.062 秒首次观察到退出状态。后台回收与重印重叠。最后一次打印只剩 457 毫秒，尚未生成文件。按原时限单独复测，258 次启动均正常退出，63 份 PDF 和 174 个负对照通过。尚需在同一并发负载下对齐进程、线程和 I/O 记录。

同轮两款浏览器的注释工作流都触及 120 秒单项时限。Firefox 已持有 15 个成功的 PDF 响应，最后一个请求在用例结束时取消。现在用 `-Grep 'Writer inline note'` 分别验证编号和图片、嵌套表格、域编辑。三组输入与下载分别绑定到 `browser-citations.json`、`browser-note-tables.json`、`browser-note-fields.json`，单项时限不变。两款浏览器定向复测共 6 项通过，各用时 14.7 至 42.5 秒。随后单独复测 Writer，118 项均在首轮通过，共 8.6 分钟。校验了 140 份 DOCX 下载件和 2 份换主题输入，55 个注释反例均被拒绝。跨轮次生成的待审文件中，修订人和时间可能变化。回读时须使用本轮文件并核对完整摘要。

一次 Windows 发布版分栏与表格回归使用两个工作线程，首轮 44 项通过 43 项。Firefox 在嵌套表格原件导出时收到 HTTP 400，耗时 35.005 秒。用 Playwright 请求 ID 对齐服务日志，三次启动等待打印名额分别为 0、0、3 毫秒。第一次写出后约 3 秒请求重印。重印在 1.385 秒确认写出，15.958 秒才读到成功退出码。下一轮排版只剩 14.253 秒，2.250 秒确认写出后 229 次查询仍为活动状态，最终用尽预算。全程没有退出码查询错误。

同一发布构建、相同 35 秒时限下，仅复测 `Writer body page counts inside nested tables`。单工作线程两项都通过，Firefox 两次导出各重印一次。双工作线程两项也通过，四份 PDF 共启动 12 个打印进程，无重印。没有同步采集系统调度信息，无法从这两轮判定首次延迟的原因。

在一次 72 项 Writer 回归中，嵌套表格和奇偶分页在两种浏览器中均触发 35 秒总时限，浮图定位在 Chromium 中超时。改动后用 `./scripts/test-e2e.ps1 -Grep 'Writer body page counts inside nested tables|Writer body page counts follow parity|Writer anchors retain physical page placement|Writer columns place'` 复测，五个导出均通过。该轮另有两个 Firefox 样本在载入文档时超过断言时限。用 `python -B scripts/inspect-pdf-exit.py <实例目录> --permits` 回放，42 次目录清理最长 4,220 毫秒，运行和回收名额峰值分别为 4、2。模拟浏览器退出卡住的表格和注释测试在并行运行时超时，单独重跑用时 8.78 秒。将样本加载与排版检查分开等待后，单独复测上述浏览器用例，16 项全部通过，41 条后台清理记录的最大值为 1,318 毫秒。各轮负载不同，仍需在相同负载下测量浏览器退出、文档组装及目录清理。

Windows 的首批并发测试与编译负载重叠。下面三轮均使用同一 Chrome 和 35 秒总时限，失败轮次保留。后台负载随时间变化，不能从成功数推算改动的性能增益。

|打印池实现|返回并核对编号的 PDF|等待名额超时|其他超时|请求重印 / 实际启动重印|同时满载且有排队|
|---|---:|---:|---:|---:|---:|
|首次采集|1|88|7|10 / 1|0 秒|
|相同构建复测|28|63|5|25 / 9|17.241 秒|
|满载时暂缓重印|57|33|6|0 / 0|63.395 秒|

重印请求也需要取得名额。前两轮分别有 9 次和 16 次重印在等待名额时超时。第一轮 Print053 的终止请求返回后仍等待约 98.895 秒，其中约 49.455 秒在系统退出时间之后。最后这段有 182 次可用采样，85 次读到线程有 I/O 待处理。有连续 9.259 秒未读到待处理的 I/O，同一就绪线程的周期数未增加。第三轮 Print041 的写出确认和公布退出码 0 相隔 23.105 秒，期间 416 次查询为 259。它在转入回收池后仍等到启动后 62.047 秒才结束。采样不含内核调度事件，不能区分设备、过滤驱动或调度延迟。

第三轮同时发现回收池满时确认成功的进程错过后续空位。按启动到公布退出码的耗时估算，申请编号 47 已经成功，约 10.5 秒内有 10 个请求排队，运行池全满且回收池有空位。现用同一把锁维护确认队列，按 `standby`、`released`、`promoted` 事件核对先后顺序。释放前已结束的等待者直接移除，终止请求和非零退出码不能进入该队列。

引入自动转移后的首轮 96 份都成功，但 85 个排队请求中有 44 个被后来者抢先，单个请求最多被超过 24 次。现在按申请顺序取得运行名额。即使清理刚结束且队首还没被唤醒，新请求也排在队尾。每个申请独立计时，过期的队首和队中请求都会移除。`--check-prints` 拒绝插队。用 `--permits` 可以查看失败轮次的事件和插队次数。

|同一有序队列构建|正确返回的 PDF|等名额超时|写完后超时|自动转移|同时满载且有排队|插队|
|---|---:|---:|---:|---:|---:|---:|
|Windows 进程采样首轮|87|6|3|10|11.857 秒|0|
|Windows 进程采样次轮|94|0|2|11|7.073 秒|0|
|仅记录锁内事件与浏览器日志|96|0|0|13|21.969 秒|0|

前两轮分别匹配了全部 90 和 97 次进程启动。首轮 Print011 在 1.983 秒确认写出，之后连续 652 次读到状态 259，34.894 秒请求终止。次轮 Print085 取得名额前等了 13.707 秒，原进程在启动后 4.754 秒终止并触发一次重印。替代进程只剩 16.475 秒，两个进程最终在约 0.15 秒内先后回收。Print090 也未按时退出。第三轮 96 份逐一核对成功，64 次转移中 13 次由等待队列补位。运行与回收名额同时用尽约 22.501 秒，最长等名额时间 21.031 秒，无重印。三轮均使用同一测试构建调用生产渲染器，额外系统采样与其他编译负载未独立控制。

分池后的 Windows 发布版实测三个请求分别耗时 35.006、35.007 和 35.006 秒，五次启动的目录清理与后续 DOCX 导出均通过。

此前 Windows 发布构建实测三个请求分别耗时 35.008、35.011 和 35.007 秒。第三个请求启动浏览器时距请求开始约 31.109 秒，剩余 3.894 秒。前两个请求的重印分别剩余 31.908 和 31.907 秒。按响应标识复查跟踪文件，各请求分别只关联 2、2、1 次启动。五次启动推算出的截止时刻都在各自请求开始后的 35.003 至 35.006 秒之间。

真实 Chrome 分页另测 46 份 PDF 和 117 个反例。148 次启动全部匹配到进程采样，146 次退出码为零，`header` 和 `ledger` 各终止重印一次，未发生同步等待未退出进程的情况。`ledger` 首次终止返回后 3 毫秒进入后台等待，等待 22.929 秒，其中 13.813 秒在系统退出时间前，4 毫秒为不确定区间，9.112 秒在系统退出时间后。重印在确认写出后又过 20.771 秒才观察到正常退出，期间 392 次查询均为 259。此次并发上限实测为三个进程，四个名额全部占用的情形由受控测试覆盖。

新增表格和自动折行样本后，与发布编译、分页和 Office 验证同时运行的旧版打印服务首轮记录为 Chromium 74/83、Firefox 58/66。失败包括打印请求超时、HTTP 400、页面定位超时和用例总超时。单独运行地区测试时也曾在后台页面等待异步脚本就绪超时，现直接等待公共模块加载。两组首轮记录与后续独立复测分开保留。

增加 IF 引用样本的 Windows 复测中，分页与编译同时运行。首轮 `manual` 在 34,924 毫秒的限时内没有写出 PDF。终止调用在 34,947 毫秒返回，后台等待从 34,970 持续到 90,798 毫秒。第二轮 `header-edited` 的首次打印和重印各写出 141,957 字节，两次退出码均为 1。重印在 3,377 毫秒确认写完，此后连续 446 次轮询返回 259。独立采样器在 25.022 秒内的 92 次采样均读到 259，并且同一个就绪线程的周期数未变。终止返回后 13 毫秒进入后台等待，等待 14.895 秒，系统退出时间之后的等待至少 11.956 秒。两次尝试均未按时取得成功退出码，检查器拒绝将已有文件计为成功。上述观测尚不足以确定调度延迟的原因。第三轮完整生成 48 份 PDF，128 个反例均被拒绝。采样器匹配了 152 次打印启动，退出码全部为零。增加表格区域与书签位置用例后，50 份 PDF、141 个反例均通过。154 次打印启动均有对应采样，退出码全部为零。

使用提前读取退出码的发布构建复测，Chromium 83 项和 Firefox 66 项全部通过。116 次打印进程均按启动时间匹配，3 次触发重印，51 次从未发信号的句柄读到零，最终退出码均为零。最长一次在 3,585 毫秒确认写出、4,718 毫秒读到零、25,731 毫秒回收，最后 21,013 毫秒未计入请求等待。复测已错开本项目发布编译和独立分页打印，不能用两轮的通过率差异衡量改动效果。独立分页复测耗时 107.42 秒，共 109 次打印，70 次提前读到零，最长后台回收 20 毫秒，无重印。

在 Windows 上，确认写出且进程句柄尚未发信号时，服务端用子进程自身的句柄查询 [GetExitCodeProcess](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-getexitcodeprocess)。查询失败或返回 259（STILL_ACTIVE）时继续轮询。有后台名额且已读到最终退出码时，`published_ms` 记录本次决定的时刻，`published_code` 记录退出码。非零直接拒收，零仍需在原期限内读完并验证 PDF。后台等待句柄发信号，再核对退出码。分析脚本将这段等待单列为 `reap_ms`，按 `after_publication` 汇总期间的进程活动。`after_receipt_ms` 只算到决定返回、请求终止或同步退出为止。

一次分页重印在确认写出后出现了 23 次句柄未发信号但状态码已为零的采样，最终退出码也是零。其间同一线程连续 89 次处于就绪状态，未挂起 I/O 且 CPU 周期不变，持续 28.361 秒。加入退出码查询后，另一次重印在 806 毫秒确认写出、24,086 毫秒读到零。该次分页回归仍失败。后续一次打印的剩余预算仅有 6,917 毫秒，收到确认后直到超时的 20 次采样均为 259，终止调用返回后同步等待了 47,542 毫秒。保留两次首轮失败，不能根据文件已写出认定渲染成功。

`writer_reprints_tables_and_notes_when_browser_shutdown_stalls` 并发处理 `writer-grid.docx` 和 `writer-citations.docx`。第一次打印用真实 Chrome，外层测试进程在 Chrome 成功退出后继续等待，模拟已写完文件但进程迟迟不退出。检查各自只多启动一次，独立读取 PDF 确认正文、分页和脚注。另用合成子进程检查替代进程没有输出、两次卡住、明确失败、伪造写出确认、已有尾标记但无写出确认等情况。

早期 Windows 并行测试中，Firefox 触发的浮图和行内图打印分别耗时 48816 和 49640 毫秒，均返回 HTTP 400。旧日志未区分终止与退出，也没有写出确认。`deadline_rejects_stalled_browser_before_and_after_output` 同时模拟无文件、未写完及已有 PDF 尾标记三种情况，均拒收。

后续 Windows 并行测试中，两个 Firefox 工作流的首轮网络跟踪均记录 HTTP 400 和 `after PDF trailer while waiting for browser exit`。同一服务实例的 Chrome 日志如下，时间单位为毫秒。

|用例|首次非空输出|停止后字节|最长轮询间隔|本次剩余预算|发出终止|确认退出|
|---|---:|---:|---:|---:|---:|---:|
|Writer table grid|925|45661|72|34957|34958|35042|
|Writer inline notes|1339|45624|82|15212|15219|16227|

脚注打印经过多轮布局，共用一个 35 秒期限。两次轮询分别在剩余期限后 1 和 7 毫秒请求终止。终止后又等了 84 和 1008 毫秒。停止时有文件尾，只能确定等待进程退出时超时，不能确定写完文件的时刻或 Chrome 为何未退出。

长脚注原件也曾在同一阶段超时，未记录写出确认。分页测试现用 `--show-output` 把进程计时写入 `pagination.log`。并行编译时，`continued` 在 1282 毫秒确认写出，4327 毫秒请求终止，7700 毫秒完成回收。重印耗时 1038 毫秒，PDF 通过逐页校验。

同步分页测试曾在 `stress` 的第 1094 毫秒确认写出，第 4123 毫秒请求终止并返回，第 52157 毫秒才完成回收。另一次临界页表格测试中，第一次写出后 3013 毫秒请求终止，重印从写出确认到正常退出又等 27279 毫秒，下一轮布局只剩 308 毫秒。这两次都未返回 PDF。分页测试现与服务端一样在 Tokio 运行时内调用打印，并在测试退出时等待后台任务。实测一次第 1056 毫秒确认写出，第 4103 毫秒请求终止，返回后 6441 毫秒完成后台回收，同一批分页断言通过。每份文档仍只允许重印一次，所有轮次共用 35 秒。

在 Windows 用 `test-e2e.ps1 -PdfBrowser` 启动测试后，将首行显示的独立实例目录赋给 `$instance`，在另一 PowerShell 7.2+ 进程中运行以下命令。每个实例只采集一次，不修改 Chrome 启动参数。

```powershell
./scripts/watch-pdf-exit.ps1 -Instance $instance
python -B scripts/inspect-pdf-exit.py $instance
python -B scripts/inspect-pdf-exit.py $instance --pool
```

`--pool` 读取同一实例的整份服务端日志，按时间合并并发请求。`launches` 只统计已启动并记录完毕的进程，`timeouts` 单列未取得名额的超时。`queue_ms` 是有请求排队的总时长，多请求同时排队只计一次。`peak_queued`、`peak_active` 和 `peak_retired` 分别是排队、占用运行名额、占用独立回收名额的峰值。`transfers` 统计成功转移的次数，`max_retired_ms` 给出转移后到进程回收的最长时间。旧日志没有转移或未启动就超时的事件，计数为零只表示没有对应记录。回放分池前的两次失败回归，整轮有排队且四个名额同时在回收的时间分别约为 12.452 和 69.941 秒。

浏览器报告中的 PDF 导出或带页码域的 HTML 导出返回 HTTP 400 时，用同一实例的服务日志和失败用例的 Playwright 跟踪文件复查。

```powershell
python -B scripts/inspect-pdf-exit.py $instance --trace $traceZip
```

输出的 `format` 区分 `pdf`、`html` 和 `note-preview`。HTML 导出与注释预览共用 `writer_layout`，文档超时使用请求格式名，单次排版超时可能来自内部 PDF 打印。按响应中的完整请求 ID 关联各次打印，再按 `slot_id` 关联延后到达的目录清理记录。只有最后持有目录的任务记录 `workspace_cleanup_ms`。缺失与零毫秒分开处理。

46 项分栏与表格发布版回归全部通过，无用例重试。按原始日志核对 54 个请求的 108 次进程启动。原分析脚本在 84 次 `writer_layout` 记录中将 48 个请求标识截成了数字前缀，漏记了其余 36 个。限定数值字段的解析范围后，108 次启动均匹配原始标识，计时字段不变。Windows 线程采样在测试开始后约 29 秒启动，89 次与进程记录匹配，17 次未观察到，2 次时钟不符。该轮没有名额等待超时，也没有重印。回放此前三份注释预览超时跟踪，分别匹配到 5、23、24 次进程启动。另有三份 HTML 响应是转换工作线程失败，未计为超时。

在 Windows 并行编译和浏览器回归时，两次导出达到 35 秒时限。下表列出写出确认后等待退出状态的墙钟时间和各次打印的耗时。以下两次都没有同步线程采样。

|场景|等待退出状态合计|每次打印读到状态 259 的次数|后台回收毫秒数|目录清理毫秒数|
|---|---:|---|---|---|
|Firefox 脚注编辑后导出 PDF|30.281 秒|61、226、315|64288、77348、78995|未记录、78、510|
|Chromium 编辑 different 后导出 HTML|29.410 秒|61、458、68|27818、2828、4651|未记录、619、102|

两次均在第一次超时终止后重印，第二次取得成功状态，第三次打印至总时限仍未取得退出状态。后台回收会与后续打印重叠，不能将三次耗时相加作为请求耗时。

有唯一请求标识时，另查 `pool`。脚本用同一实例的全部打印进程估算名额占用。`queue_ms` 合并本请求成功取得名额前的排队区间和未取得名额就超时的区间，按请求边界裁切。后者单独保留在 `capacity_timeout`，没有浏览器进程号，也不计作一次启动。旧日志没有记录这部分时间。

`queued_full_ms` 是排队与四个运行名额都被占用的交集，`queued_full_cleanup_ms` 只计四个运行名额都在等待回收的部分。`cleanup_windows` 列出这些区间内的请求和进程。转移后只占回收名额，`retired_full_ms` 记录两个回收名额都被占用的时长。`peak_held` 取同一时刻的名额合计峰值。`joint_full_ms` 仅计算四个运行和两个回收名额同时占满的交集，`queued_joint_full_ms` 进一步要求有人排队。`joint_windows` 给出交集中的起止时间、两组进程 ID 和等待数。超出任一上限的推算区间记入 `inconsistent_ms`。日志延迟、未结束的回收和时间取整都会影响估计。

分池后，Windows 发布版首次完整回归 183 项全部通过。245 次打印都匹配到同一实例的进程采样。其中 136 次在句柄发信号前确认成功并转入回收池，最长等待 23 毫秒。运行名额峰值 2，回收名额峰值 1。没有记录到排队、终止、重印或超出名额上限的区间。另用 `python -B scripts/test_pdf_exit.py` 检查两种名额依次占满、同时占满 700 毫秒但仅排队 300 毫秒、超过物理上限等情况。

在 316 项浏览器复测中，记录了 258 次真实打印进程启动、133 次回收转移和 3 次重印。四个运行名额同时占用约 7,391 毫秒，两个回收名额同时占用约 8 毫秒。两段没有交集，合计峰值为 4，未记录到等待名额或超时。最长的一次回收在转移后用时 4,822 毫秒。两次并发重印对应的首次进程终止返回后又等了 8,125 和 7,395 毫秒才退出。两次重印都确认写出并正常退出。仅凭进程日志还不能解释系统调度和退出清理的延迟。

分离运行与回收名额前，注释浮图版的首轮 183 项回归有两项 Chromium 导出达到文档截止时间。浮图请求 `62e13dbe-d247-423a-a091-7fa81b8b5b67` 记录到 20,105 毫秒排队，其中约 20,081 毫秒与四个名额都被占用重合。约 12,452 毫秒内，进程 6528、62272 已经收到终止请求，26972、50268 已经报告退出码 0，四个名额都在等待后台回收。取得名额后，50280 只剩 3,980 毫秒，在 1,286 毫秒确认写出，仍未能按时退出。注释请求 `28e63b88-1641-4e54-98b6-4df4340e96f4` 与同一个回收窗口重叠，但没有记录到成功取得名额前的排队耗时，不能把 12,452 毫秒都算给它。第二轮中这两项通过，Firefox 的分页修订、逻辑缩进和双向制表位导出超时。三条记录中有两条取得名额前分别排队 25,980 和 21,396 毫秒，与四个进程都等待回收的交集分别为 25,842 和 21,387 毫秒。第三条在请求期间有 16,127 毫秒与四个进程同时回收重合，没有记录到成功取得名额前的排队。前两轮分别通过 181 和 180 项，保留各自的完整原始报告。第三轮 183 项全部通过，246 次打印进程调用中有一次触发重印。该进程在 1,012 毫秒收到写出确认，4,016 毫秒请求终止，4,017 毫秒开始后台等待，9,426 毫秒回收。

`--trace` 分开标记文档总时限 `document` 和已写出文件尾后等待退出的 `trailer`。前者可能尚未输出任何内容。有请求标识的日志只保留与响应头唯一标识相符的尝试，标识缺失、重复或不符时不猜测归属。脚本用日志时间减去 `exit_ms` 估计进程启动时间，给出相对请求起点的 `offset_ms`，再加上进程启动时剩余的 `timeout_ms` 得到 `deadline_ms`。仅在整份日志没有请求标识时才按时间查找候选，保留启动时间最早在请求前 10 毫秒、截止时间与请求结束相差至多 250 毫秒的全部候选。多个请求并发时，时间接近不能唯一证明归属。

只有响应头中的唯一请求标识匹配到服务端进程记录时才生成 `intervals`。将时间段裁到请求范围，分别合并写出确认至退出决定、后台回收两个区间集合。报告给出各自长度以及两者交集 `overlap_ms`，还单列响应后仍在回收的时长。不要把并行区间相加，也不要把后台等待全部归入请求耗时。

竖排分页回归共 36 项，两轮使用相同的开发版服务端、Wasm、两名工作进程与超时设置。首轮 33 项通过，重跑 36 项全部通过。首轮用 Playwright 网络记录中的响应标识和 `inspect-pdf-exit.py --trace` 关联了两次 Chromium 分栏 HTML 导出的 HTTP 400。下表单位为毫秒，回收与等待存在重叠。

|用例|响应时间|单次等待名额最长|确认写出后等退出决定|响应后仍在回收|最后一次进程查询返回 259 的次数|
|---|---:|---:|---:|---:|---:|
|share section tracks|35,027|0|29,663|61,171|277|
|flow-offset|35,011|1|30,543|56,722|546|

前者最后一次回收还遇到 Windows 共享冲突，删除临时工作目录时返回错误 32。第三项 flow-deep 的 HTML 请求在 32,279 毫秒后返回 200，用例在操作导出菜单时达到 90 秒上限。首轮和重跑分别记录到 16 和 6 次重印。同期有其他编译任务，未取得同时间段的系统线程与文件 I/O 记录，无法判定延迟原因。

注释表格验证期间，编译与浏览器回归并行，182 项通过，Chromium 打印正文嵌套表格原件时在 35,007 毫秒收到 HTTP 400。通过同一响应标识匹配三个进程，起点约为 35、5,144、23,783 毫秒。首次确认写出后 3,011 毫秒请求终止，调用耗时 1 毫秒。重印确认后 16,374 毫秒首次读到退出码 0，立即提交后台回收并进入等待，14,182 毫秒后句柄发信号。最后一次确认后 8,765 毫秒请求终止，已到文档截止时间。请求内写出确认至退出决定共约 28,144 毫秒，后台回收约 29,865 毫秒，两者重叠 25,133 毫秒。响应后仍有约 10,780 毫秒的后台回收。没有当时的调度事件，不能据此判定等待原因。

发布版重新编译后，独立实例的 183 项工作流均通过。169 个打印进程全部匹配到采样和写出确认，未请求终止。确认至读到退出状态的中位数为 50 毫秒，p95 为 301 毫秒，最长 1,107 毫秒。87 次延后回收。首次超时仍单独保留。加入注释编辑后又复测了全部 183 项，175 个进程全部匹配到采样和写出确认，85 次延后回收，未请求终止。确认至读到退出状态的中位数、p95 和最大值为 50、100 和 805 毫秒。

字符集对照的首批浏览器测试中，Firefox 导出渐变背景演示稿时在 35003 毫秒收到 HTTP 400。两个候选分别在第 23 和 5046 毫秒启动，推算截止时间为 35002 和 35003 毫秒，写出大小均为 3835822 字节。首次确认写出后 3027 毫秒请求终止，重印确认写出后又等了 28103 毫秒。两次终止调用在日志计时精度内立即返回，随后分别等待 4093 和 12820 毫秒才收回进程。这两个进程都早于本轮采样，无法据此归因于调度或 I/O。

首批 144 项通过，1 项超时。116 次打印均有写出确认，10 次请求终止。采样器记录了其中 96 次，最长一次在终止调用返回后连续 10 个采样点见到同一线程就绪且 CPU 周期未变，跨度 2716 毫秒。另起服务完成全部 145 项的独立复测，107 次打印均匹配到进程采样和写出确认，确认后最长等待 2814 毫秒，未触发终止。

段落双向布局的首次分页测试中，重印进程在 822 毫秒确认写出，28539 毫秒请求终止并返回，37201 毫秒完成回收。观察器在句柄发信号后读取的系统退出时间为进程启动后 25564 毫秒。扣除 6 毫秒的创建时间，这一时刻仍比请求终止早约 2969 毫秒。该区间的 13 个样本和终止调用返回后的 35 个样本均仅见就绪线程，未检测到挂起 I/O。最后一次未发信号的采样在 37094 毫秒。重新执行完整分页测试，109 次打印均收到确认，107 次匹配进程采样，确认后最长等待 1783 毫秒，未请求终止。

`after_exit_time` 继续保存系统退出时间之后的全部样本。其中 `after_exit_before_stop` 和 `after_exit_after_kill` 分列可明确归入终止请求前与终止返回后的样本。边界不确定的记录只计入总数。用 `exit_before_stop_ms` 核对扣除进程创建耗时的估算间隔。记录[进程状态码](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-getexitcodeprocess)前后分别进行零时长等待，两次均未发信号时才记入 `unsignalled_status`。查询缺失单列，退出状态以句柄发信号后获取的结果为准。上述失败批次早于状态码采样，不能据此推断当时返回的状态码。

同轮的 145 项浏览器测试有 107 个打印进程，全都匹配到采样记录，最终退出码均为 0。确认写出至回收最长 870 毫秒。句柄尚未发信号时采到状态码 259 共 372 次、状态码 0 共 9 次。因此正常退出也会经历这个窗口，后续须在长等待中对照。

加入注释表格结构编辑的 183 项回归与工作区测试和 Office 外部检查并行。按 200 毫秒间隔采样，181 个打印进程全部匹配、均确认写出且最终退出码为 0。确认写出到回收的中位数为 50 毫秒，p95 为 151 毫秒，最长 855 毫秒。88 次在句柄发信号前发布退出码，首次读到退出码和提交回收在同一毫秒，进入等待前最多 1 毫秒，阻塞等待最长 22 毫秒。采样器在句柄未发信号时读到 612 次 259 和 13 次 0。这次没有重现长等待。

加入注释域后，183 项浏览器回归与六组 Office 检查并行。每 200 毫秒采样一次，227 个打印进程全部匹配，均确认写出且退出码为 0。按 `exit_ms - receipt_ms` 计算，确认写出到回收的中位数为 13 毫秒，p95 为 201 毫秒，最长 603 毫秒。143 次提前发布退出码，阻塞等待最长 48 毫秒。首次输出最慢的两次耗时 7,816 和 7,510 毫秒，未重现写出后的长等待。

单独诊断 Writer 分页时，从仓库根目录在第一个 PowerShell 窗口启动采样器。使用新目录，避免混入其他批次的日志。采样器先准备进程查询，再等待测试写入 `pagination.pid`，按可执行文件、进程号和创建时间匹配。

```powershell
New-Item -ItemType Directory -Path $out
./scripts/watch-pdf-exit.ps1 -Instance $out -Pagination -WaitForLaunchSeconds 600 -IntervalMs 120
```

第二个窗口运行 `python -B crates/export/tests/writer_pagination.py $out`。两边都结束后运行 `python -B scripts/inspect-pdf-exit.py $out --pagination`。汇总检查父进程号，按 `fixture` 区分打印样本。状态 259 的查询次数、查询失败次数和最长查询时间分别见 `still_active`、`query_errors`、`longest_query_ms`。从写出确认到首次读到最终状态用 `status_after_receipt_ms`，从该状态到决定返回或终止用 `decision_after_status_ms`。回收前的等待 `before_wait_ms` 含调度和准备，实际调用进程等待的耗时见 `blocking_wait_ms`。终止请求成功但子进程仍在运行时，`inline_pending` 表示由调用线程同步回收。

当采样与进程匹配且有等待开始时间时，`blocking_wait_split_ms` 将阻塞等待按系统记录的退出时间拆分。进程创建发生在 `spawn_ms` 内，退出时间折算到服务计时轴时也有相同宽度的区间。将它与实际等待区间求交，得到 `uncertain`，两侧分别为 `before_exit_time` 和 `after_exit_time`。三个值的和应等于 `blocking_wait_ms`。退出时间早于等待结束无法证明句柄在这段时间内一直未发信号，须另查零时长等待的采样。

在超高行组修复后的浏览器回归中，229 个打印进程全部匹配。两版 Firefox 并发复测时，两次打印在确认写出后仍未正常退出。按请求 ID 和启动时间匹配，两次重印均以退出码 0 结束。表中单位为毫秒。

|原进程|写出确认至终止|终止调用|终止返回至回收|系统退出前 / 不确定 / 退出后|重印总时长|
|---|---:|---:|---:|---:|---:|
|58224|3017|1|2345|2146 / 9 / 190|2260|
|17820|3049|0|1117|698 / 7 / 412|1270|

终止返回后、系统退出时间之前，两次分别采到 7 个和 2 个仅剩就绪线程的样本。进程句柄均未发信号，查询状态已为 1。连续采到同一就绪线程周期数未变的最长跨度为 1495 和 340 毫秒。采样间隙内是否得到调度仍需系统事件确认。

两轮书签分页分别生成 46 份 PDF，均通过 117 个反例。两轮都与编译任务重叠，分别匹配 158 和 150 个打印进程。首轮有 12 次终止重印，第二轮有 4 次。按等待阶段可区分以下现场。

|样本|观察|仍不能确定的部分|
|---|---|---|
|首轮 `folio-decimals-edited`|终止返回后 1 毫秒开始阻塞，等待 36.908 秒。其中系统退出时间前 36.362 秒，边界 59 毫秒，之后 487 毫秒。终止返回到系统退出时间之间有 146 个样本仅见就绪线程，状态码均为 1。|需调度记录解释同一线程连续 38 次采样、10.123 秒周期数不变的原因。|
|首轮 `folio-fields`|57 次读到状态 259。终止后同步等待 19.101 秒，其中 19.088 秒在系统退出时间前。按服务日志估算，该等待开始于 UTC 14:47:27.625，两个后台回收任务的等待区间为 14:47:11.828 至 14:47:48.736 和 14:47:23.544 至 14:47:46.338。|旧实现中这段等待占用约 19 秒的文档预算。当前改为启动前预留名额，见[并发导出的总时限](#并发导出的总时限)。|
|第二轮 `ledger-edited`|首次终止后等待 22.771 秒。重印写出后 390 次读到 259，20.697 秒才首次读到退出码 0，同一毫秒提交回收，阻塞等待 6 毫秒。|尚需确定退出状态迟迟未更新的原因。|

若未采到进程且采样器启动记录晚于服务的退出报告，汇总将保留 `unobserved` 并附上两条日志的 UTC 时间差 `watch_after_report_us`。它不能说明进程实际退出的时刻。若同一 PID 存在其他尝试，仍按创建时间判断匹配，不用采样器启动时间解释冲突。

两轮正文 SEQ 分页分别生成 44 份 PDF，采样覆盖 144/144 和 143/144 个打印进程。287 个已观测进程的退出码均为 0。第二轮首个 manual 进程在写出确认后 51 毫秒由服务报告退出，采样器的启动记录晚了 409742 微秒。这两轮没有复现长时间回收等待。

Windows 三轮分页均完成 34 份 PDF 和 59 个反例。首轮有 115 次打印进程启动，采样覆盖 94 次。首个 manual 进程在写出确认后 3.012 秒收到终止请求，调用返回耗时 1 毫秒，后台回收又过了 14.262 秒才结束。重印进程从确认到报告退出码 0 耗时 13.366 秒。这两次均早于采样，原始日志无法区分状态查询、回收名额与等待进程退出的耗时。

增加阶段计时后第二轮匹配 113/114 次，仍未采到首个 manual 进程。提前等待测试进程号后第三轮匹配 114/114 次，全部收到写出确认且最终退出码为 0。87 次在进程句柄发信号前读到最终退出码，确认到首次读到该状态最长 101 毫秒，随后到决定返回最长 1 毫秒。没有查询失败。后台等待前最长 1 毫秒，进程等待调用最长 17 毫秒。两轮都没有触发终止和重印，仍需在自然长尾下实测。

并行编译期间，两轮不等宽栏回归分别在 `balance` 和 `span-label` 耗尽 35 秒。前者首次终止后，重印和下一轮测量从写出确认到首次读到退出码 0 分别用了 20.174 和 6.048 秒，再启动时只剩 8 毫秒。后者四次启动均匹配到进程。重印在确认后 16.327 秒才读到退出码 0，期间 28 次采样均为 259，其中 27 次同时有就绪与等待线程，同一线程在就绪采样中周期计数不变的跨度达 15.023 秒。下一轮确认后 10.364 秒才读到退出码 0，随后 58 次采样只见就绪线程。最后一轮剩余 1.635 秒，启动后 1.303 秒确认写出，1.637 秒发起终止，26.008 秒回收。编译结束后按原时限重跑，54 份 PDF 合计启动 168 次，单份最慢 5.734 秒。上述时差只描述观测点，仍需调度和 I/O 事件确认线程实际等待的原因。

加入多行并排内表后，Windows 分页回归的 85 份 PDF 共启动 443 个打印进程。用 `python -B scripts/inspect-pdf-exit.py $out --pagination --log-only` 回放，443 次均收到写出确认，最晚一次为 1,507 毫秒。确认到退出状态最长为 1,107 毫秒，出现在 `note-grid-tall-edited`。331 次在进程句柄发信号前读到退出码 0，后台阻塞等待最长 24 毫秒。这一轮没有同步系统采样，不能推断此前长时间等待的原因。

排查独立 DOCX 打印时，运行 [奇偶页与正文总页数](probe_parity_fields.py)或[编号制表位](probe_list_tabs.py)对照。等子目录内的 `syntra/probe.pid` 出现后，在测试仍运行时另开终端。编号对照将下例的 `parity-fields` 改为 `numbering-tabs`。

```powershell
$probe = Join-Path $out 'parity-fields'
./scripts/watch-pdf-exit.ps1 -Instance $probe -PrintProbes -WaitForLaunchSeconds 600 -IntervalMs 150
python -B scripts/inspect-pdf-exit.py $probe --print-probes
```

两个对照使用同一测试程序。观察器核对当前目录记录的 PID、启动时间和可执行文件路径。每次打印包括后台回收都记录样本名和原件或重开阶段，汇总时拒绝无归属的打印及缺失阶段。每份文档可能需要多次排版，调用次数不等于 PDF 数量。

在单独的终端先启动采样器。它可以等待 `parity-fields` 和测试进程标识出现，不会创建输入目录。一次在目录创建后才启动观察器的复测生成了 30 份 PDF，共启动 100 次浏览器打印。首次打印的日志时间比采样开始早 138 微秒，其余 99 次均能对齐样本。没有重印。写出确认后等待最久的是 `even` 原件，1,559 毫秒后才观察到退出码 0，期间 31 次查询为 259，随后又过 7 毫秒才回收。该次复测通过，未复现此前的超时。

改为在目录创建前启动采样器，依次传入 `body-short` 和 `even` 两份文件。编译负载下第一份原件超时，第二份未执行。五次打印均能对齐。最后一次只剩 999 毫秒，第 1,016 毫秒确认写出并请求终止，终止调用在同一毫秒内返回，第 40,688 毫秒才回收。系统给出的退出时刻是创建后 7,226 毫秒，此后 176 次采样全部仅见就绪线程，退出码为 1，句柄仍未发信号。33,326 毫秒内 CPU 毫秒数和读写字节数未增长，有两次线程查询显示存在待处理 I/O。

关闭采样后用 `--print-probes --log-only` 复查相同输入。第一份原件首印、重印分别在写出确认后 3,011 和 29,748 毫秒请求终止。重印期间 562 次查询均为 259，终止后的阻塞等待为 59,649 毫秒。再次开启采样，第一份原件仍超时，三次打印均能对齐。重印写出后等了 15,015 毫秒才发布退出码 0，又过 12,674 毫秒完成回收。发布后 40 次采样跨越 12,410 毫秒，均读到退出码 0 且句柄未发信号。其中 39 次只见一个 `Wait.Executive` 线程，一次未见线程。CPU 毫秒数、读写字节及其他 I/O 计数均未增长。下一轮排版剩余 13,464 毫秒，写出后又有 211 次查询为 259，最终超时。三轮编译负载随时间变化，无法据此估计采样开销，也不能由等待状态推断具体的内核等待对象。

并行运行两组对照时，`body` 原件与 `grid-36` 重开件都在收到写出确认后超时。两次首印和两次重印均已请求终止，四次终止调用耗时 1 至 2 毫秒，随后回收耗时 3.578 至 34.627 秒。四条回收日志的时间戳相隔不到 40 毫秒。分开复测时，14 份和 12 份 PDF 全部通过，32 次和 12 次打印调用均匹配到采样，未请求终止。

加入正文总页数的第一轮浏览器回归中，两个本机服务实例的 76 次和 68 次打印调用全部匹配到采样。三次终止调用的耗时均记为 0 毫秒，等待回收分别耗时 72.730、11.863 和 15.236 秒。三条日志的写入时刻相差 493 微秒。最长一例的系统退出时间为启动后 51.687 秒，76.610 秒仍未发信号。退出时间后的 82 个采样均只见就绪线程，状态码为 1，未见挂起 I/O。同一线程连续 50 次采样周期不变，跨度 16.082 秒。还需调度记录判定多进程集中回收的原因。通过 151 项回归的批次中，141 次调用均有写出确认和进程采样。确认至作出退出判定最长 1.811 秒，无终止请求。

采样器只跟踪该服务器或指定测试进程启动的 Chrome 和 Headless Shell，通过进程句柄确认退出。分析器按 PID 和创建时间匹配启动窗口，排除缺失、歧义和无效退出时间。采样间隔受负载影响，计数器增量至少需要两次有效采样。仅统计严格落在写出确认与终止请求之间、或终止调用返回之后的采样。

`after_exit_time` 单列操作系统报告的退出时间之后、句柄尚未发出退出信号时采到的记录。一次分页复测中，终止调用在第 3958 毫秒返回，系统报告进程在启动后 8783 毫秒退出，采样器到 27216 毫秒仍观察到未退出的句柄。服务端从启动请求到回收完成共 27377 毫秒。单列的 71 次采样均有就绪线程，跨度 18391 毫秒，CPU 增加 15 毫秒，读写字节无增长。分析时保留这两种时间，不用其中一个代替另一个。

加入奇偶分节后，94 个分页打印进程和 75 个浏览器测试打印进程均记录到写出确认。分页打印有 5 次请求终止，最慢的一次在第 4065 毫秒返回，服务端在第 43085 毫秒收回进程。系统退出时间为 20736 毫秒，观察器在 43027 毫秒仍见句柄未发信号。系统记录的退出时间之后 79 次采样中，77 次仅就绪，2 次全部等待。此前 56 次终止后采样都有就绪线程，CPU 毫秒数、读写字节数和其他 I/O 计数均无增长。另有正常退出进程在写出后等待 21688 毫秒。同期浏览器测试最长 1109 毫秒，没有请求终止。

`thread_queries` 对每个可见线程读取 [I/O 挂起标记](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-getthreadiopendingflag)和 [CPU 周期计数](https://learn.microsoft.com/en-us/windows/win32/api/realtimeapiset/nf-realtimeapiset-querythreadcycletime)。按进程采样次数统计 `pending`（至少一个线程挂起）、`unknown`（没有阳性且至少一个查询失败）、`clear`（全部明确无挂起）。另按线程统计就绪时挂起或未知的次数。只对相邻两次都就绪、线程 ID 和创建时间均相同的线程统计周期增量，分为有增长、无变化与计数倒退。周期数不换算为时间。状态和计数的读取并非原子操作，无法用两个端点证明线程在整个区间内一直就绪，也不能把瞬时挂起直接归因为退出延迟。

加入页码域组合后的首轮有 95 次打印，其中 77 次匹配，17 次早于监测或没有记录，另 1 次同号进程时间不符。两次终止后的回收分别耗时 10727 和 15591 毫秒。终止返回至系统记录退出之间，全部 31 和 42 次有效采样均未发现挂起 I/O。同一线程就绪且周期不变的最长记录分别为 20 次、跨度 5773 毫秒，及 35 次、跨度 12279 毫秒。后者在系统记录退出后另有 1 次采样见到就绪线程挂起 I/O。对照正常退出但写出后等待 13927 毫秒的 `moved-notes`，39 次采样中有 33 次检测到挂起 I/O。两组等待的现场情况有别，不能据此确定调度或存储是唯一原因。

`longest_ready_unchanged` 只连接同一线程、周期相等且都明确没有挂起 I/O 的相邻就绪观测。保留线程 ID、创建时间、首末采样时刻和次数。线程复用、挂起、周期变化、采样缺失或查询失败都会中断计数。

两轮各 89 次打印的复测均未触发终止，最长写出后等待分别为 1058 和 1160 毫秒。启用全程逐线程查询的第二轮中，88 次按创建时间匹配。第一份 `folios` 的进程早于观察器启动，后来复用的同号进程因时间不符被排除。在写出确认至退出之间的 21 次有效线程采样中，18 次仍有挂起 I/O，3 次没有。这说明普通退出也能观察到挂起标记，仍须在长延迟中复核。

`thread_states` 将一次采样只计入一类。所有剩余线程都就绪记为 `ready_only`，就绪与其他状态并存记为 `ready_mixed`，全部等待记为 `waiting_only`，没有线程和其余组合分别记为 `empty`、`other`。不完整的采样不计入这些类别。用 `python -B scripts/test_pdf_exit.py` 检查互斥性、进程号复用、时间边界和单次采样。

本次三节分页复测的 85 次打印和同期 131 项浏览器首轮测试的 75 次打印均有写出确认，没有触发终止。采样器分别匹配到 84 和 75 次，未匹配的 1 次仅有服务端时间。确认写出后至回收最长分别为 1571 和 353 毫秒，未复现长等待。

此前 Windows 发布版 131 项浏览器首轮复测中，78 次打印均匹配到进程且有写出确认。三次终止调用返回后至回收分别耗时 1310、2289、19900 毫秒。系统记录的退出时间之前，第一次的 5 次有效采样全部为等待，后两次的 7 次、66 次全部为就绪。三段首末采样的 CPU、读写字节和其他 I/O 次数均无增长。最长一次在系统退出时间之后还有 7 次仅就绪采样，CPU 增加 16 毫秒、其他 I/O 增加 91 次。采样无法说明两次快照之间线程是否一直就绪，也不能据此确定是否仍有挂起的 I/O。

此前 Windows 分页复测中，61 次打印均按创建时间匹配，14 份最终 PDF 均通过验证。3 次终止调用分别耗时 1、0、6 毫秒，返回后又等了 2267、2362、1328 毫秒才回收。对应的 5、8、5 次有效采样中，分别有 5、8、4 次观察到就绪线程，三个区间内累计 CPU、读写字节计数均未增长。`continued-edited` 有一次正常退出距写出确认 11637 毫秒，44 次采样之间累计 CPU 增长 94 毫秒，读写分别增加 50904、175197 字节。这些进程级计数无法判定具体线程的调度延迟或哪一笔 I/O 未完成。

引入后台回收前，131 项发布版首轮测试与 Rust 测试并行，67 个打印进程中有 4 次触发重印。中途启动的采样器匹配了 38 个进程，含同一 PID 的两次不同启动。两次长等待的数据如下，时间单位为毫秒。

|确认写出|请求终止|调用返回|回收完成|调用返回后等待|返回后有就绪线程的采样|
|---:|---:|---:|---:|---:|---:|
|1495|4519|4519|22472|17953|63 / 64|
|1175|4204|4204|22265|18061|64 / 64|

两次从写出确认到请求终止各有 10 次采样，均有就绪线程，累计 CPU 毫秒数未增长。调用返回后两个采样窗口分别跨越 17637 和 17638 毫秒，累计 CPU 毫秒数和读写字节数均未增长。另一例只等了 16 毫秒。现有计数无法确认线程为何未获调度或是否有未完成的 I/O。

引入后台回收后，双浏览器复测表格、脚注、分栏和 PPTX 长混排，8 项首轮通过。[表格](../../crates/export/tests/writer_grid.py)、[脚注](../../crates/export/tests/writer_citations.py)和[分栏](../../crates/export/tests/writer_columns.py)读取器分别确认 5、1 和 3 页。18 个进程全部匹配并正常退出，最长 2341 毫秒。另用 Firefox 在真实 Chrome 打印后阻塞外层进程，服务端在 988 毫秒确认写出，4007 毫秒请求终止并返回，4009 毫秒完成后台回收。日志记录 `deferred=true`，仅重印一次，耗时 920 毫秒。独立读取器核对了编辑件、重开件和特殊编号文档的脚注。此次人为阻塞未复现长时间回收。

此前 131 项发布版流程并行运行两种浏览器，同时另跑 Firefox 筛选。75 次 Chrome 打印均匹配到独立进程记录，全部有写出确认且退出码为 0。确认到退出（`after_receipt_ms`）的中位数为 50 毫秒，p95 为 604 毫秒，最长 1207 毫秒。启动到退出（`exit_ms`）最长 2234 毫秒。没有触发终止或后台回收。

加入跨页表格脚注后，131 项发布版测试首轮全部通过。78 次 Chrome 打印均按创建时间匹配，3 次后台回收另等 14、2455 和 6632 毫秒。后两次终止调用返回后的 8 和 24 次采样均有就绪线程，累计 CPU 和读写字节计数未增长。

Windows 本机用同一份自包含中文文档并发打印，8 路下 Chrome 和 Headless Shell 各 72 次，首次非空输出到退出最多 931 和 843 毫秒。选择 3 秒作为退出等待阈值，给正常退出留出余量。并行编译期间另开详细日志，40 次 Chrome 打印中有 2 次的确认行被其他线程日志打断。此类输出不会触发提前重印，仍按正常退出和总期限处理。

在发布版 74 项 Writer 分栏测试与工作区回归并行时，86 次打印工作分配完成，目录均已清理。两次 Chrome 进程在确认写出 3,031 和 3,043 毫秒后仍未退出，终止调用均小于 1 毫秒，之后回收分别花费 2,462 和 5,741 毫秒。按请求编号复核，替代进程分别从启动到退出用了 2,510 和 5,790 毫秒。浏览器测试没有重试。该轮只有应用日志，缺少系统调度事件，无法归因。

另一次并行测试中，两份长混排 PPTX 的终止调用分别耗时 0 和 1 毫秒，等待退出又耗时 259 和 1601 毫秒。两次重印分别用时 22364 和 18875 毫秒，均通过五处像素检查。旧版缺少重印写出确认，无法断定第二次也卡在退出阶段。

在 Windows 并行编译时用相同的中英文短文档和独立用户目录对照。以 20 毫秒间隔观测，6 次常规打印从确认写出到退出有 5 次耗时 61 至 168 毫秒，另一次为 3290 毫秒。加入 `--trace-startup` 记录加载、打印、浏览器及退出事件，3 次对应约 15.34、15.38、5.42 秒。最后一次将跟踪时长设为 1 秒。所有进程均自行退出。不能把带跟踪的长等待归因于服务端遇到的自然卡顿。

只有固定样本的诊断测试开启 Chrome 启动跟踪，分别记录浏览器主入口到请求页面、构建 DOM 和字体引发布局更新的时间。跟踪会影响进程退出耗时。两套计时起点不同。Windows 下用同一测试程序冷启动四次，均未重现原始超时。下表单位为毫秒。

|轮次|准备输入|启动命令返回|页面请求|DOM|字体更新|首次非空输出|浏览器退出|
|---|---|---|---|---|---|---|---|
|1|44|4|276.6|415.9|434.2|609|5842|
|2|29|3|225.1|338.9|354.1|557|5737|
|3|29|3|1602.2|1725.7|1725.1|2371|7553|
|4|42|5|254.2|368.9|385.2|560|5741|
|并行编译时复测|91|8|439.2|601.5|631.8|959|16453|

### 跨应用对照

在同一检出版本生成上述 Office 样本、Writer、Calc 和 Impress 记录及浏览器首轮报告。以下命令在 PowerShell 中只运行汇总要求的浏览器用例。Chrome 路径按本机安装位置填写。

```powershell
$pattern = python -B tests/office/browser_inputs.py --grep
if ($LASTEXITCODE) { throw 'Cannot load Office browser cases' }
./scripts/test-e2e.ps1 -Release -Workers 2 -Grep $pattern -PdfBrowser "$env:ProgramFiles/Google/Chrome/Application/chrome.exe"
```

也可分别运行 `ui-tests` 与 `firefox-smoke`，将两次的 `first-run.json` 放在独立子目录里。只收集本次运行的报告。汇总前先检查整份首轮报告，拒绝失败、重试后通过或运行器异常的运行。同一浏览器项目的必需用例必须来自同一份报告。独立性能对照中的重复采样不能用于补齐用例。

`browser_inputs.py` 按测试名称和项目登记上传的顺序、文件名、途径及预期来源。API 上传在提交前计算请求缓冲区的 SHA-256。文件选择器从浏览器实际收到的 File 计算摘要，保留原生文件选择事件。两条路径都记录字节数。预期来自仓库独立样本或同一用例内嵌的下载件、生成件。Writer 删改后重开仍用同一文件名，接受、拒绝与部分审阅则用不同文件名上传相同字节。Calc 的冲突恢复直接核对下载的 JSON，动态数组逐次核对四份导出件。验证器必须检出错用旧版、漏传、换序、替换恢复件以及选择器的摘要错误。

浏览器负对照仅在同一批次内复用已核对的记录。报告名、浏览器项目、JSON（含类型）和全部附件原始字节必须一致。改动过的记录重新校验，每批都核对缺件和重复项。把 `expected_corruption_detected` 的布尔值 `true` 换成数字 `1`，必须由 `numeric-control-flag` 检出。

CI 在安装浏览器前先检查 Playwright 列出的用例。在 `e2e` 目录运行 `npx playwright test --list --reporter=json --project=ui-tests --project=firefox-smoke | python -B ../tests/office/browser_inputs.py --check-list`。每个项目中，登记的标题片段必须恰好对应一个测试，同一标题匹配多项也会失败。该检查只核对登记，正式汇总仍逐条核对首轮执行结果和上传字节。

当前登记表要求 Chromium 的 133 个工作流、258 次输入和 Firefox 的 116 个工作流、237 次输入。白板绘制和演示文稿混合段落溢出只记录运行环境，无文件上传。`browser_inputs.fixtures` 按原件汇总实际使用次数，132 份原件中有 52 份与 Rust 用例共用。按文件名关联后须核对摘要。分栏、连续节、浮图绕排与换边的原件由各自的测试脚本重新生成。重新上传的 62 份 Writer 编辑件须与同一用例内的 DOCX 附件逐字节相同。检查 `browser-section-downloads.json` 对应的 SDK 记录。Chromium 编辑软换行时曾在 `flow-soft-edited.docx` 中写出 `w:fill="transparent"`。回归检查覆盖文本、文字底纹和单元格底色。全透明省略，名称、短十六进制和 RGB 写成六位十六进制，半透明按白色底合成。在有色背景上，半透明合成与屏幕显示可能有差异。

`first_runs[].office_workflows` 按用例记录上传、项目、浏览器与版本、系统、Node、体系结构、区域、时区、视口和设备像素比。视口在工作流结束时读取。Playwright 1.66.1 会将不同项目的同一用例写在同一个报告节点下。汇总按项目、文件、套件路径和标题重算各自的执行 ID，另核对节点首项 ID、服务实例、运行平台及视觉报告的浏览器版本。将 Chrome 的执行 ID 替换成同名 Firefox 用例的 ID 必须失败。跨项目核对服务端、启动脚本、生成的 JavaScript 和 WASM 摘要、CPU、系统、Node、Playwright 和 CI 来源。同一构建上两个浏览器可以使用不同的服务实例。这里只核对测试输入与环境，服务端解析结果仍须用语义检查和实际重开验收。

运行 `python tests/office/run_rust_tests.py $out` 执行锁定依赖、启用 SSR 的工作区测试。CI 在同一作业内只运行一次这套测试。保存 `rust-tests.log` 及 `rust-tests.json`，后者按测试目标和可执行文件列出每个用例的状态。每个套件的通过和忽略数必须与 libtest 汇总一致。清单中 64 份有独立原件的样本分别关联到具体的 Rust 测试目标和用例。运行前后核对内容摘要，汇总时再与独立读者的来源摘要比对。出现未关联原件、遗漏用例、跳过或跨批次换件均会中止检查。16 个导出集成测试和 5 个前端单元测试同时生成 254 份文件。未设置 `SYNTRA_OFFICE_TEST_OUTPUT` 时，测试在临时目录中执行并自动清理。

`browser-comparison.json` 的 `rust.fixtures` 按原件记录测试目标、用例和 SHA-256。`rust.outputs` 按生成件及中间编辑件记录相同信息。汇总会同时核对登记的生成用例、实际执行状态和文件摘要。五个反例覆盖漏件、生成件和中间输入摘要错误、生成用例错配及跳过历史用例。`reader_checks.formats` 和 `reader_checks.operations` 分别按格式与操作给出通过数和已登记数。只有文件、来源、模块、操作、变异部件和反例检出记录全部吻合的条目才计入。额外两项独立读取单列。分母只覆盖能力清单中的独立读取检查，不能据此推断产品功能完整率。其他测试的通过数不代表 Office 能力覆盖率。单独运行的忽略用例有各自的验收记录。当前清单共 703 项，其中 568 项引用独立原件，135 项使用生成件或中间编辑件。包括 DOCX 168 项、XLSX 208 项、PPTX 323 项及 CSV 4 项。

`libreoffice_inputs.operations` 按应用和实际操作登记 288 次输入。Calc 有 89 项，含散点图对照用的两份 XLSX。Writer 有 156 项，Impress 有 43 项。汇总核对同批次 LibreOffice 的版本、系统、操作所用文件与实际输入摘要。CSV 自动识别按模式增删 BOM 后重算摘要。Writer 分页输入按 `PAGINATION_CASES` 逐件与 `pagination.json` 中的摘要对照。Writer 独立生成的无批注对照仅核对文件，不关联 Rust。交换 CSV 编码、行列撤销、接受与拒绝修订或编辑前后演示文稿会使核对失败。此处统计输入次数，不能代替语义断言。

`libreoffice_inputs.operations` 的 `pdf`、`first_runs[].pdf_fonts` 和 `pagination.pdf_fonts` 记录实际输出中的文字、位置、字体和字号。本轮联合核验覆盖 Calc 26 份、Writer 69 份、Impress 36 份、两种浏览器首轮附件 125 份（含浏览器用例生成的 PDF 原件）和独立分页验证 63 份。逐份保留 PDF 摘要，浏览器另记测试名称和项目以区分同名附件。每种 LibreOffice 应用都要检出 PDF 摘要错配。没有可提取文字的页记录空列表，不推测栅格内容的字体。字体实测记录本身无法判定预期字体是否正确。

两份混合分节样本的 `font_probes` 分别跟踪 Tall06、Wide17 和 Last03。独立读取 DOCX，确认段落、文字和默认样式未指定字体与字号。在 LibreOffice 中逐一查找唯一匹配的文字，记录 UNO 字体及字号，再和两个引擎的 PDF 对照。原件和编辑件中同一引擎的用字和字号必须稳定，允许页码随分页变化。错换原件与编辑件摘要、把 Wide17 的 UNO 字号增大 1 磅的反例均须检出。

Windows 上这六处的 UNO 和 LibreOffice PDF 均为 Calibri 11 磅，Syntra PDF 均为 ArialMT 10.99 磅。原件中的 Wide17 分别在第 7、6 页，插入手动分页符后都在第 7 页。不能单凭字体名称解释分页差异。

五份 Calc 打印样本还会生成 `font_probe`。原件跟踪 B3 中的 ID001，结构编辑后跟踪 C4，核对工作表、文字、页码和字号。四份没有 `xl/styles.xml` 的样本把 `declared` 留空，避免把 openpyxl 补出的 Calibri 11 磅当成文件声明。放大字号样本显式指定 Calibri 12 磅，另用错误的 11 磅观察值验证检查能失败。`uno` 保存 Calc 选用的字体，`rendered` 保存 PDF 实际字形对应的字体名和字号，不用名称字符串的差异直接判定替换。

`rich-colors.xlsx` 与 `rich-roundtrip.xlsx` 另按 RUN2、RUN4、RUN7 定位相邻富文本。工作簿文字精确匹配，三个单元格都继承 Calibri 11 磅，局部文字只改颜色。PDF 抽取会省去纯空格片段，因此 `rich_fonts` 对照每份文件 20 个非空白字符的顺序、字号和实际字体，核对 B2 与 B7 的重复文字。另将 B4 的一个字符删去、将一个片段移到下一行或换掉字体，三项都必须定位到 B4。

Windows 上 Calc 26.8.3.1 的两份 PDF 都以 Calibri 绘制行标和 &，以 NotoSansSC-Regular 绘制甲，以 Cambria 绘制 blue、one 和 two，以 SegoeUIEmoji 绘制 😀。结果记录文件声明和实际出现在 PDF 中的字体。其他系统按同一环境的原件与另存件比较，不按本机字体名放行。此项不推断字体替换发生在导入、排版还是导出阶段。

[实机入口](../../e2e/tests/check-office-native.ps1) 在输出目录逐次写入 `office-native-*.jsonl`。[检查器](../../e2e/tests/office-fixture.ps1) 先核对源文件和已登记的 Rust 产物摘要，再检查 COM 注册程序、版本及桌面占用，最后才复制并开档。默认要求 Microsoft Office。显式指定 `-WpsPivots` 检查透视表或 `-WpsPatterns` 检查图案背景。WPS 不计为 Microsoft Office 验收。Windows 本机的 32 位 Word、Excel、PowerPoint 注册分别指向 WPS 12.1.0.30321 的 wps、et、wpp，三份样本都在创建副本前记录 `blocked`。显式 WPS 测试通过了原件和编辑件的刷新检查。

记录区分输入、注册、桌面隔离、复制、启动、开档、校验和清理阶段，已复制的记录含副本摘要，已连接的记录另含实际应用和版本。按失败脚本、行号及错误定位首个偏差，清理异常另存 `cleanupErrors`。运行 `./tests/office/test_office_fixture.ps1 -Folder $target` 验证七种模拟结果，包含 Excel 与 PowerPoint 提供方不一致、同时发生校验失败和关闭失败。模拟测试仅验证记录器。

`impress_fonts` 逐页列出两份页面继承样本的原件、保存件和编辑件中 UNO 返回的字体与对应 PDF 文本片段的字体名。`local_text.fonts` 记录两份中英混排首页的字体。`local_text.chart_titles` 单独核对第 3 页图表标题、图表 XML 中显式声明的默认字体及 PDF 文字实际使用的字体。原件没有为标题设置显式默认字体。Windows 上 LibreOffice 26.8.3.1 打印编辑件时，标题的中西文默认字体均为 Arial，中文“收入对比”使用 NotoSansSC-Bold，英文“Revenue”使用 Arial-BoldMT。每轮从 PDF 逐段读取，复核 `impress_os` 和 `impress` 所指的环境。其他系统的字体可不同，未使用的页面字体资源不计入结果。

安装 PyMuPDF、openpyxl、python-pptx 和 LibreOffice Writer，确认 PATH 中有 FFmpeg。首次联合验收时提供能导入 UNO 的 Python 与 soffice 路径。Windows 上可将 `$lo` 设为 LibreOffice 的 program 目录。

```powershell
python -B tests/office/verify_browser_evidence.py $out $browserReports --uno-python "$lo/python.exe" --soffice "$lo/soffice.exe"
```

Linux 下可用 `--uno-python /usr/bin/python3 --soffice /usr/bin/soffice`。复用已有的 `$out/break-readback`、`$out/inline-break-readback`、`$out/tables-readback` 和 `$out/font-readback` 时可同时省略这两个参数，仍会重验脚本摘要、原件、下载件、操作记录和 PDF。缺少记录时验收失败。

CI 的 `office-evidence` 作业读取 `office-smoke` 和 `playwright-first-run`，生成 `office-comparison`。核对 `browser-comparison.json` 中 `decks` 的六组演示文稿记录、`writer` 的审阅结果和四项 Rust 测试、`boundaries`、`transitions` 和 `edges` 的段落标记与批注范围、`spills` 的动态数组重算及差异、`pivots` 的筛选汇总和刷新记录、`series` 的跨表图表记录及 `named-series.scope_comparison` 中的名称差异、`labels` 的逐点标签对照、`embedded` 的嵌入表重算记录、`scatter` 的散点坐标、`ocr` 的逐行识别误差、`pdf_edits` 的旋转重排与批注坐标和 `consumers` 的版本与导出件摘要。浏览器证据只取自报告内嵌的文件。本轮汇总的负对照见 `controls`，涵盖测试跳过、附件替换、内容或布局错误、编辑未生效、规范检查使用过期样本、缺少改名检查、动画目标与偏移错误、依赖断裂及报告缺失或重复。逐字节比较十三个包中的视频和 Impress PDF 内可提取的视频，仅解码一次相同的测试流，要求得到四个不同帧。摘要只能证明文件一致性，不能证明其他版本应用的表现。

## PPTX 运动路径与偏移

独立样本 `motion-offsets.pptx` 只给相对布局的起点和增量。运行浏览器用例 `PPTX animation targets`，复制目标形状，导出 `motion-copy.pptx` 并重新导入。两个形状应沿相同的相对路径移动，副本的横纵坐标各增加 24 像素，动画目标分别指向原形状和副本。独立解包检查路径、旋转中心、相对角度、控制点类型和编辑模式。三个负对照分别改错终点、旋转中心和角度。

`motion-parent.pptx` 不写 `origin`，同时给出起点 (27%, 58%)、终点 (52.5%, 30%) 和矛盾的增量 (−5%, 10%)。用相同的编辑操作生成 `parent-copy.pptx`。原件与副本的中心分别为 (200, 240) 和 (224, 264)，幻灯片为 1280 × 720。复制后的两个对象应从同一点移到同一终点。解包时从页面大小和每个形状的实际位置独立计算中心，将它与直线偏移相加，误差上限为 0.000005 个页面宽度或高度。向量和路径需逐一相符。三个反例分别让副本使用旧路径、写入未换算的坐标和重新加入冲突增量。

在同一页面继续选中原形状和副本进行编组，刷新后导出 `parent-grouped.pptx`，再导入检查两个动画是否仍分别指向各自的子对象。独立检查器要求组合的内外坐标框一致，重算起点和终点，并用错误的子对象编号和重复换算后的终点作反例。

对于 `origin="layout"` 且无路径的动画，导出保留向量，并按 `to` 或 `from + by` 补等价直线。起点省略时按零偏移计算。重新导入时仅折叠与计算结果逐字相同的直线，防止编辑向量后旧路径覆盖新位置。已有路径优先。只在缺少路径且同时提供 `to` 和 `by` 时，Syntra 以明确终点 `to` 生成直线，导出省去冲突的增量，导入告警标明页码和形状。角度和中心单独保留，不对已有轨迹再执行一次旋转。字段定义见 [AnimateMotion](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.animatemotion?view=openxml-3.0.1) 和 [RotationCenter](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.rotationcenter?view=openxml-3.0.1)。

`vectors.pptx` 的矩形初始中心在页面宽高的 (20%, 50%)。第一次推进从 (17%, 54%) 移至 (32.5%, 25%)，第二次以终点为中心将宽高放大至 2 倍和 1.5 倍。对照 `moved_pivot` 仅改变旋转中心的横坐标，`offset_by` 以零偏移开始并采用相对增量，`inverted_y` 将终点翻到 (32.5%, 75%)。每段均须采到前后两段中间帧，并在 0.85 至 1.55 秒达到 94% 进度。汇总从逐帧像素边界重新计算轨迹，并对每份记录单独注入八种错误，结果见 `vector_controls`。

Impress 26.8.3.1 在仅有向量时保持原位，补等价路径后四个场景首次共采集 229 帧，补齐主题后复测采集 201 帧，两次全部通过。移动旋转中心不改变该直线的放映终点。纵向反例的最终中心从页面高度的 25% 变为 75%。每份记录的八种错误均被检出。此结果只覆盖已存轨迹的播放，仍需在 PowerPoint 检查旋转编辑和放映。

缺省 `origin` 按 `parent` 读入。微软的[运动路径实现说明](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/498c3cfa-652c-49b3-a82c-33fd94468af8)指出，空路径会占用时间却不移动。对只有向量的输入，以下换算和终点优先级是 Syntra 的导出策略，仍需 PowerPoint 实测。

顶层目标以幻灯片为父坐标系。导出时对 `from` 和 `to` 分别减去当前目标中心的横纵百分比，按千分之一个百分点取整，使用 `origin="layout"` 输出偏移和直线。`by` 保持相对值，起点省略时从目标中心开始。输入对象的父坐标和增量不变。`parent_motion_follows_edited_geometry_and_to_wins_over_by` 覆盖省略坐标系、非宽屏页面、导入后移动和旋转、负增量、越界拒绝、冲突告警及显式曲线。显式路径保持原样。

组合内的向量以最近一层组合的子坐标框为基准。绝对点按子坐标框的原点和尺寸还原位置，再减去对象中心。增量只按尺寸换算。两者都逐层应用缩放、翻转与旋转，最后折算成页面宽高的比例并取整。编组时仅转换直接换父级的对象，任何一步越界都不会留下部分改写。手工构造的正负 30° 旋转用例验证了两次旋转之间的非等比缩放。

`nested_parent` 和 `nested_by` 在两层组合内使用非零子坐标原点、90° 与 180° 旋转、水平与垂直翻转、非等比缩放。起终点应分别与下表中的 `parent_to` 和 `parent_by` 相同。导出、重读、再导出后，独立读取器从标准部件逐层计算实际坐标，并核对动画目标、直线和偏移。十个反例覆盖目标、原点、旋转、翻转、比例、向量与路径、第二页标记。

以下三份导出文件使用同一初始矩形，分别测量移动和缩放。Impress 26.8.3.1 共采集 162 帧，逐份复算并检出 24 个轨迹负对照。另有 8 个包级负对照覆盖坐标、起点、终点和冗余增量。

|样本|移动起点 → 终点（页面百分比）|移动达到 94%|缩放达到 94%|帧数|
|---|---|---|---|---|
|`parent_to`|(27, 58) → (52.5, 30)|1.246 秒|1.192 秒|59|
|`parent_by`|(20, 50) → (42.5, 70)|1.206 秒|1.189 秒|54|
|`motion_conflict`|(17, 54) → (52.5, 25)，按增量会到 (27, 70)|1.257 秒|1.230 秒|49|

## Impress 实际放映

在 Windows 交互测试桌面运行以下命令。十八组测试共全屏放映一百零三次。请保持桌面解锁并避免遮挡放映窗口。脚本在隔离实例的放映窗口测量矩形边界、颜色分布和帧时刻。可在 `playback` 后加 `--also` 和其他组名，复用同一隔离实例。每个文稿独立打开和关闭，任一失败仍使整批失败。

```powershell
foreach ($sample in 'vectors','parent_to','parent_by','motion_conflict','nested_parent','nested_by','push','timed_push','playback','dependency','cascade','repeat','join','trigger','fraction','limited','copies','grouped') {
    & "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$out/$sample.pptx" playback
    if ($LASTEXITCODE) { throw "Impress playback failed for $sample" }
}
& "$lo/python.exe" -B e2e/tests/impress_playback.py "$out"
if ($LASTEXITCODE) { throw 'Incomplete Impress playback evidence' }
```

汇总文件 `impress-playback.json` 记录一百零三份逐帧证据的摘要、读取器版本、帧数和判定。可单独重跑最后一条命令，在同一 Python 环境中重建对照文件并复核已有记录。

放映控制器逐次推进，先向右移动页面宽度的 40%，再以中心为基准将宽度放大至两倍、高度放大至 1.5 倍。每步标称 1.2 秒，必须观测到中间帧，并在 0.85 至 1.55 秒内达到至少 94% 进度。反例交换完整点击组，必须观察到先缩放的轨迹才算检出。启动失败、画面缺失或超时都算测试失败。查看 `playback-evidence.json` 和 `reversed-evidence.json` 中的版本、文件摘要、时间和边界。

依赖组只推进一次。样本输入为 `onEnd`。当来源为 `p:tn` 时，导出器写出 `end`，保留节点引用与 350 毫秒延迟。形状、页面事件不改写。检查位移、缩放的中间帧和终点，以及从位移达到 94% 到缩放达到 8% 的时间差。对照组仅将位移从 1.2 秒延长到 2.2 秒，三处时间点都应推迟 1 秒，容差 0.32 秒。反例将 `end` 换成 `begin`，必须观测到移动与缩放重叠。证据分别写入 `dependency-evidence.json`、`stretched-evidence.json` 和 `early-evidence.json`。同组的应用版本、文件摘要和结果须匹配本次运行。

三级依赖组使用重新导入并导出的 `cascade.pptx`。单次推进后，红色矩形先移动再缩放。缩放结束 250 毫秒后，蓝色标记在 800 毫秒内向右移动页面宽度的 10%。`long_scale` 仅将中间的缩放延长 1 秒，位移终点和缩放起点应保持不变，缩放终点和蓝色标记的起止时间都应推迟 1 秒，容差 0.32 秒。`bypass` 将末级引用由 60 改为 50，必须观测到蓝色标记在缩放期间提前移动。独立部件检查还会分别破坏末级节点引用、延迟、目标形状和持续时间。

重复组从 `before-delete.pptx` 导入两个对象和四个效果。删除排在前面的蓝色对象，同时删除它的位移和依赖该位移的红色淡入。导出 `repeat.pptx` 后，红色矩形应先移动两轮，再按结束条件缩放。检查每轮中间帧、回到起点的次数、最终位移和缩放时刻。`third_pass` 多一轮，`single_pass` 少一轮，三处时间点相对两轮基准分别推迟和提前 1.2 秒，容差 0.32 秒。只有观测到完整的一轮和随后缩放才接受缺轮反例。

汇合组 `join.pptx` 让红蓝矩形同时移动 1.2 秒和 0.8 秒，红色缩放等待并行容器结束，再延迟 350 毫秒。`long_red` 与 `long_blue` 分别只延长一支至 2.2 秒。两次缩放都应推迟 1 秒，未调整的一支须按原定时间结束。`early_join` 把容器结束改为开始，必须看到缩放提前 1.2 秒。汇总脚本另将容器引用逐一替换成单支引用，两者都必须被拒绝。

浏览器用 `-Grep 'PPTX animation targets'` 导入 `external-rich.pptx`，切换主题、为图片添加淡入，删除前面的动画形状，检查保存、重载和重新导入后的目标。切换到 Midnight 后，两段文字均从 Georgia 改用 Aptos Display。第一段的主题色从 `#336699` 变为 `#38BDF8`，第二段继承段落的 `tx1`，由母版映射到 `dk1`，从 `#112233` 变为 `#020617`。汇总检查追踪母版的主题关系，读取段落字体标记、两段颜色来源、图片编号和时序。反例分别篡改主题色、段落颜色和图片目标编号。

### 转场和换页条件

`transitions.pptx` 含一页仅指定换页条件的样本、[标准转场](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.transition?view=openxml-3.0.1)的 21 种效果和 [Office 2010 的翻转](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.office2010.powerpoint.fliptransition?view=openxml-3.0.1)。独立检查器逐页核对效果及其参数，分别检查速度、[精确时长](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-pptx/9032bdb2-b273-470b-8ac4-c98a8c944494)、允许点击和自动换页时间。未指定自动换页和计时为零有不同含义。检查翻转时还要确认扩展命名空间和回退分支的换页设置。加上二维转场、翻转和缩放等 46 份双页文稿，共 60 个 `PPTX.TRANSITION.*` 负对照。嵌入的 WAV 及其播放条件另见[转场声音](#转场声音)。

`PPTX animation targets` 浏览器用例读入外部样本中的淡入，改成右上方覆盖，再取消视觉效果并保留定时换页，最后保存为纵向向内拆分。检查重载与重新上传后的方向、1,250 毫秒时长、慢速档、禁止点击和 4,200 毫秒自动换页。汇总阶段直接读取浏览器导出的 `group-copy.pptx`，篡改自动换页时间或拆分方向都必须被拒绝。

运行 `pages` 时还会在 Impress 里实际打开上述三份文件，读取 27 页的换页方式、间隔、效果类型、子类型、方向和时长。对照脚本复算定时值、是否有视觉效果和指定的精确时长，将逐页差异写入 `page-evidence.json` 的 `transitions` 字段。该检查不能证明不同视觉效果的轨迹或方向一致。26.8.3.1 中，第 2 至 23 页的换页时间均由 3,900 毫秒变为 3,000 毫秒。第 5 页的翻转效果类型为 0。22 页的 725 毫秒效果时长均保留。26.2.7.3 在两次批次中都先完成相同的 27 页模型观察，逐页校验得到相同的 22 处页面差异。后续图片背景文件关闭时断连，两个批次均未通过整体验收。

放映样本的第一页为红底，第二页为蓝底，各有一条居中的白色竖线，宽度为页宽的 5%。水平移动和计时样本每帧在页面中线上采 500 个点，记录各色所占比例和中心位置。换页前后分别确认当前页为第一、第二页。比较蓝色在红蓝总面积中的比例，2% 和 99% 为起止判据，变化期间前后半程都要观测到中间帧。汇总时从原始帧重新计算并检查缺页、错误速度、方向颠倒、标线错位、缺失中间帧、提前结束等负例。

- `push` 和 `quick_push` 只改变精确时长，分别为 1,600 和 800 毫秒。新页从左侧进入，两页标线随画面右移。到达终点的时间差应为 0.8 秒，容差 0.28 秒。`right_push` 要求相反方向的轨迹。`wipe` 由右向左揭开第二页，标线应保持居中。
- `cover` 和 `pull` 使用同样的 1,600 毫秒时长和 `dir="l"`。覆盖时，第一页的标线在前半程静止，第二页的标线在后半程跟随画面。移出时，第一页的标线在前半程移动，第二页的标线在后半程居中。`right_cover` 与 `right_pull` 只将方向改为 `r`。四个场景各另测两页同时移动、两页均静止的错误。四次放映共 278 帧，蓝色达到 99% 的时间分别为 1.646、1.669、1.646、1.669 秒。
- 分别记录红蓝色中心和新页出现的一侧。对照 [ECMA-376 第一部分](https://ecma-international.org/publications-and-standards/standards/ecma-376/) §19.5.32、§19.5.58、§19.5.59 的示意图，`l` 向左移动，新页从右显露。Impress 26.8.3.1 对覆盖、移出和推入的结果相反，`l` 从左显露，`r` 从右显露。示意图允许具体实现有所差异。保留原始 XML 方向，按 `direction_differences` 单列与示意图的差异，时长通过不能证明方向一致。首次 `pull` 记录于本次 `office-cover` 目录，0.180 秒时蓝色中心已在页面宽度的 5.1%。第二轮加入反向对照，检查同一效果更换方向时轨迹必须反转。
- `timed_push` 在第一页写入无黑场的直接切换，禁用点击，4 秒后自动换页。`later_push` 只将计时改为 5.2 秒。两次均不发送输入，换页开始和结束时刻均应推迟 1.2 秒，容差 0.3 秒。另从 UNO 读回毫秒数，防止时间容差掩盖小数秒丢失，发现差异时写入 `timer_precision_loss` 并返回非零状态。Impress 26.8.3.1 对没有效果子节点的换页设置读出手动换页，加入 `p:cut` 后可保留计时。
- `click_disabled` 使用与 `timed_push` 逐字节相同的文件，在自动换页前向放映窗口发送一次鼠标点击。`click_enabled` 仅将 `advClick` 改为 1。前者应等待计时，后者应立即换页。Impress 26.8.3.1 中两者均立即换页，汇总记录为 `advanced_despite_click_disabled`。5.2 秒的计时也被读成了 5 秒。汇总从启动时刻复算相对延迟，单独比较文件设定值与实际导入值。即使画面时间与导入值吻合，丢失毫秒仍算失败。四个计时样本均另测首帧晚于采样开始，两个点击样本另测缺失点击记录。转场还要分开验证推进返回、请求截图、采集完成与颜色分析完成的顺序。改坏任意一个时刻必须拒绝。

单独复测四个计时场景时，将 `timed_push.pptx` 放进新的 `$shows` 目录。复核保留每次采集的原始记录，出现时序差异时汇总返回 2。缺场景或中途断连仍按未完成处理。

```powershell
& "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$shows/timed_push.pptx" playback
& "$lo/python.exe" -B e2e/tests/impress_playback.py $shows --timers
```

每份 `*-evidence.json` 的 `windows` 记录首次越过 2% 和达到 99% 时的帧号、比例、上次与本次采集时刻、等待下一次请求的时间、截图和分析耗时。先保存窗口再判时，超限仍可复查。独立回放从每帧颜色和时刻重建两个窗口，改动任何一个窗口的帧号都必须失败。

四组计时均从进入采样函数开始，使用 `perf_counter`。26.2.7.3 自带的 Python 在 Windows 上用 15.625 毫秒精度的 `GetTickCount64` 实现 `monotonic`，曾让相邻截图得到相同的时间戳。改用高精度计时后仍要求严格递增。`probes` 保存每轮枚举窗口前后的时刻及每个候选窗口的截图、分析时刻和颜色分布。离线回放逐一排除未命中的窗口，从首次符合红底白条的位置重建 `first_visible`，并复算至运动开始的间隔 `visible_to_motion`。计时门槛仍包含启动开销。

|Windows 实际放映|总帧数|4 秒首屏 / 运动开始（秒）|5.2 秒首屏 / 运动开始（秒）|禁用 / 允许点击后检测到运动（秒）|
|---|---:|---|---|---|
|26.2.7.3|362|0.259 / 4.455|0.384 / 5.476|0.328 / 0.293|
|26.8.3.1|413|0.231 / 4.488|0.361 / 5.548|0.326 / 0.301|

两个版本均在同一进程连续放完四个场景并正常退出。每版检出 66 项篡改，含重复时间戳、迟报窗口枚举结束、伪造更早的首屏和擦除首屏白条。两版均把 5,200 毫秒导入为 5,000 毫秒，禁止点击后仍能点击换页。`impress-timers.json` 各有两项差异，复核返回 2。

此前 26.8.3.1 并行打印时，4 秒和 5.2 秒样本的运动开始时刻曾达 4.622 和 6.042 秒，首屏可见分别为 0.368 和 0.833 秒。旧记录没有首屏前的分段耗时。本轮同时启动两版页面检查与命令行打印，26.8.3.1 完成 466 帧采样和 66 项篡改检查。首屏分别在 0.258 和 0.413 秒出现，均经过两轮探测，两轮窗口枚举共用 0.106 和 0.195 秒，运动分别在 4.463 和 5.572 秒开始。此次没有复现旧超时。

扩充二维样本前实际放映 68 个场景，包含 23 个转场场景的 1,653 帧和 243 项原始记录篡改检查。按输入摘要与同一读者版本复核，59 项满足时序判据。未通过的 9 项包括 6 项组合子对象提前换页、计时精度丢失、禁用点击仍换页、菱形出现黑色背景。另有 3 项重启残影、11 项方向差异和 1 项形状差异。各类结果有交集，汇总返回 2。此处计时通过的分子不能用作完整支持数。

补齐主题后的复测保持上述判据。`rounded` 首轮记录 79 帧后丢失矩形，`copies` 首轮第二段在 1.994 秒达到 8%，超过 1.976 秒上限。两项单独复测通过，首次记录见该轮输出的 `first-fraction` 和 `first-copy` 目录。

#### 二维转场与渲染设置

每次 `playback` 启动前重置各组同名的 `.session.jsonl`。按组保留原始帧、文稿和该文件。日志记录整批预期场景、关闭文稿前后的进程状态、原始帧文件的 SHA-256 和退出状态。离线复验按顺序逐一检查所有场景的关闭记录，核对本组各份帧文件的摘要，并要求同一应用正常退出。缺失、重复、混用其他场次、进程提前退出或未回收均为采集失败。只有成功结束的会话才能报告效果差异。未记录关闭过程的旧档案需要重新采集。

运行 `slide_transitions` 生成的双页样本都经过导出、重新导入与再次导出。放映前解包对照 `push.pptx`，核对第二页效果节点。纵向对照还允许两页白条按固定坐标改为横向，其余部件须完全一致。CI 运行 `python tests/office/test_transition_masks.py "$out"`，用独立构造的逐行展开画面验证轴向、方向、速度和损坏记录，实际放映另在 Windows 执行。

[二维采样](../../e2e/tests/transition_masks.py)每帧在同一次截图内读取 64 × 36 个点，保留颜色网格和时间。对于固定白条的样本，通过条件要求其余各点只从红变蓝。分别核对展开顺序、四个中间阶段、逐帧几何误差和各点首次显蓝的时间。常规几何误差上限为 4%。时间拟合以各点应显露的进度为自变量，时长要求 1.6 ± 0.24 秒，95 分位残差小于 0.18 秒。圆形用长边等比缩放和 [Impress 半径规则](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/slideshow/source/engine/transitions/ellipsewipe.cxx#L28-L45)。百叶窗按 6 条、棋盘按每边 10 格核对。此处验证具体轨迹，不推断其他读者必须采用相同分格。调换空间位置但保持每帧颜色总量、覆盖白条、缺色或回退一帧均应判失败。

**溶解与随机转场**

在空目录中保留两次独立录制，使用同一版本、窗口模式和渲染设置。两次都从同一批导出件复制，复核器会重新计算文件哈希，检查会话和原始帧。以下命令中每轮的离线复验若报告已识别的播放差异会返回 2，原始帧不足或校验失败须另行检查。

```powershell
foreach ($run in 'first','second') {
    $dest = New-Item -ItemType Directory "$out/$run" -ErrorAction Stop
    Copy-Item "$out/push.pptx","$out/dissolve.pptx","$out/random.pptx" -Destination $dest.FullName
    & "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$dest/dissolve.pptx" playback --windowed --also random
    if ($LASTEXITCODE) { throw 'Incomplete transition capture' }
    & "$lo/python.exe" -B e2e/tests/impress_playback.py $dest.FullName --windowed --masks dissolve random
    if ($LASTEXITCODE -notin 0,2) { throw 'Invalid transition evidence' }
}
& "$lo/python.exe" -B e2e/tests/impress_playback.py "$out/first" --windowed --compare-random "$out/second"
```

溶解要求白条保持原位、色块分散、逐步覆盖整页。复验逐帧统计从蓝变红的点数。Impress 的回退分支还要求按 16 列方块分布，上下各半行，内部每块 4 × 4 个采样点同色。篡改单个点、冻结中段、用整行擦除替代分散显色均会失败。

[随机转场](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.randomtransition?view=openxml-3.0.1)由放映器选择具体效果。单次复验区分固定白条逐点展开、水平推入、覆盖、移出和均匀淡化。跨次复验从原始画面重新识别类别，类别或水平移动方向不同可直接确认出现不同图案。两次均为固定白条展开时，分别在蓝色覆盖约 25%、50%、75% 时取帧，统计两次画面中红蓝互换的点数，取两个方向较小值，消除同一图案进度不同带来的单向变化。至少两个阶段各有 108 个点互换才记录不同图案。相同图案返回 `inconclusive`（退出码 2），同一会话被重复使用则拒绝。该比较不判定随机分布是否均匀。

窗口实测使用同一批导出文件，每版两轮。Impress 26.2.7.3 的随机图案在三个阶段分别互换 518、525、302 个点，26.8.3.1 分别互换 303、469、320 个点。四次溶解均出现 `dissolve_tiles_reverted`，每次有 19 至 30 帧的局部色块回退，末次跳变前蓝色只占 50.6% 至 53.9%。8 份记录与独立读取器及 SDK 检查的文件哈希一致，120 次篡改均被拒绝。

**随机转场的水平移动与淡化对照**

```powershell
& "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$out/push_r.pptx" playback --windowed --also cover_l cover_r pull_l pull_r fade
if ($LASTEXITCODE) { throw 'Incomplete motion capture' }
& "$lo/python.exe" -B e2e/tests/impress_playback.py "$out" --windowed --masks push_r cover_l cover_r pull_l pull_r fade
```

逐件检查导出包、方向、时长和导入属性，再隐藏效果名与导入类型，用随机转场识别器对同一组画面盲测。水平移动按每格八个偏移量生成候选位置，逐帧核对全部 36 行，要求整段只有一种运动方式和一个进入方向符合。推入要求两页一起移动，覆盖只移动新页，移出只移动旧页。黑色列只允许位于页缝，并单独报告差异。淡化沿用逐像素颜色路径与时长检查。仅凭贯穿全高的竖白条无法区分纵向平移与同方向擦除。

Impress 26.2.7.3 与 26.8.3.1 窗口模式各放映六份指定效果的文稿，盲测均识别出相同类别和实际方向。这些是指定效果的对照，随机放映实际选中的图案仍以各次记录为准。12 份样本记录与独立读取器及 SDK 验证的文件哈希一致，166 个反例均被拒绝。两个版本的移动方向均与标准示意图的预期相反，淡化首个中间帧分别在 607、528 毫秒处，已完成约 20%、21%。26.8 在 `push_r` 和 `cover_l` 各采到一帧黑缝，报告为 `black_page_seam`。

**纵向移动与擦除对照**

在两页中央各放一根贯穿全宽的白条，顶边为 492，高为 96，页面高度为 1,080。八份文稿分别指定向上或向下推入、覆盖、移出、擦除。检查器核对两页标记，任一页偏移一个 EMU 都须失败。

```powershell
& "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$out/push_u.pptx" playback --windowed --also push_d cover_u cover_d pull_u pull_d wipe_u wipe_d
if ($LASTEXITCODE) { throw 'Incomplete vertical capture' }
& "$lo/python.exe" -B e2e/tests/impress_playback.py "$out" --windowed --masks push_u push_d cover_u cover_d pull_u pull_d wipe_u wipe_d
```

[位移检查](../../e2e/tests/transition_slides.py)沿高度拟合 36 个采样位置，同时检查每行全部 64 点。擦除时两条标记都固定，推入时两条都随页面移动，覆盖只移动新页，移出只移动旧页。逐件核对指定效果后，隐藏效果名称和导入参数，再从帧中识别方向及运动类型。合成对照会交换上下方向、在擦除和平移之间替换效果，以及同步篡改原始颜色和白条分类。

仅按网格检查时，Impress 26.2.7.3 和 26.8.3.1 的 16 份窗口放映记录都识别出了正确方向及运动类型。16 份文件的哈希与独立读取器和 SDK 检查一致，220 次证据篡改全部被拒绝。26.2 在向下覆盖采到 3 帧黑缝，在向上移出采到 1 帧。26.8 在向下推入采到 2 帧黑缝。三份记录均报告 `black_page_seam`，离线复验返回 2，其余 13 份通过。这些计数只反映网格命中情况，后续复验还检查网格点之间的像素。

**页缝原生像素复核**

用同一批导出件运行两版 Impress。以下命令需要独立的输出目录，保留每件文稿的逐帧和会话记录。

```powershell
$cases = 'push_r','cover_l','cover_r','pull_l','pull_r','push_d','cover_u','cover_d','pull_u','pull_d','wipe_u','wipe_d'
& "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$out/push_u.pptx" playback --windowed --also @cases
if ($LASTEXITCODE) { throw 'Incomplete native scan' }
& "$lo/python.exe" -B e2e/tests/impress_playback.py "$out" --windowed --masks push_u @cases
```

每帧只复制一次窗口画面。在同一张冻结位图上用 9 个点检查颜色顺序和上下方向，按 [GetDIBits](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/nf-wingdi-getdibits) 要求先取消选入，再按自上而下的顺序读取。除了 64 × 36 的颜色网格，还沿运动方向扫描穿过页面中心的一条线，检查区间从第一个网格中心到最后一个网格中心，首尾各多读取一个像素以核对邻点。离线逐点核对与网格相交的颜色，记录黑线的位置、相邻颜色和是否落在网格上。该检查不能推断中心线以外整条边缘的连续性。

只有位于新旧页面交界的单个黑像素会归入 `black_page_seam`。离线报告在 `native_seams` 中列出这些帧，保留原网格的 `seams` 供对照。页面内部黑点、加宽黑缝、扫描缺失、窗口尺寸变化和原生像素与网格不符均会导致校验失败。

逐点调用 GetPixel 的试验中，26.2 的向左覆盖和向上擦除缺少足够的中间进度。26.8 的向右推入未通过起止时间检查，向下擦除没有通过采样时钟检查。四项失败都保留在原试验中。改用整帧批量读取后，复测仍要求覆盖四个进度区间、至少 10 个不同的中间位置，采样间隔须小于 350 毫秒。检查结果以第二条命令生成的 `impress-masks.json` 为准，第一条命令生成的单件记录只判定网格可见的黑缝。

26.8.3.1 的批量读取复测完成 13 项，共 500 帧。原生扫描在 7 项中检出 161 帧黑缝，网格仅检出其中 3 帧。154 帧的黑线紧邻红蓝两色，另外 7 帧有一侧紧邻白色标记。26.2.7.3 批量读取首轮的向上推入在 1.732 秒才首次见蓝，采样结束时仍有旧页残留。向右推入在 0.463 秒才出现有效移动，超出 0.4 秒限制。保留这两项时序失败，不用其他轮次的帧补齐。26.2 第二轮的 13 项均完成采集，但向上推入在 1.610 秒处的黑线落在扫描起点，缺少上侧邻点。上述试验均早于增加首尾邻点的改动，不作为当前扫描格式的验收记录。

加上首尾邻点后重新录制，两版都通过了采样时间和方向识别检查。水平方向与标准示意图的差异仍单独记录。下表按同一帧比较两种取样方式。耗时为从截取窗口到完成像素分析的中位数，未包含发起截图前的等待。

|Impress 版本|帧数|原生扫描检出黑缝|网格检出黑缝|分析耗时|
|---|---:|---:|---:|---:|
|26.2.7.3|595|183|6|17.91 毫秒|
|26.8.3.1|590|176|2|18.21 毫秒|

两版均在 `push_u`、`push_d`、`push_r`、`cover_l`、`cover_d`、`pull_r` 和 `pull_u` 记录到一像素黑缝，离线复验均返回 2。359 帧里有 342 帧紧邻红蓝两色，17 帧的一侧为白条。两版的擦除对照均未检出。26 份记录与独立读取器和 SDK 的文件哈希一致，504 次证据篡改都被拒绝。这个对照能够确认截图中的黑缝，尚无法区分放映器绘制与窗口合成的影响。

**矩形缩放与新闻快闪**

`zoom_in.pptx`、`zoom_out.pptx` 和 `newsflash.pptx` 使用同一对带白条的红蓝页面。逐页核对方向、效果和 1,600 毫秒时长。独立读取器必须拒绝方向互换和快闪被替换为缩放。复跑命令如下。

```powershell
& "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$out/zoom_in.pptx" playback --also zoom_out newsflash
if ($LASTEXITCODE) { throw 'Incomplete zoom capture' }
& "$lo/python.exe" -B e2e/tests/impress_playback.py "$out" --masks zoom_in zoom_out newsflash
```

窗口模式在两条命令中都加 `--windowed`。按[矩形缩放说明](https://learn.microsoft.com/en-nz/dotnet/api/documentformat.openxml.presentation.zoomtransition?view=openxml-2.8.0)，参考模型取中心矩形，暂按 out 从中心向外揭示、in 从边缘向内揭示。按[快闪说明](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.newsflashtransition?view=openxml-3.0.1)，参考模型让蓝页逆时针旋转放大，逐帧估算白条角度并复查页内外颜色。这两个模型已通过独立合成轨迹和反例测试，仍需 PowerPoint 实测校准。

Impress 26.2.7.3、26.8.3.1 窗口放映中，两个缩放方向都导入为 43/0，均在 80 毫秒内采到完整蓝页，中间未采到矩形展开。快闪导入为 43/114，黑底上先看到红页旋转缩小，再看到蓝页旋转放大。与 [Impress 导入映射](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/oox/source/ppt/slidetransition.cxx#L378-L397) 对照，离线复核分别记录 `cut_instead_of_zoom` 和 `outgoing_spin_before_newsflash`，退出码为 2。26.8.3.1 全屏复测也出现这两种差异，快闪在 603 毫秒处还采到一帧全白，660 毫秒处已是黑底红页。三组共 9 份记录均与独立读取器和 SDK 验证的样本哈希一致，133 次篡改均被拒绝。白条具有半圈对称性，快闪差异分支只报告相邻采样间可见的角度变化量，无法据此确定完整圈数或旋转方向。

**左右翻转与淡化对照**

`flip_l.pptx` 与 `flip_r.pptx` 用 [p14:flip](https://learn.microsoft.com/en-us/openspecs/office_standards/ms-pptx/02b192a9-284c-40e5-aa3c-a89c5f6f66cc) 指定左右翻转，回退分支为 `p:fade`。`fade.pptx` 直接指定淡化，三份均为慢速、1,600 毫秒。逐部件对照 `push.pptx` 时，翻转文稿只允许以含两个分支的完整节点替换原转场。独立读取器另检查命名空间、方向、回退效果和计时，调换方向或把淡化改成切页必须失败。

```powershell
& "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$out/flip_l.pptx" playback --also flip_r fade
if ($LASTEXITCODE) { throw 'Incomplete flip capture' }
& "$lo/python.exe" -B e2e/tests/impress_playback.py "$out" --masks flip_l flip_r fade
```

窗口模式在两条命令中都加 `--windowed`。每帧保留 64 × 36 格的 BGR 原值及颜色分类，复验先重算分类。翻转参考采用绕垂直中轴旋转的页面，按投影宽度反算角度，检查两面的透视方向、白条压缩、经过侧面及重新展开的时序。此参考由合成画面验证，仍需核对 PowerPoint 实际轨迹。Impress 只有在导入类型和子类型均为 0、时长仍为 1,600 毫秒且 0.2 秒内从红页直接变为蓝页并保持时才报告 `cut_instead_of_flip`。保留最后红帧与首个蓝帧时间，不能由采样推出切换耗时为零。

淡化要求固定白条和其余格点同步混色，检查三个颜色通道和至少 12 个不同的中间色阶。拟合时长与起始延迟分别判定。首个混合色晚于 0.4 秒或进度超过 12% 记为 `late_fade_start`。仅在红页与首个混合色之间出现单帧纯白、相邻两帧跨度小于 0.2 秒时单列 `white_before_fade`，连续全白或中途闪白均拒绝。以上差异均不计通过。首轮 26.8 全屏在 0.623 秒采到一帧纯白，最初因颜色异常失败，原记录保留。

三轮使用相同的双页文稿。采集输入与独立读取器、Open XML SDK 校验过的文件逐件核对 SHA-256。各轮使用一个进程，连续放映三份、关闭并正常退出，各检出 37 个反例。表中翻转区间为发出推进指令后，最后一帧红页至第一帧蓝页的毫秒数。

|Impress|方式|总帧数|向左翻转区间（毫秒）|向右翻转区间（毫秒）|淡化首个混合色（秒 / 进度）|拟合时长（秒）|
|---|---|---:|---|---|---|---:|
|26.2.7.3|窗口|106|24.2–116.1|19.7–88.9|0.551 / 23.0%|1.617|
|26.8.3.1|窗口|133|12.5–70.6|12.0–72.1|0.493 / 20.1%|1.590|
|26.8.3.1|全屏|172|8.0–53.7|6.6–51.0|0.987 / 20.1%|1.600|

两种翻转导入后类型与子类型均为 0，淡化为 37 和 101，时长均为 1,600 毫秒。翻转采到直接切页，未出现回退分支指定的淡化。三轮淡化均缺少初期色阶，全屏复测未再次观察到白帧。各轮汇总均为 `playback_difference`，返回 2。

**斜向条纹与整页滑入**

[条纹转场](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.stripstransition)按错开的条带擦入新页。四份文稿只改变 `p:strips` 的方向。参考轨迹采用 12 条水平带，每条比上一条晚一个带宽的时间展开，逐点校验阶梯边界。条数属于本测试的选择，仍需用 PowerPoint 实测。四个方向分别用独立构造的条带和整页滑入验证，方向互换必须失败。

```powershell
$extra = 'strips_ld','strips_lu','strips_ru'
& "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$out/strips_rd.pptx" playback --also @extra
if ($LASTEXITCODE) { throw 'Incomplete transition capture' }
& "$lo/python.exe" -B e2e/tests/impress_playback.py "$out" --masks strips_rd @extra
```

Impress 26.8.3.1 [将条纹映射为滑入](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/oox/source/ppt/slidetransition.cxx#L426-L429)，从[指定方向的对角](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/oox/source/ppt/slidetransition.cxx#L202-L223)移入整页。检查器要求矩形两边和移动白条对应同一进度，旧页未覆盖部分保持原色。只记录完整前沿上的单行或单列黑缝，内部黑点一律拒绝。四份均报告 `corner_slide_instead_of_strips`，离线检查返回 2。

**连续开档和窗口放映**

在同一组文稿上可独立执行窗口放映。使用只读预览打开副本，启动 Impress 窗口放映，通过控制器推进页面，核对首帧、实际换页、帧序列和时长。此选项限于单独指定的二维转场。必须在同一进程内完成所选文稿，窗口记录独立保存在 `windowed` 目录。全屏仍为默认方式，两种模式不互相替代。

```powershell
$extra = 'strips_ld','strips_lu','strips_ru'
& "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$out/strips_rd.pptx" playback --windowed --also @extra
if ($LASTEXITCODE) { throw 'Incomplete windowed capture' }
& "$lo/python.exe" -B e2e/tests/impress_playback.py "$out" --windowed --masks strips_rd @extra
```

|Impress|方式|窗口像素|帧数|拟合时长（秒）|含黑缝的帧数|每份关闭耗时（毫秒）|
|---|---|---|---:|---|---:|---|
|26.2.7.3|预览窗口|3440 × 1369|191|1.597 至 1.611|4|31 至 63|
|26.8.3.1|预览窗口|3440 × 1369|187|1.602 至 1.606|3|27 至 31|
|26.8.3.1|全屏|2561 × 1081|207|1.595 至 1.604|5|49 至 59|

三批各自连续开关四份文件并正常退出，每批检出 64 个反例，包括镜像、移动白条、局部黑点和丢失或改变窗口尺寸。将窗口记录移至全屏目录、仅改变会话模式、仅改变帧文件模式并更新摘要、移除模式标记和混合不同会话五种对照都被拒绝。

26.8 窗口放映初次复验在左下方向的第 27 行边缘出现黑缝，按理想网格推算，矩形与白条的位移区间相差 0.011 个采样格。该批未记录尺寸，仍按失败处理。复测逐帧记录客户区宽高，按实际取整的像素中心还原位置，要求尺寸固定，矩形与白条的边界误差不超过一个原生像素。两批窗口实测最大间隙均约为 0.011 像素。全屏批次间隙为零。另用相同的 49 列、27 行和一行黑缝构造样本，整体移动黑缝一行必须失败。

**26.2.7.3 关闭故障的对照**

|开档方式|全屏放映|窗口放映|
|---|---|---|
|普通只读|首份采样完成，关闭时断连|首份采样完成，关闭时断连|
|只读预览|四份都能关闭，均未在两秒内取得有效的首张放映状态|连续放完四份并正常退出|

保持窗口放映只去掉预览开档，首份采样完成后在 40.297 秒进入关闭，44.422 秒已断连。预览开档搭配全屏时显式激活窗口和设置焦点也未取得有效的首张放映状态。普通开档下，禁用 OpenGL、放映后隐藏窗口并解除布局锁、保留默认布局、额外打开隐藏空文稿都未能避免断连。默认两次和禁用 OpenGL 一次的异常码均为 0，异常线程栈中均出现 `vclplug_winlo.dll+0x629b6`，尚不能确定原始异常位置。仅对测试进程[关闭 Windows 辅助功能桥](https://github.com/LibreOffice/core/blob/08dfbf04dcac895fc3a8d30dbf5a00de1b9dda5e/vcl/win/window/salframe.cxx#L5069-L5077)后，转储中已无 `winaccessibility.dll` 和 `UAccCOM.dll`，关闭时仍失去连接。此设置未加入测试脚本。

进一步对照中，26.2.7.3 只打开 `strips_rd` 并读取页数，跳过放映，仍在关闭时失去连接。将 `timed_push` 放在首位也在该文稿完成放映后断开。使用可编辑副本、仅查看模式、延后 8 秒关闭或派发 `.uno:CloseDoc` 均未解决。仅查看模式的记录在 39.563 秒进入关闭，43.703 秒报告失败，缺少关闭完成事件。加 `--invisible` 时仍采到放映画面，随后收到控制器拒绝关闭。用失败的记录替换 26.8 正常记录、删除最终回收事件、删除同批另一份文稿的关闭事件、修改帧摘要四种对照，复验均返回 1 并将汇总保留为 `incomplete`。

此前的 11 份样本共 578 帧。拆分的横纵轴与向内向外四项拟合时长为 1.586 至 1.604 秒，横纵百叶窗为 1.579 与 1.582 秒，横纵棋盘为 1.588 与 1.583 秒。早期横向棋盘有一帧蓝点从 2,124 降至 342，随后恢复。该记录未通过，正式导出样本复测通过。

新增 10 份双页样本。楔形从正上方向两侧展开，按归一化坐标计算角度。[滚轮](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.wheeltransition?view=openxml-3.0.1)按画面实际宽高计算顺时针角度，分别核对 1、2、3、4、8 根辐条。梳齿用约四分之一进度的画面推断齿数和进入方向，逐行或逐列检查交替平移、接缝位置和白条位置。横纵两向均观察到 24 齿。随机条纹要求每条颜色一致，至少 12 个不同的显露时刻，按空间顺序统计的相邻显露时间至少有三分之一形成局部极值。以显露次序拟合时长，允许抽样波动，要求 1.6 ± 0.36 秒，95 分位残差低于 0.32 秒。该检查能排除直线擦除和中心拆分，无法证明随机数分布。

单独验收这 10 份时，在新生成的样本目录运行以下命令。`--masks` 只写 `impress-masks.json`，不覆盖整套放映的汇总。每份核对包摘要、原始网格和时间戳，重新执行至少 11 项篡改检查。已识别的放映差异使离线命令返回 2，证据缺失或其他异常直接报错。

```powershell
$extra = 'wheel_1','wheel_2','wheel_3','wheel_4','wheel_8','randomBar_horz','randomBar_vert','comb_horz','comb_vert'
& "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$out/wedge.pptx" playback --also @extra
if ($LASTEXITCODE) { throw 'Incomplete transition capture' }
& "$lo/python.exe" -B e2e/tests/impress_playback.py "$out" --masks wedge @extra
```

前三轮均观察到三辐滚轮起始边缘的两个闪点，零起点坐标为 (29, 19) 和 (3, 34)。四辐滚轮有两轮在 1.618 秒和 1.659 秒短暂呈左蓝右红，下一帧恢复全蓝。纵向随机条纹各有 17、10 和 19 个可见列显蓝后退回红色。梳齿交界偶见一格宽的黑缝。仅在 Impress 把这些轨迹单列为差异，保留发生时间，其他读者遇到同样现象仍会失败。原始画面不足以区分采集和渲染原因。

Impress 26.8.3.1 同一实例连续放映 21 项，保留 1,439 帧。新增 10 项共 683 帧，110 个篡改反例均被拒绝。楔形、1 辐、2 辐、8 辐滚轮和横向随机条纹通过。两向梳齿、纵向随机条纹和 3 辐、4 辐滚轮共 5 项有上述差异，汇总返回 2。8 辐滚轮有 64 个采样点落在对角边界上，判到起始或终点会影响拟合。全部点拟合为 1.487 秒，仅取内部点为 1.590 秒。两种时长都要通过，且边界点只允许在起始或末尾 0.18 秒内显蓝。

原有 11 项中 7 项通过。另 4 项未通过严格判据，另起实例复测，保留两轮记录。

|效果|连续放映|单独复测|
|---|---|---|
|横向百叶窗|0.155 秒，第 18、24 行先显蓝，几何误差 5.56%|0.702 秒，第 20、26 行先显蓝，误差相同|
|横向棋盘|1.652 秒，蓝点从 2,088 降至 342|1.662 秒，从 2,124 降至 342|
|菱形|黑底，1.196 秒有 4 点颜色未识别|黑底，1.024 秒有 1 点未识别|
|十字|1.655 秒，蓝点从 2,160 降至 1,620|仍为四框，未复现回退|

**边界和末帧的判定**

- 横向百叶窗另取同一冻结画面四分之一宽度处的纵线，逐像素记录颜色。用中段画面的六个起点固定分界，每帧校验各段的蓝色前缀、红色后缀、运动方向和整个网格的对应行。展开时六段的蓝色长度最多可相差 1 像素，速度按每段中每个像素的首次显蓝时间拟合。缺少扫描线、网格与实测颜色矛盾或网格之间出现孔洞均拒绝。旧网格误差继续随报告输出。
- 菱形首次加测时，在 0.878 秒见到 4 个灰点，颜色均为 `#636363`。四点都位于白条范围内，沿横纵轴朝中心两像素为白色，向外两像素为黑色。只在已判为菱形黑底的帧中，检查边缘点及四个邻点的原始颜色。灰点须三通道相等且位于白条，暗蓝点须位于蓝色区域，两者都要求内外颜色与位置相符。缺邻点、读像素失败或通道不符仍拒绝。旧记录缺原始颜色，不能据此改判。
- 横向棋盘末尾有时仅保留最左半格或一格，蓝点为 342。十字有时缺右上四分之一，蓝点为 1,620。四辐滚轮有时仅余左半页，蓝点为 1,080。三个特征均需逐点匹配，前一帧蓝色覆盖超过 95%，下一帧完全恢复，只出现一次且发生在 1.45 至 1.90 秒间。满足这些条件会报告 `last_frame_reverted`，保留前后时刻和蓝点数量，返回非零。其他回退仍直接失败。

**同一批样本的渲染对照**

已有默认设置的原始帧时，第一条命令在新配置下仅为子进程设置 `SAL_DISABLEGL=1` 并放映同一批次的十份文件。第二条离线复核两组记录。只要有差异，返回 2。不要把禁用 OpenGL 后的结果替换到默认记录中。

```powershell
& "$lo/python.exe" -B e2e/tests/check-transition-renderers.py $out --soffice "$lo/soffice.exe"
& "$lo/python.exe" -B e2e/tests/check-transition-renderers.py $out
```

Impress 26.8.3.1 在两个独立配置中分别采到 615 和 618 帧。默认组 3 项通过，禁用组 5 项通过。离线复核分别拒绝 115 和 112 份篡改记录，`transition-renderers.json` 的结论为 `playback_difference`。两次均在收齐帧后等待 UNO 关闭应答超过 5 秒，控制进程停止了相应进程组。画面对照有效，不能据此判定会话正常关闭。

|效果|默认设置|子进程设置 `SAL_DISABLEGL=1`|
|---|---|---|
|百叶窗、横向棋盘、圆形|三项通过|三项通过|
|菱形|0.753 秒出现黑底|保持红色旧页，通过|
|十字|展开四框|展开四框|
|三辐滚轮|辐条边缘闪点|辐条边缘闪点|
|四辐滚轮|末尾回退半页|本轮通过，前一次禁用时仍回退|
|横纵梳齿|交界黑缝|交界黑缝|
|纵向随机条纹|18 列回退|22 列回退|

两组横向百叶窗的有效高度均为 1,080 像素，实际边界均为 0、180、360、541、721、901、1,080。各段展开长度最大相差 1 像素。对每帧的同一条纵线，把采样点整体平移 −14 至 +14 像素，重算 29 组网格。原位置两轮误差均为 0，但默认组有 7 个偏移量、禁用组有 10 个偏移量使旧网格误差达到 5.56%，超过 4% 阈值。报告的 `grid_error_by_offset_px` 保存各偏移量的最大误差。这复现了粗网格的误判机制，旧记录没有扫描线，仍按当时结果保留。

按[关闭记录](#libreoffice-开档与关闭记录)修正临时配置后，用同一批文稿重跑，两个会话都正常关闭。默认组 679 帧，禁用组 684 帧，分别 3 和 5 项通过。227 项篡改全部检出。菱形仍然只在默认组丢失旧页，另一个差异项变为横向棋盘末帧回退，两组四辐滚轮都通过。这也说明仅凭某轮回退消失不能认定渲染设置解决了问题。横向百叶窗的两组逐像素检查均通过，29 个采样位置中分别有 7 和 13 个超过旧网格阈值。

此前三份样本的对照如下。

|效果|默认设置|禁用 OpenGL|判定|
|---|---|---|---|
|circle|1.622 秒|1.589 秒|两组都从中心按半径展开|
|diamond|1.528 秒，0.635 秒首次见黑色|1.593 秒，红色保持至蓝色覆盖|默认组旧页变黑|
|plus|1.586 秒|1.588 秒|两组都展开四个矩形|

Impress 26.8.3.1 将 [plus 映射为四框](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/oox/source/ppt/slidetransition.cxx#L398-L401)。检查器仅在四个矩形展开的边界进度误差小于 0.01 时将其归类为已知差异。菱形使用 [OpenGL 专用路径](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/slideshow/source/engine/opengl/TransitionerImpl.cxx#L1310-L1311)，[渲染代码](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/slideshow/source/engine/opengl/TransitionImpl.cxx#L1236-L1245)分别绘制旧页和新页。早期独立开档出现过 2,304 点全部纯黑的帧，另一次在黑色前出现一帧全白。黑底只在菱形差异分类中单独检查，无法识别的颜色、读像素失败或标线错误仍然拒绝。对照把差异定位到渲染设置，尚不能区分旧页纹理、驱动和窗口采集的影响。

### 转场声音

[独立生成器](../../crates/export/tests/fixtures/generate_transition_sounds.py) 用 python-pptx 创建四页并直接写入 [p:sndAc](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.soundaction?view=openxml-3.0.1)。首张幻灯片[循环播放](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.startsoundaction?view=openxml-3.0.1)，第二页不发声音指令，第三页[停止](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.endsoundaction?view=openxml-3.0.1)，第四页单次播放。两次开始都引用同一份 8 kHz、16 位、200 毫秒的单声道 PCM 测试脉冲。无录音或音乐。

- `transition-sounds-edited.pptx` 把换页时间从 3,000 毫秒改为 4,500 毫秒。`PPTX.SOUND.*` 的八个反例分别改动循环状态、停止指令、名称、关系 ID、目标文件、关系类型及计时。[独立检查](../../crates/export/tests/transition_sounds.py)逐样本核对音频数据。`cargo test --locked -p syntra-export --test external_features pptx_transition_sound` 另检验翻转回退、取消视觉效果、共用资源、最后一次引用删除及错误输入。外链不下载，缺件、无效 RIFF 边界、非 WAV 或超出编辑预算的音频须提示损失且保留原件。
- `-Grep 'PPTX transition sound'` 在 Chromium 和 Firefox 关闭循环、修改计时、重载、导出并重传。另在原文档移除声音并改为停止。`browser-comparison.json` 的 `sounds` 对照两次上传、两次下载、Rust 测试及 Impress 重开结果。当前编辑器支持修改已导入的声音操作，不提供插入新音频或在编辑画布中试听。
- LibreOffice Impress 26.2.7.3 和 26.8.3.1 打开两份输入都能读到首尾的声音，首次打开就没有循环。另存文件沿用相同的 PCM 数据，名称变成媒体文件名，首张循环与第三张停止指令消失。编辑件的 4,500 毫秒在首次打开及另存后都变为 4,000 毫秒。UNO、XML 与实际放映的结果分别保存。

#### 放映进程的音频检查

在有可用音频输出的 Windows 测试桌面运行。独立实例以窗口模式放映，只读取该进程的音频峰值，不录音，不调整静音或系统音量。需要 Python、pycaw 和 psutil，PowerPoint 路径另需 pywin32。按 LibreOffice 自带 Python 的版本安装依赖。`$out` 为本次 Office 样本目录，若 UNO 环境已安装依赖，可直接使用其 Python 运行脚本。

~~~powershell
$lo = Join-Path $env:ProgramFiles 'LibreOffice/program'
$meter = Join-Path $out 'meter'
$version = & "$lo/python.exe" -B -c "import sys; print('%s.%s' % sys.version_info[:2])"
python -m pip install --only-binary :all: --python-version $version --target $meter pycaw==20260927
& "$lo/python.exe" -B -c "import runpy,sys;sys.path[:0]=['e2e/tests',sys.argv.pop(1)];runpy.run_path('e2e/tests/check-writer-revisions-lo.py',run_name='__main__')" $meter "$lo/soffice.exe" $out sounds
python e2e/tests/verify_transition_playback.py $out
# $pages 是同一版 Impress 的 --phase impress 输出，可以与 $out 相同
python e2e/tests/verify_transition_playback.py $out --pages $pages --strict

# 在装有 Microsoft PowerPoint 的独立桌面另行运行
python e2e/tests/check-powerpoint-playback.py $out --sounds
python e2e/tests/verify_transition_playback.py $out --powerpoint --strict
~~~

[采样程序](../../e2e/tests/transition_playback.py)单独启动线程，避免切页调用阻塞采样。首张开始前先记录 400 毫秒静音，检查上一份文件的声音是否残留。每页从推进请求起至少观察 1.5 秒、采集 20 次，间隔必须小于 250 毫秒。记录时间、峰值和对应的音频会话数量。测试比较播放活动持续时间，音频内容由解包检查验证。预期首张反复播放，第二张继续，第三张安静，第四张只播放一次。若首张没有循环，第三张安静无法证明停止指令生效。Impress 另做两组内存对照，均强制第一张循环，分别关闭、开启第三张的停止设置。所有组只手动推进，保留淡入，不覆盖换页计时测试。输出 `impress-sounds.json` 和 `powerpoint/sounds.json`。离线复核拒绝静音替换、缺页、采样缺口、文件摘要错配、伪造结论和用连续平稳信号替代重复脉冲。还要拒绝缺失静音记录、提前出现的脉冲和短时间内的两次独立脉冲。Impress 同时拒绝更换进程和未完成关闭，合计十一项负对照。`--pages` 重新核对 UNO 记录和另存包，要求与实际放映使用同一应用版本及相同输入摘要。严格模式遇到播放或关联的导入、另存差异时返回失败。

本机两个版本各用一个进程连续播放以下四组。每次均保留淡入，读取真实放映控制器的页号。两版的结果相同。

|输入与内存设置|第一页|第二页|第三页|第四页|
|---|---|---|---|---|
|独立原件|单次|静音|静音|单次|
|Syntra 编辑件|单次|静音|静音|单次|
|原件强制循环，不停止|循环|循环|循环|单次|
|原件强制循环，第三页停止|循环|循环|静音|单次|

前两组首次打开即未循环。后两组证明放映引擎可以执行循环和停止。26.2.7.3 和 26.8.3.1 的 16 页各采集 2,165 和 1,973 个推进后读数，最大间隔分别为 41.5 和 81.2 毫秒。两个进程的退出码都是 0，每版十一项篡改全部检出。跨版本拼接和替换输入摘要均被拒绝。两版严格复核都因格式行为差异而失败。并行启动其他页面检查时另有一轮首张只采到 16 个读数，最长间隔 275.3 毫秒，未纳入结论。

全屏放映的编辑器布局锁定后，另用未改动的窗口模式复测声音。两版分别记录 1,658 和 1,765 个推进后读数，均正常退出。用同版页面检查结果核对输入、导入和另存包后，四组活动与上表一致，严格复核仍因差异返回 1。

两版 Windows 转储显示，连续放映在第二份或第三份启动时调用空地址，调用栈均从 `vclplug_winlo.dll+0x28cc` 返回到 `OpenGLContext::init`。仅对声音测试的子进程设置 `SAL_DISABLEGL=1`。另在 26.2.7.3 的窗口和全屏模式复现关档时布局崩溃，故以 `Preview` 模式打开并隐藏编辑界面。每版在同一进程内连续开档，正常结束放映后处理事件再关闭，已移除每次开关前后的固定等待。此处只验收声音，默认渲染路径的画面仍用[二维转场](#二维转场与渲染设置)单独复核。

另在 26.8.3.1 上以同一份原件反复回到第二页，交替用 `gotoNextSlide()` 和 `gotoSlideIndex(2)` 进入第三页，各四次。默认设置与 `SAL_DISABLEGL=1` 均读回正确页号。默认组有采样间隔超过 250 毫秒，仅用于检查进程存活。禁用组最大间隔 141.7 毫秒，八次均通过声音复核。此前两次第三页退出只有 Windows 事件和调用日志，尚无转储可证明与连续启动时的故障同源。

### 复制与组合后的动画

在同一浏览器流程中勾选图片和已有组合，执行 Group selected，再选中新组合执行 Duplicate selected。检查组合保留子对象原有坐标和层次，副本只将最外层向右、向下各移动 24 像素。核对保存重载和再次上传后的八个对象 ID、两条淡入目标。汇总检查从 `group-copy.pptx` 读取组合变换和两张图片的编号，将副本的目标改回原图必须触发失败。

`copies.pptx` 直接复制三级依赖的红蓝对象，`grouped.pptx` 先将它们组合再复制。样本将副本上移 32% 页高，经过导出、重读和再次导出。独立读包检查两组点击、四个形状及其坐标、缩放及位移目标、持续时间和两级结束事件。五个负对照分别改动蓝色副本目标、末级前驱、组合内红色目标、外框位置和缩放前驱。

放映时从同一帧读取两排红蓝矩形。首次推进只运行下排，第二次只运行上排。每排在 0、1.55 和 3 秒启动位移、缩放和标记位移，时长依次为 1.2、1.2 和 0.8 秒。依据帧中位置和尺寸复算 8% 与 94% 进度时间，容差 0.33 秒。另一排必须保持在起点或终点。`reversed_copies` 和 `reversed_grouped` 交换点击顺序，必须观测到上排先动且两排都完成三段变化。

`group_targets` 用四个独立的单对象组合包裹原来的图形，每个动画的目标都是整个组合。它与直接复制样本共用位移、缩放和计时判据。对 `grouped` 和 `reversed_grouped`，Impress 还须从 UNO 树读出按点击顺序排列的六个行为，分别核对目标名称、类型和持续时间。

Impress 26.8.3.1 中，直接复制与整个组作为目标的对照可播放。`grouped` 和 `reversed_grouped` 的六个行为均已读入，但第一次推进即跳到第二页，首次观测分别为 98 和 87 毫秒。

每个行为都沿 `spTgt/@spid` 回查对象树，记录从外到内的组合 ID、目标 ID、类型和持续时间。在有 UNO 目标列表的样本中，再核对名称、效果与时长。13 项合计 38 个行为。逐份只改变目标所属的父组，保持行为和目标 ID 不变，验证器必须拒绝。

单独放映这 13 项时，在新目录中运行下列命令。第二步在同一个 LibreOffice Python 环境重建对照包，核实每份原件及对照件的 SHA-256 和逐帧结果。输出 `impress-group-targets.json`，不覆盖完整放映报告。退出码 2 表示取得了完整记录但存在播放差异。

```powershell
$shows = Join-Path $out ("group-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $shows -ErrorAction Stop | Out-Null
foreach ($sample in 'nested_parent','nested_by','grouped','copies') {
    Copy-Item -LiteralPath "$out/$sample.pptx" -Destination $shows -ErrorAction Stop
    & "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$shows/$sample.pptx" playback
    if ($LASTEXITCODE) { throw "Incomplete frames for $sample" }
}
& "$lo/python.exe" -B e2e/tests/impress_playback.py $shows --group-targets
if ($LASTEXITCODE) { throw "Inspect $shows/impress-group-targets.json" }
```

两份嵌套样本只包含一个子对象运动。对照只把 `spTgt` 从子对象改为最外层组合，路径和几何不变。每份文件都用放映控制器和窗口中央空白处的鼠标点击分别推进，要求两次输入的文件摘要一致。下表给出首次采到第二页的时间或运动达到 94% 的时间。

|样本|目标|控制器推进|鼠标点击|
|---|---|---|---|
|`nested_parent`|子对象|84 毫秒换页|160 毫秒换页|
|`nested_parent_group`|外层组合|1.222 秒|1.281 秒|
|`nested_by`|子对象|93 毫秒换页|90 毫秒换页|
|`nested_by_group`|外层组合|1.223 秒|1.329 秒|

为区分丢失图形、窗口不可读与实际换页，组合样本加上全绿的第二页。只在初始几何及 UNO 行为正确、首次推进后 350 毫秒内观测到页码 2 且 32 × 18 个采样点全部为绿色，随后保持到采样结束，才记录 `group_children_not_played`。单运动采样 1.65 秒，三段依赖采样 4.2 秒。逐份篡改页码、颜色、窗口采样、目标、采样间隔、记录长度及形状重现情况，必须全部检出。鼠标用例还必须检出点击坐标错误。六项提前换页均未通过时序检查，汇总标记 `timing=incomplete` 并返回 2。

依据实测版本源码，最符合这六个现象的原因在放映阶段。Impress [为组合内部对象创建代理](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/slideshow/source/engine/shapes/shapeimporter.cxx#L510-L536)，该代理[只负责命中检测](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/slideshow/source/engine/shapes/shapeimporter.cxx#L76-L82)。[动画目标转换](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/slideshow/source/engine/animationnodes/nodetools.cxx#L49-L69)要求对象实现 `AttributableShape`，代理不满足该条件。[子节点遍历](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/slideshow/source/inc/tools.hxx#L366-L391)遇到异常会报告失败，[工厂放弃创建该分支](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/slideshow/source/engine/animationnodes/animationnodefactory.cxx#L555-L562)。如果主序列没有可执行效果，[放映器直接通知动画结束](https://github.com/LibreOffice/core/blob/861effc5289d539f15c4c18d1ba8579ffd78728b/slideshow/source/engine/slide/slideimpl.cxx#L461-L478)，下一次推进就会换页。这是结合源码和对照放映作出的推断，未在调试器内捕获异常。把动画改指整个组合会改变可见语义，只用于对照。

首轮 `reversed_copies` 中两次点击的末段在 3.398 和 3.397 秒首次超过 8%，上限 3.394 秒。复测首击的缩放在 2.080 秒首次超过 8%，上限 1.976 秒。前两轮采样把颜色分析时间计入画面时间。现在对两排矩形在 `BitBlt` 返回时记录时间，另存推进耗时、请求和颜色分析完成时间。核对时序时保留 0.33 秒容差。即使几何、顺序和终点都正确，时间越界仍计入 `copy_timing_differences` 并返回 2。

改用截图时间的第三轮中，13 项有 7 项满足时序判据，6 项子对象提前换页。正序、逆序和整组目标各采集 132 帧。逆序两次推进均约 1 毫秒，逐帧颜色分析最长 31 毫秒。两次末段到达 94% 时分别为 4.015 和 3.976 秒。五份双排动画各检测三个反例，分别篡改同一次推进的耗时、把请求放到截图之后、把分析结束放到截图之前。前两轮越界记录保留，第三轮结果不能排除负载影响。

#### 复制时序的独立复测

只复测三份双排动画时，把 `copies.pptx` 复制到空目录 `$shows`，运行以下命令。加上 `--also timed_push` 可在同一进程内再播放四份换页对照，须先将 `timed_push.pptx` 复制到该目录并另用 `--timers` 复核。两种报告分别写入 `impress-copies.json` 和 `impress-timers.json`。

```powershell
& "$lo/python.exe" -B e2e/tests/check-writer-revisions-lo.py "$lo/soffice.exe" "$shows/copies.pptx" playback
if ($LASTEXITCODE) { throw "Incomplete copy playback" }
& "$lo/python.exe" -B e2e/tests/impress_playback.py $shows --copies
if ($LASTEXITCODE) { throw "Inspect $shows/impress-copies.json" }
```

每次点击的 `start08`、`end94` 按位移、缩放、末段位移依次保存越过阈值的帧号、进度和时间区间。下界取上一帧的截图请求时刻，首帧取零。上界取当前帧的截图完成时刻。上界过早记为 `early`，下界已达到上限记为 `late`，区间跨过上限记为 `unresolved`。三者均未通过原先的 0.33 秒门槛。对同一份逆序记录平移首击采样时间，缩放首帧分别落在 2.052 和 2.012 秒，复核分别判为迟到和无法确定。另对每份双排动画篡改推进、截图请求、分析完成时间及首帧图形数量。两排都完成播放时，还会篡改首击缩放帧号和第二击末段的时间下界。

普通编辑界面在 26.2.7.3 完成第一份放映后关档时出现 `soffice.bin` 故障。换成窗口放映所用的 `Preview` 后，两版的六次全屏放映均未取得有效帧。全屏测试保留普通窗口，在隐藏编辑器工具栏后锁定其布局，直到测试文档销毁。此处仅记录连续播放结果，不能凭一次 Windows 故障事件确定崩溃调用栈。

两版各用新进程连续播放复制动画三份，再用另一新进程连放这三份和四份换页对照，均正常退出。两轮复制动画全部通过。下表取七份连放中的逆序样本，区间单位为秒，帧数为两击合计。

|版本|帧数|点击|缩放 8%|缩放 94%|末段 8%|末段 94%|
|---|---:|---|---|---|---|---|
|26.2.7.3|132|上排|1.746–1.825|2.781–2.852|3.236–3.307|3.877–3.947|
|26.2.7.3|132|下排|1.807–1.881|2.801–2.875|3.245–3.314|3.937–4.007|
|26.8.3.1|134|上排|1.768–1.837|2.783–2.852|3.222–3.289|3.930–4.000|
|26.8.3.1|134|下排|1.788–1.859|2.808–2.884|3.191–3.263|3.899–3.970|

三份复制动画合计各 401、394 帧，分别检出 18 项篡改。四份换页对照各 485、480 帧，分别检出 66 项篡改。换页复核均返回 2，仍能复现 5,200 毫秒截断和禁用点击后提前换页。上述复测未叠加打印负载，不能排除此类负载下的超时。

### 分数重复与时限

`fraction.pptx` 的单次运动持续 1.2 秒，`repeatCount="1500"` 表示 1.5 轮。`limited.pptx` 的原始模型同时指定三轮与 1.8 秒上限。重复次数采用 [Open XML 的千分之一轮单位](https://learn.microsoft.com/en-us/dotnet/api/documentformat.openxml.presentation.commontimenode?view=openxml-3.0.1)。两项同时存在时，Syntra 采用 [SMIL 的较短时限规则](https://www.w3.org/TR/smil-animation/)。导出时用整数比较两种限制，单轮时长已知且有限时只写起作用的限制。若容器依赖子动画推导单轮时长，不能判定时保留两项。导出的文件只保留本次播放所需的限制，重新导入后再改单轮时长不会恢复已省略的限制。

LibreOffice Impress 26.8.3.1 同时读取三轮与 1.8 秒上限时实测走完三轮。仅写有效上限后，两个基准样本都应完成一轮、回到起点并走完第二轮的一半，随后按 350 毫秒延迟缩放。按末轮实际路径测量 94% 进度，校验中间帧、回跳次数、最终位置和后继缩放的起止时刻。`long_fraction` 与 `long_limit` 分别改为 2.5 轮和 3 秒，后续动作都应推迟 1.2 秒。`rounded` 向上取整到两轮，`uncapped` 撤掉时限并恢复三轮。两个反例都必须到达完整路径终点，缩放分别推迟 0.6 秒和 1.8 秒，容差 0.32 秒。

### 形状点击与独立序列

`trigger.pptx` 导入、再导出后，`mainSeq` 与 `interactiveSeq` 应同属时间线根节点。脚本只向确认过的放映窗口投递鼠标事件，不移动系统指针。先点红色矩形，蓝色按钮在 0.8 秒内右移 10% 页宽，红色矩形应保持不动。再点移动后的蓝色按钮，红色矩形先右移再缩放，此时蓝色按钮应保持不动。`blue_first` 对同一份文件调换点击顺序。`wrong_button` 把触发源由蓝色按钮改为红色矩形，必须实测点击红色后红色自身移动和缩放，蓝色静止。检查每一步的点击坐标、两个对象的逐帧边界和结束时间。

Impress 26.8.3.1 在 `restart="whenNotActive"` 下，缩放结束后会在原位置多绘制一个原始大小的红色矩形。`once_only` 只将重启方式改为 `never`，此时不应出现残影。重启方式影响重复点击，因此导出保留原值。采样分开记录两段红色区域，额外区域的四边必须与初始矩形一致。汇总中 `timing` 单独表示时序验收，`result="visual_difference"` 表示在 `duplicate_at_origin` 列出的场景仍有残影。PowerPoint 不接受此差异。

## Microsoft PowerPoint 实际放映

在装有 Microsoft PowerPoint 和 Python `pywin32` 的 Windows 交互测试桌面运行。关闭已有 PowerPoint 窗口，放映期间保持窗口处于前台。该入口使用与 Impress 相同的一百零三个场景和采样判据。通过 [SlideShowSettings.Run](https://learn.microsoft.com/en-us/office/vba/api/powerpoint.slideshowsettings.run) 启动放映，核对前台窗口所属进程为 `POWERPNT.EXE` 后发送空格键或向窗口内的目标形状发送点击事件。测试只对生成的本地样本副本执行。

```powershell
python -B e2e/tests/check-powerpoint-playback.py "$out"
if ($LASTEXITCODE) { throw 'Microsoft PowerPoint playback unverified' }
```

结果写入 `powerpoint/run.json` 和同目录的逐帧记录。未注册 PowerPoint、只有 WPS 或放映失败均返回非零状态。验收以本轮 `run.json` 的 `passed` 和完整一百零三项记录为准。

## 增加用例

1. 在 `crates/export/tests/office_fixture_smoke.rs` 或 `crates/frontend/src/pages/calc/office_history.rs` 中生成最小样本，或导入独立样本、编辑后导出。将检查名与生成用例登记到 `run_rust_tests.py`。避免读取私人文档。
2. 在 [capabilities.json](capabilities.json) 登记唯一 ID、文件名、检查器和人工确认的预期。`mutation` 依次指定包内路径、原始片段、替换片段。`swap_effects` 指定幻灯片路径和两个同级触发类型，交换完整子树。只在内存里改变一项，要求同一检查器准确发现错误。
3. 在 `verify_office_readers.py` 添加缺少的独立读者断言。需要实际计算、编辑或重开时，在 UNO 测试中增加行为断言。确保输出仍能由 Syntra 从标准部件读回。
4. 针对已发现的问题，优先补 Rust 回归用例。日期系统边界在 `xlsx_render_fidelity.rs`，旧私有部件与标准值冲突在 `external_features.rs`。

清单只表示独立读者已登记的场景。所有用例通过也不能推算整个格式的功能覆盖率。
