# Exercise the native test runner without starting Office, including on Linux CI.
param([Parameter(Mandatory)][string]$Folder)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/../../e2e/tests/office-fixture.ps1"
$Folder = Join-Path $Folder ("native-control-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $Folder | Out-Null
$nativeReport = Join-Path $Folder 'observations.jsonl'
$FixturePattern = '*'
$WpsPivots = $false
$WpsPatterns = $false
$producers = $null
$tested = 0
$source = Join-Path $Folder 'sample.docx'
Set-Content -LiteralPath $source -Value 'control'
$hash = (Get-FileHash -LiteralPath $source).Hash.ToLowerInvariant()

function Get-OfficeServer([string]$name) {
    $provider = if ($case -eq 'wrong' -or $name -eq 'Excel') { 'WPS' } else { 'Microsoft Office' }
    return @{provider=$provider; executable='syntra-mock-office.exe'; version='fixture'}
}

function New-OfficeApplication([string]$name) {
    if ($case -eq 'activation') { throw 'activation fault' }
    $docs = [pscustomobject]@{Count=0}
    $docs | Add-Member ScriptMethod Open {
        if ($case -eq 'open') { throw 'open fault' }
        $doc = [pscustomobject]@{}
        $doc | Add-Member ScriptMethod Close {
            if ($case -in 'both','cleanup') { throw 'close fault' }
        }
        return $doc
    }
    $app = [pscustomobject]@{Version='test'; Path='Microsoft Office'; Documents=$docs; AutomationSecurity=0; DisplayAlerts=1}
    $app | Add-Member ScriptMethod Quit {}
    return $app
}

$stages = [ordered]@{wrong='registration'; chart='registration'; activation='activation'; open='open'
                     both='verify'; cleanup='cleanup'; success='complete'}
foreach ($case in $stages.Keys) {
    $failure = $null
    try {
        Test-OfficeFixture Word sample.docx {
            if ($case -eq 'both') { throw 'first fault' }
        } -EditChart:($case -eq 'chart')
    } catch { $failure = $_.Exception.Message }
    $row = Get-Content -LiteralPath $nativeReport -Tail 1 | ConvertFrom-Json
    $expected = if ($case -eq 'success') { 'passed' }
                elseif ($case -in 'wrong','chart') { 'blocked' } else { 'failed' }
    if ($row.result -ne $expected -or $row.stage -ne $stages[$case] -or
        $row.source_sha256 -ne $hash -or [bool]$failure -ne ($expected -ne 'passed')) {
        throw "Wrong result for $case ($failure) $($row | ConvertTo-Json -Compress)"
    }
    if ($row.error -and (!$row.failure.script -or !$row.failure.line)) { throw 'Lost error location' }
    if ($case -in 'activation','open' -and $row.error -notlike "*$case fault*") { throw "Unexpected failure $failure" }
    if ($expected -eq 'blocked' -and $row.input_sha256) { throw "Copied before provider check" }
    if ($expected -ne 'blocked' -and $row.input_sha256 -ne $hash) { throw "Lost input digest" }
    if ($case -eq 'both' -and ($row.error -ne 'first fault' -or $failure -ne 'first fault')) {
        throw 'Lost first fault'
    }
    if ($case -in 'both','cleanup' -and $row.cleanupErrors[0] -notmatch 'close fault') {
        throw 'Lost cleanup fault'
    }
}
if ($tested -ne 1 -or @(Get-Content -LiteralPath $nativeReport).Count -ne $stages.Count -or
    (Get-ChildItem -LiteralPath $Folder -Filter 'test-*')) { throw 'Wrong total or leaked temporary copy' }
Write-Output "Verified $($stages.Count) simulated native runner outcomes"

$WpsPatterns = $true
Test-OfficeFixture Word sample.docx { throw 'WPS pattern check escaped the two presentation files' }
Test-OfficeFixture Excel report-pivots.xlsx { throw 'WPS pivot check ran in pattern mode' }
if (@(Get-Content -LiteralPath $nativeReport).Count -ne $stages.Count) { throw 'Unexpected WPS inputs' }
Copy-Item -LiteralPath $source -Destination (Join-Path $Folder 'patterns.pptx')
try {
    Test-OfficeFixture PowerPoint patterns.pptx { throw 'Unexpected PowerPoint activation' }
    throw 'WPS check accepted a different provider'
} catch {
    if ($_.Exception.Message -notmatch 'requires WPS, found Microsoft Office') { throw }
}
$row = Get-Content -LiteralPath $nativeReport -Tail 1 | ConvertFrom-Json
if ($row.result -ne 'blocked' -or $row.input_sha256) { throw 'Wrong provider was allowed to copy a file' }
$WpsPatterns = $false
Write-Output "Verified WPS pattern scope and provider isolation"

. "$PSScriptRoot/../../e2e/tests/word-review.ps1"
& {
    $doc = [pscustomobject]@{Repaginated=$false}
    $doc | Add-Member ScriptMethod Repaginate { $this.Repaginated = $true }
    $doc | Add-Member ScriptMethod ExportAsFixedFormat {
        param($pdf, $format)
        if (!$this.Repaginated -or $format -ne 17) { throw 'Expected PDF after pagination' }
        $this.Repaginated = $false
        Set-Content -LiteralPath $pdf -Value 'render'
    }
    function python {
        $global:LASTEXITCODE = 0
        $result = @{stem=$args[2]; sample=$args[3]; input_sha256=$hash; differences=@()
                    pdf_sha256=(Get-FileHash -LiteralPath $args[5]).Hash.ToLowerInvariant()}
        if ($fault -eq 'python') { $global:LASTEXITCODE = 1 }
        elseif ($fault -eq 'rotation') { $result.differences = @(@{expected=270; actual=0}) }
        elseif ($fault) { $result.Remove($fault) }
        $result | ConvertTo-Json -Compress
    }
    foreach ($fault in '', 'stem', 'sample', 'input_sha256', 'pdf_sha256', 'differences', 'rotation', 'python') {
        $record = @{input_sha256=$hash}
        try {
            Assert-WordTextFlow $doc rotated-text original.docx $source $record
        } catch {
            if ($fault -eq 'python' -and $_.Exception.Message -like 'Incorrect rotated-text*') { continue }
            if ($fault -eq 'rotation' -and $_.Exception.Message -like 'Word differs*' -and
                $record.layout.differences[0].actual -eq 0) { continue }
            if ($fault -notin '', 'rotation', 'python' -and $_.Exception.Message -like 'Stale rotated-text*') { continue }
            throw
        }
        if ($fault -or $record.render -ne 'sample.pdf') { throw "Incorrect Word text flow result for $fault" }
    }
    $global:LASTEXITCODE = 0
    Write-Output 'Verified simulated Word text flow and seven failure controls'
}
function New-WordCollection([object[]]$items) {
    $collection = [pscustomobject]@{Count=$items.Count; Entries=$items}
    $collection | Add-Member ScriptMethod Item { param($i) $this.Entries[$i-1] }
    $collection
}
foreach ($fault in 'none','split','enabled','mixed','absent') {
    $row = @{AllowBreakAcrossPages=0}
    $table = @{Rows=New-WordCollection @($row)}
    $doc = @{Tables=New-WordCollection @($table)}
    switch ($fault) {
        'split' { $table.Rows=New-WordCollection @($row,$row) }
        'enabled' { $row.AllowBreakAcrossPages=-1 }
        'mixed' { $row.AllowBreakAcrossPages=9999999 }
        'absent' { $row.Remove('AllowBreakAcrossPages') }
    }
    $record = @{}
    $failure = $null
    try { Assert-WordKeptRow $doc $record } catch { $failure=$_.Exception.Message }
    $expected = switch ($fault) {
        'none' { $null }
        'split' { 'Expected one outer row' }
        default { 'Word did not retain cantSplit' }
    }
    if ($failure -ne $expected -or $record.outer_rows -ne $table.Rows.Count) {
        throw "Unexpected kept-row result for $fault ($failure)"
    }
}
Write-Output 'Verified retained Word row and four failure controls'

foreach ($fault in 'none','link','mixed','last','extra','lost','wrap') {
    $chain = $fault -in 'none','link','mixed','last'
    $case = if ($chain) { 'chain-mixed' } elseif ($fault -eq 'wrap') { 'paragraph-wrap' } else { 'paragraph' }
    $items = @(foreach ($j in 1..40) { @{KeepWithNext=0} })
    foreach ($j in (1..19 + 31..33)) { $items[$j-1].KeepWithNext = -1 }
    $text = 'Row' + ([string][char]11)*39
    if (!$chain) { $items = @(@{KeepWithNext=0}) }
    switch ($fault) {
        'link' { $items[31].KeepWithNext = 0 }
        'mixed' { $items[1].KeepWithNext = 9999999 }
        'last' { $items[-1].KeepWithNext = -1 }
        'extra' { $items += @{KeepWithNext=0} }
        'lost' { $text = 'Row' }
    }
    $range = @{Text=if ($chain) { 'Row' } else { $text }; Paragraphs=New-WordCollection $items}
    $table = @{Range=@{Cells=New-WordCollection @(@{Range=$range})}}
    $doc = @{Tables=New-WordCollection @($table)}
    try { Assert-WordCellText $doc $case @{} } catch {
        if ($fault -ne 'none' -and $_.Exception.Message -like 'Wrong *') { continue }
        throw
    }
    if ($fault -ne 'none') { throw "Accepted incorrect cell text for $fault" }
}
Write-Output 'Verified Word cell structure and six failure controls'

foreach ($case in 'text','paragraph','repeat','tight','fit','tall') {
    $markers = switch ($case) {
        'tight' { 1,4,14 }
        'fit' { 1,4,8 }
        default { 1,14,28 }
    }
    $last = if ($case -eq 'fit') { 10 } elseif ($case -eq 'tight') { 14 } else { 39 }
    $header = switch ($case) {
        'repeat' { "Head`rValue`rKey`r" }
        { $_ -in 'fit','tall','tight' } { "Key`r" }
        default { '' }
    }
    $labels = @(0..$last | ForEach-Object {
        $name = 'Row{0:D2}' -f $_
        if ($markers -contains $_) { $name += [char]2 }
        $name
    })
    $sep = if ($case -eq 'paragraph') { [char]11 } else { [char]13 }
    $right = (0..([Math]::Min(25,$last)) | ForEach-Object { 'Side{0:D2}' -f $_ }) -join "`r"
    $text = $header + ($labels -join $sep) + "`r`aEnd`r`a" + $right + "`r`a"
    $range = @{Text=$text;Footnotes=@{Count=3}}
    $doc = @{Tables=New-WordCollection @(@{Range=$range})}
    $expected = @($header -split "`r" | Where-Object { $_.Length })
    $expected += if ($case -eq 'paragraph') { $labels -join [char]11 } else { $labels }
    $expected += 'End'
    $expected += $right -split "`r"
    $sample = @{ expected=$expected } | ConvertTo-Json | ConvertFrom-Json
    Assert-WordTableWords $doc @{} $sample.expected
    foreach ($bad in ($text.Replace('End','')), ($text.Replace(('Row01'+[char]2),'Row01')),
                     ($text.Replace("Row02$sep", "Row02 ")), ($text.Replace('Side01','Side02'))) {
        $range.Text = $bad
        try { Assert-WordTableWords $doc @{} $sample.expected } catch {
            if ($_.Exception.Message -like '*table word*') { continue }
            throw
        }
        throw "Accepted incorrect nested table text for $case"
    }
}
Write-Output 'Verified six nested Word table ranges and 24 failure controls'


foreach ($side in 'left','right') {
    foreach ($fault in 'none','edited','stale','clip','duplicate','notes','misplaced','case','tail') {
        $range = @{Footnotes=@{Count=3}}
        $doc = @{Tables=New-WordCollection @(@{Range=$range})}
        $words = @(foreach ($i in 0..94) {
            if ($i -eq 94 -and $side -eq 'right') { break }
            $label = 'X' + $i.ToString('D5')
            if ($i -in 1,50,88) { $label += [char]2 }
            $label
            if ($i -eq 0 -and $side -eq 'right') {
                foreach ($j in 0..65) { 'Y' + $j.ToString('D2') }
            }
        })
        if ($side -eq 'left') { $words += @(0..94 | ForEach-Object { 'Y' + $_.ToString('D2') }) }
        switch ($fault) {
            'edited' { $words[[array]::IndexOf($words,'X00093')] += '!' }
            'clip' { $words = $words[0..42] + $words[66..($words.Count - 1)] }
            'duplicate' { $words[44] = $words[43] }
            'notes' { $range.Footnotes.Count = 2 }
            'misplaced' {
                $i = [array]::IndexOf($words, "X00050$([char]2)")
                $words[$i] = 'X00050'
                $words[$i+1] += [char]2
            }
            'case' { $words[2] = $words[2].ToLowerInvariant() }
            'tail' { $words += 'X00095' }
        }
        $range.Text = ($words -join ([string][char]13 + [char]7)) + [char]13
        $record = @{}
        $failure = $null
        try { Assert-WordMergedText $doc "fixed-$side" $record -Edited:($fault -in 'edited','stale') } catch { $failure=$_.Exception.Message }
        $expected = switch ($fault) {
            { $_ -in 'none','edited' } { '' }
            'notes' { 'Expected three table footnotes' }
            { $_ -in 'clip','tail' } { 'Incorrect merged table word count' }
            default { 'Merged table word * differs.*' }
        }
        if ([string]$failure -notlike $expected -or $record.table_words -ne $words.Count) {
            throw "Unexpected merged table result for $side $fault ($failure)"
        }
    }
}
Write-Output 'Verified four simulated Word merge ranges and fourteen failure controls'


foreach ($fault in 'foot','end','left','top','column','paragraph','inline','missing','extra','extent') {
    $badge = if ($fault -eq 'end') { 'End badge' } else { 'Foot badge' }
    $shape = @{RelativeHorizontalPosition=2; RelativeVerticalPosition=2; Width=30; Height=24; Left=108; Top=36}
    $range = @{InlineShapes=New-WordCollection @(); ShapeRange=New-WordCollection @($shape)}
    switch ($fault) {
        'end' { $shape.Left=144; $shape.Top=18 }
        'left' { $shape.Left=144 }
        'top' { $shape.Top=18 }
        'column' { $shape.RelativeHorizontalPosition=1 }
        'paragraph' { $shape.RelativeVerticalPosition=1 }
        'inline' { $range.InlineShapes=New-WordCollection @($shape) }
        'missing' { $range.ShapeRange=New-WordCollection @() }
        'extra' { $badge='' }
        'extent' { $shape.Height=30 }
    }
    try {
        $read = Get-WordNoteImage $range $badge 'floating'
    } catch {
        if ($fault -in 'foot','end' -or $_.Exception.Message -notmatch '^Unexpected (inline|floating) pictures|^Wrong (floating position|image extent)') { throw }
        continue
    }
    if ($fault -notin 'foot','end' -or $read -ne $shape) { throw "Unexpected note image result for $fault" }
}
foreach ($sample in @(@('Foot badge', -36, -30), @('End badge', 144, -12))) {
    $badge, $x, $y = $sample
    $shape = @{RelativeHorizontalPosition=2; RelativeVerticalPosition=2; Width=30; Height=24; Left=$x; Top=$y}
    $range = @{InlineShapes=New-WordCollection @(); ShapeRange=New-WordCollection @($shape)}
    if ((Get-WordNoteImage $range $badge 'offset') -ne $shape) { throw "Missing signed offset in $badge" }
    foreach ($key in 'Top','Left') {
        $shape[$key] *= -1
        try { Get-WordNoteImage $range $badge 'offset' | Out-Null }
        catch {
            if ($_.Exception.Message -notlike 'Wrong floating position*') { throw }
            $shape[$key] *= -1
            continue
        }
        throw "Missed wrong $key sign for $badge"
    }
}
function New-FieldStory([string[]]$entries) {
    $items = foreach ($entry in $entries) {
        $code, $text = $entry.Split(':')
        @{Code=@{Text=" $code "}; Result=@{Text=$text}}
    }
    $fields = New-WordCollection @($items)
    $fields | Add-Member NoteProperty Updated 0
    $fields | Add-Member ScriptMethod Update { $this.Updated++; return 0 }
    @{Fields=$fields}
}
foreach ($fault in 'source','edited','page','shared','cache','condition','formula','code','update','missing') {
    $edited = $fault -ne 'source'
    $ref, $product = if ($edited) { '127','72' } else { '17','39' }
    $body = New-FieldStory 'SEQ Ticket \r 40:40','PAGE:9','SEQ Ticket \n:41','PAGE:11'
    $a = New-FieldStory 'PAGE:9','NUMPAGES:3',"REF Rate:$ref",'SEQ Ticket:1','IF PAGE:First',"= A1 * 3:$product"
    $b = New-FieldStory 'PAGE:10','SECTIONPAGES:3','SEQ Ticket:2'
    $c = New-FieldStory 'PAGE:11','NUMPAGES:3',"REF Rate:$ref",'SEQ Ticket:1'
    $doc = [pscustomobject]@{
        Content=$body
        Footnotes=New-WordCollection @(@{Range=$a},@{Range=$b})
        Endnotes=New-WordCollection @(@{Range=$c})
    }
    $doc | Add-Member ScriptMethod Repaginate {}
    $observation = @{}
    Update-WordNoteFields $doc $observation
    foreach ($story in $body,$a,$b,$c) {
        if ($story.Fields.Updated -ne 1) { throw 'Word skipped a story update' }
    }
    $read = $observation.noteFields
    switch ($fault) {
        'page' { $read.endnote.items[0].result = '10' }
        'shared' { $read.second.items[2].result = '41' }
        'cache' { $read.first.items[2].result = 'STALE' }
        'condition' { $read.first.items[4].result = 'Later' }
        'formula' { $read.first.items[5].result = '39' }
        'code' { $read.second.items[1].code = 'NUMPAGES' }
        'update' { $read.body.failed = 1 }
        'missing' { $read.endnote.items = @() }
    }
    $failure = $null
    try { Assert-WordNoteFields $observation $edited } catch { $failure = $_.Exception.Message }
    if ($fault -in 'source','edited') {
        if ($failure) { throw $failure }
    } elseif ($failure -notmatch '^(Wrong Word fields|Word failed to update)') {
        throw "Invalid Word field control $fault ($failure)"
    }
}
Write-Output 'Verified four Word field ranges and eight failure controls'

function New-NoteCells([string[]]$spec) {
    $items = foreach ($entry in $spec) {
        $r,$c,$w = $entry.Split(',')
        @{NestingLevel=1; RowIndex=[int]$r; ColumnIndex=[int]$c; Width=[int]$w}
    }
    New-WordCollection ($items + @(@{NestingLevel=2}))
}
function New-NoteTableSample([string]$role, [int]$start, [string]$text) {
    $inner = @{NestingLevel=2; Range=@{Start=40}}
    $cells = New-NoteCells '1,1,186','2,1,72','2,2,114','3,2,114'
    $table = @{Range=@{Cells=$cells}}
    $range = @{
        Tables = New-WordCollection @($table)
        Text = [char]2 + "$($role)Header" + [char]7 + "$($role)Left" + [char]13 + "$($role)Top$text" + [char]1 + "$($role)Bottom$($role)After"
        Hyperlinks = New-WordCollection @(@{Address="https://example.org/$($role.ToLowerInvariant())note"; Range=@{Cells=New-WordCollection @($inner)}})
        InlineShapes = New-WordCollection @(@{Width=30;Height=24;AlternativeText="$role badge";Range=@{Cells=New-WordCollection @($inner)}})
    }
    @{Reference=@{Start=$start;End=$start+1}; Range=$range}
}
$noteFaults = [ordered]@{
    accepted=$null; rejected=$null; badSplit='Wrong End link target'; oldTitle='Wrong body for FootTopic*'
    grid=$null; shifted='Wrong Foot merged cells'; rightWidth='Wrong Foot table widths'; oldGrid='Wrong Foot merged cells'; lostRow='Wrong body for FootTitle*'; staleEnd='Wrong End table widths'
    none=$null; direct=$null; staleHeader='Wrong body for EndTitle*'; staleLink='Wrong body for FootTitle*'
    staleSecond='Wrong body for SecondMemo*'; flat='Missing Foot table'; width='Wrong Foot table widths'; header='Wrong End table widths'
    merge='Wrong Foot merged cells'; picture='Missing nested End image'; anchor='Wrong Foot link cell'
    address='Wrong link for EndHeader*'; cell='Wrong body for FootHeader*'
    sequence="Unexpected inline pictures in note 'Foot badge'"; label='Unexpected note numbering'
}
foreach ($fault in $noteFaults.Keys) {
    $stage = if ($fault -in 'accepted','badSplit','oldTitle') { 'accepted' }
             elseif ($fault -eq 'rejected') { 'rejected' }
             elseif ($fault -in 'grid','oldGrid','lostRow','staleEnd','shifted','rightWidth') { 'grid' }
             elseif ($fault -in 'direct','staleHeader','staleLink','staleSecond') { 'direct' }
             else { 'preserved' }
    $foot = New-NoteTableSample Foot 1 FirstNote
    $end = New-NoteTableSample End 4 LastNote
    $second = @{Reference=@{Start=7;End=8}; Range=@{Text='SecondNote';InlineShapes=@{Count=0};Hyperlinks=@{Count=0}}}
    if ($stage -ne 'preserved') {
        foreach ($note in $foot,$end) {
            $note.Range.Text = $note.Range.Text.Replace('Header','Title').Replace('Left','West').Replace('After','Final').Replace('Note','Link')
        }
        $second.Range.Text = 'SecondMemo'
    }
    if ($stage -in 'grid','accepted','rejected') {
        $foot.Range.Text = "FootTitle`aCenter`aEast`aFootWest`aBridge`rLower`aFootTop`rFirstLink`aNestedRow`aBand`a`aFootBottom`aFootFinal"
        $end.Range.Text = "EndTitle`aEndTop`rLastLink`aEndFinal"
        if ($stage -eq 'accepted') {
            $foot.Range.Text = $foot.Range.Text.Replace('Title','Topic').Replace('Link','Page')
            $end.Range.Text = $end.Range.Text.Replace('LastLink','LastPage')
            $second.Range.Text = 'SecondIdea'
        }
        if ($stage -ne 'grid') {
            $link = $end.Range.Hyperlinks.Item(1)
            $end.Range.Hyperlinks = New-WordCollection @($link,$link.Clone())
        }
        $footTable = $foot.Range.Tables.Item(1)
        $endTable = $end.Range.Tables.Item(1)
        $footTable.Range.Cells = New-NoteCells '1,1,72','1,2,114','1,3,114','2,1,72','2,2,114','2,3,114','3,3,114','4,2,114','4,3,114'
        $endTable.Range.Cells = New-NoteCells '1,1,114','2,1,114'
    }
    $doc = [pscustomobject]@{Footnotes=New-WordCollection @($foot,$second); Endnotes=New-WordCollection @($end)}
    $doc.Footnotes | Add-Member NoteProperty StartingNumber 4
    $doc.Endnotes | Add-Member NoteProperty StartingNumber 2
    $doc | Add-Member ScriptMethod Repaginate {}
    $doc | Add-Member ScriptMethod Range { param($a,$b) @{Text='!_Al_Me_T'.Substring($a,$b-$a)} }
    switch ($fault) {
        'badSplit' { $end.Range.Hyperlinks.Item(2).Address='https://example.org/bad' }
        'oldTitle' { $foot.Range.Text=$foot.Range.Text.Replace('Topic','Title') }
        'oldGrid' { $footTable.Range.Cells.Count=4 }
        'shifted' { $footTable.Range.Cells.Item(7).ColumnIndex=2 }
        'rightWidth' { $footTable.Range.Cells.Item(9).Width=72 }
        'lostRow' { $foot.Range.Text=$foot.Range.Text.Replace('NestedRow','') }
        'staleEnd' { $endTable.Range.Cells.Item(2).Width=72 }
        'staleHeader' { $end.Range.Text=$end.Range.Text.Replace('Title','Header') }
        'staleLink' { $foot.Range.Text=$foot.Range.Text.Replace('FirstLink','FirstNote') }
        'staleSecond' { $second.Range.Text='SecondNote' }
        'flat' { $foot.Range.Tables.Count=0 }
        'width' { $foot.Range.Tables.Item(1).Range.Cells.Item(2).Width=65 }
        'header' { $end.Range.Tables.Item(1).Range.Cells.Item(1).Width=72 }
        'merge' { $foot.Range.Tables.Item(1).Range.Cells.Item(4).RowIndex=2 }
        'picture' { $end.Range.InlineShapes.Item(1).Range.Cells=New-WordCollection @(@{NestingLevel=1}) }
        'anchor' { $foot.Range.Hyperlinks.Item(1).Range.Cells=New-WordCollection @(@{Range=@{Start=41}}) }
        'address' { $end.Range.Hyperlinks.Item(1).Address='https://example.org/footnote' }
        'cell' { $foot.Range.Text=$foot.Range.Text.Replace('FootLeft','FootRight') }
        'sequence' { $doc.Footnotes.Entries=@($second,$foot) }
        'label' { $doc.Endnotes.StartingNumber=3 }
    }
    $record = @{}
    $failure = $null
    try { Test-WordCitations $doc $true -NoteStage $stage } catch { $failure=$_.Exception.Message }
    if (!$noteFaults[$fault]) {
        if ($failure -or $record.notes.Count -ne 3) { throw "Unexpected note table failure $failure" }
        if ($fault -eq 'none') {
            $numberingCases = @($spellingCases.PSObject.Properties)
            if (!$numberingCases.Count) { throw 'Missing note numbering cases' }
            foreach ($entry in $numberingCases) {
                $name = $entry.Name
                $foot, $end = $entry.Value[2,4]
                $doc.Footnotes.StartingNumber = $foot
                $doc.Endnotes.StartingNumber = $end
                Test-WordCitations $doc $true -NoteStage $stage -Variant $name
                foreach ($group in 'Footnotes','Endnotes') {
                    $doc.$group.StartingNumber++
                    try {
                        Test-WordCitations $doc $true -NoteStage $stage -Variant $name
                        throw "Missed incorrect $group start for $name"
                    } catch {
                        if ($_.Exception.Message -ne 'Unexpected note numbering') { throw }
                    }
                    $doc.$group.StartingNumber--
                }
            }
        }
    } elseif (!$record.notes -or $failure -cnotlike $noteFaults[$fault]) {
        throw "Unexpected result for note table fault $fault ($failure)"
    }
}
Write-Output "Verified Word note tables, $($numberingCases.Count) numbering variants and $($numberingCases.Count * 2) incorrect starts"

function New-NoteRange([string[]]$parts) {
    $changes = New-WordCollection @(foreach ($part in $parts) {
        @{Type=if ($part[0] -eq '+') {1} else {2}; Author='Lee'; Range=@{Text=$part.Substring(1)}}
    })
    $changes | Add-Member NoteProperty Applied ''
    $changes | Add-Member ScriptMethod AcceptAll { $this.Count=0; $this.Applied='Accept' }
    $changes | Add-Member ScriptMethod RejectAll { $this.Count=0; $this.Applied='Reject' }
    @{Range=@{Revisions=$changes}}
}
$noteDecisions = [ordered]@{
    Accept=$null; Reject=$null; Open=$null; author='Unexpected note author'
    stale='Wrong note revisions'; missing='Wrong note revisions'; pending='Unresolved note revisions'
}
foreach ($trial in $noteDecisions.Keys) {
    $decision = if ($noteDecisions[$trial]) { 'Accept' } else { $trial }
    $first = New-NoteRange '-itle','+opic','-Link','+Page'
    $second = New-NoteRange '-Memo','+Idea'
    $end = New-NoteRange '-Link','+Page'
    $doc = @{Footnotes=New-WordCollection @($first,$second); Endnotes=New-WordCollection @($end)}
    switch ($trial) {
        'Open' { foreach ($note in $first,$end,$second) { $note.Range.Revisions.Count=0 } }
        'author' { $end.Range.Revisions.Item(1).Author='Other' }
        'stale' { $first.Range.Revisions.Item(3).Range.Text='Lost' }
        'missing' { $second.Range.Revisions.Count=1 }
        'pending' { $end.Range.Revisions | Add-Member ScriptMethod AcceptAll {} -Force }
    }
    $record = @{}
    $errorText = $null
    try { Invoke-WordNoteDecision $doc $record $decision 'Lee' } catch { $errorText=$_.Exception.Message }
    if ($errorText -cne $noteDecisions[$trial]) { throw "Wrong note decision result $trial ($errorText)" }
    if (!$errorText -and $decision -ne 'Open') {
        if ($record.marks.Count -ne 8) { throw 'Missing Word note revisions' }
        foreach ($note in $first,$end,$second) {
            if ($note.Range.Revisions.Applied -ne $decision) { throw "Wrong decision on note $decision" }
        }
    }
}
Write-Output 'Verified three Word note review modes and four failure controls'

foreach ($fault in 'none','missing','outside','empty','different') {
    $code = if ($fault -eq 'different') { 'SEQ Other \n' } else { ' SEQ Figure \n ' }
    $target = @{Tables=@{Count=1};Fields=New-WordCollection @(@{Code=@{Text=$code}})}
    if ($fault -eq 'empty') { $target.Fields.Count = 0 }
    if ($fault -eq 'outside') { $target.Tables.Count = 0 }
    $marks = [pscustomobject]@{ShowHidden=$false; Present=($fault -ne 'missing'); Target=$target}
    $marks | Add-Member ScriptMethod Exists {
        param($name) $this.ShowHidden -and $this.Present -and $name -ceq '_RefTarget'
    }
    $marks | Add-Member ScriptMethod Item { param($name) @{Range=$this.Target} }
    $problem = $null
    try { Assert-WordSequenceBookmark @{Bookmarks=$marks} } catch { $problem = $_.Exception.Message }
    $expected = switch ($fault) {
        'none' { $null }
        'missing' { 'Missing SEQ bookmark' }
        default { 'Wrong SEQ bookmark target' }
    }
    if ($marks.ShowHidden -or $problem -ne $expected) { throw "Word bookmark fault $fault ($problem)" }
}
Write-Output 'Verified simulated Word SEQ bookmark and four failure controls'

foreach ($stem in 'folio-crossrefs','folio-crossrefs-edited','folio-ranges','folio-ranges-edited') {
    $values = switch ($stem) {
        'folio-crossrefs' { 'Part 2.a) below','a) below','a) above','Part 2.a) above','2.a)','Leaf' }
        'folio-crossrefs-edited' { 'Part 1.a) below','a) below','a) above','Part 1.a) above','1.a)','Leaf' }
        default { 'below','5','20','6','4','14','above','14','4','10','92','5' }
    }
    foreach ($fault in 'none','missing','stale','order') {
        $entries = @($values | ForEach-Object { @{ Code=@{Text=' probe '}; Result=@{Text=$_} } })
        switch ($fault) {
            'missing' { $entries = $entries[1..($entries.Count-1)] }
            'stale' { $entries[-1].Result.Text = '997' }
            'order' { $entries[1],$entries[2] = $entries[2],$entries[1] }
        }
        $trace = [ordered]@{}
        $errorMessage = $null
        try { Assert-WordReferences @{Fields=(New-WordCollection $entries)} $stem $trace }
        catch { $errorMessage = $_.Exception.Message }
        if (($fault -eq 'none') -ne ($null -eq $errorMessage) -or
            $trace.field_results.Count -ne $entries.Count -or $trace.field_results[0].code -cne 'probe') {
            throw "Word field results $stem $fault ($errorMessage)"
        }
    }
}
Write-Output 'Verified four simulated Word field updates and twelve failure controls'

foreach ($fault in 'none','count','start','restart','moved','anchor','note','missing') {
    $entries = foreach ($page in 2,2,3,6) {
        $reference = [pscustomobject]@{Page=$page}
        $reference | Add-Member ScriptMethod Information { param($kind) if ($kind -eq 3) { $this.Page } }
        $start = [pscustomobject]@{Page=$page; EndPage=$page+2; Collapsed=$false}
        $start | Add-Member ScriptMethod Collapse { param($where) $this.Collapsed = $where -eq 1 }
        $start | Add-Member ScriptMethod Information {
            param($kind)
            if ($kind -eq 3 -and $this.Collapsed) { $this.Page } else { $this.EndPage }
        }
        @{Reference=$reference; Range=@{Duplicate=$start}}
    }
    $notes = New-WordCollection $entries
    $notes | Add-Member NoteProperty NumberingRule 2
    $notes | Add-Member NoteProperty StartingNumber 5
    $trace = @{numbering=@{anchors=@(@(2,5),@(2,6),@(3,5),@(6,5)); starts=@(@(2,5),@(2,6),@(3,5),@(6,5))}}
    switch ($fault) {
        'count' { $notes.Count=3 }
        'start' { $notes.StartingNumber=1 }
        'restart' { $notes.NumberingRule=0 }
        'moved' { $entries[2].Range.Duplicate.Page=4 }
        'anchor' { $trace.numbering.anchors[2][0]=4 }
        'note' { $trace.numbering.starts[2][0]=4 }
        'missing' { $trace.numbering.starts=@() }
    }
    $problem=$null
    try { Assert-WordLongBody @{Footnotes=$notes} $trace } catch { $problem=$_.Exception.Message }
    if (($fault -eq 'none') -ne ($null -eq $problem) -or $trace.body_notes.pages.Count -ne $notes.Count) {
        throw "Word long paragraph $fault ($problem)"
    }
}
Write-Output 'Verified simulated Word footnote pages and seven failure controls'

foreach ($stem in 'column-note-next','column-note-next-unequal-edited','column-note-next-three') {
    $count = if ($stem -like '*three') { 4 } elseif ($stem -like '*unequal*') { 3 } else { 2 }
    foreach ($fault in 'none','break','column-count','sections','field','order','cache','blank') {
        $parts = foreach ($i in 1..$count) {
            @{PageSetup=@{SectionStart=[int]($i -gt 1); TextColumns=@{Count=2+[int]($count -eq 4)}}}
        }
        $fields = foreach ($code in (@('PAGE','SECTIONPAGES','NUMPAGES') * ($count+1))) {
            @{Code=@{Text=" $code "}; Result=@{Text='6'}}
        }
        switch ($fault) {
            'break' { $parts[-1].PageSetup.SectionStart=2 }
            'column-count' { $parts[0].PageSetup.TextColumns.Count=1 }
            'sections' { $parts += $parts[-1] }
            'field' { $fields = $fields[1..($fields.Count-1)] }
            'order' { $fields[1],$fields[2] = $fields[2],$fields[1] }
            'cache' { $fields[-2].Result.Text='999' }
            'blank' { $fields[0].Result.Text='' }
        }
        $sample = @{Sections=New-WordCollection $parts; Fields=New-WordCollection $fields}
        $trace = @{}
        $problem = $null
        try { Assert-WordColumnSections $sample $stem $trace } catch { $problem=$_.Exception.Message }
        if (($fault -eq 'none') -ne ($null -eq $problem) -or
            $trace.column_sections.Count -ne $parts.Count -or $trace.field_results.Count -ne $fields.Count) {
            throw "Word column sections $stem $fault ($problem)"
        }
    }
}
Write-Output 'Verified three simulated Word column layouts and 21 failure controls'

foreach ($fault in 'none','break','word','gap','width','separator','count','sections','third-width','last-gap','single-width','single-rule') {
    $expected = @(@{first='X00000';widths=@(194)}, @{first='X00030';widths=108,66},
        @{first='X00060';widths=51.33,51.33,51.33})
    $parts = foreach ($item in $expected) {
        $columns = New-WordCollection @(foreach ($width in $item.widths) { @{Width=$width;SpaceAfter=20} })
        $columns | Add-Member NoteProperty LineBetween (-[int]($item.widths.Count -gt 1))
        @{PageSetup=@{SectionStart=0;TextColumns=$columns}; Range=@{Text=$item.first+' text'}}
    }
    switch ($fault) {
        'break' { $parts[1].PageSetup.SectionStart=1 }
        'word' { $parts[1].Range.Text='X00031' }
        'gap' { $columns.Item(1).SpaceAfter=10 }
        'width' { $columns.Item(2).Width=108 }
        'single-width' { $parts[0].PageSetup.TextColumns.Item(1).Width=108 }
        'single-rule' { $parts[0].PageSetup.TextColumns.LineBetween=-1 }
        'third-width' { $columns.Item(3).Width=66 }
        'last-gap' { $columns.Item(2).SpaceAfter=12 }
        'separator' { $columns.LineBetween=0 }
        'count' { $columns.Count=1 }
        'sections' { $parts += $parts[-1] }
    }
    $trace = @{}
    $problem = $null
    try { Assert-WordContinuousColumns @{Sections=New-WordCollection $parts} $trace $expected }
    catch { $problem=$_.Exception.Message }
    if (($fault -eq 'none') -ne ($null -eq $problem) -or
        (!$problem -and ($trace.column_sections.Count -ne 3 -or $trace.column_sections[0].gaps.Count -ne 0 -or
            $trace.column_sections[1].widths[0] -ne 108 -or
            $trace.column_sections[2].widths.Count -ne 3 -or $trace.column_sections[2].gaps.Count -ne 2))) {
        throw "Word continuous columns $fault ($problem)"
    }
}
Write-Output 'Verified simulated Word continuous sections and eleven failure controls'

function New-WordRunningSample {
    $sections = foreach ($i in 1,2) {
        $tabs = New-WordCollection @(@{Alignment=4;Position=60}, @{Alignment=1;Position=120}, @{Alignment=2;Position=240})
        $title = @{Range=@{Text="Atlas`tNΩ文Z`tEast`r"; ParagraphFormat=@{Alignment=0; SpaceAfter=3
            LeftIndent=18; FirstLineIndent=-6; LineSpacing=16; LineSpacingRule=4; TabStops=$tabs}}}
        $middle = @{Range=@{Text='Page'; ParagraphFormat=@{Alignment=1}}}
        $signature = @{Range=@{Text='Ledger'; ParagraphFormat=@{Alignment=2; SpaceBefore=4
            RightIndent=12; FirstLineIndent=0; LineSpacing=14; LineSpacingRule=3
            TabStops=New-WordCollection @(@{Alignment=4;Position=120})}}}
        $header = @{LinkToPrevious=($i -eq 2); Range=@{Paragraphs=New-WordCollection @($title,$middle)}}
        $footer = @{LinkToPrevious=($i -eq 2); Range=@{Paragraphs=New-WordCollection @($middle,$signature)}}
        @{PageSetup=@{HeaderDistance=20; FooterDistance=20}
          Headers=New-WordCollection @($header); Footers=New-WordCollection @($footer)}
    }
    @{Sections=New-WordCollection $sections}
}
$observed = @{}
Assert-WordRunningParts (New-WordRunningSample) $observed
if ($observed.running.Count -ne 4 -or !$observed.running[3].linked) { throw 'Missing running text observations' }
foreach ($fault in 'unlinked','collapsed','distance','alignment','spacing','title','hanging','line','rule','stop','kind','bar','lostBar') {
    $sample = New-WordRunningSample
    $second = $sample.Sections.Item(2)
    $header = $second.Headers.Item(1)
    $footer = $second.Footers.Item(1).Range.Paragraphs
    switch ($fault) {
        unlinked { $header.LinkToPrevious = $false }
        collapsed { $footer.Count = 1 }
        distance { $second.PageSetup.HeaderDistance = 36 }
        alignment { $footer.Item(1).Range.ParagraphFormat.Alignment = 2 }
        spacing { $footer.Item(2).Range.ParagraphFormat.SpaceBefore = 0 }
        title { $header.Range.Paragraphs.Item(1).Range.Text = "atlas`tNorth`tEast" }
        hanging { $header.Range.Paragraphs.Item(1).Range.ParagraphFormat.FirstLineIndent = 6 }
        line { $footer.Item(2).Range.ParagraphFormat.LineSpacing = 20 }
        rule { $footer.Item(2).Range.ParagraphFormat.LineSpacingRule = 4 }
        stop { $header.Range.Paragraphs.Item(1).Range.ParagraphFormat.TabStops.Item(2).Position = 180 }
        bar { $footer.Item(2).Range.ParagraphFormat.TabStops.Item(1).Alignment = 0 }
        lostBar { $footer.Item(2).Range.ParagraphFormat.TabStops.Count = 0 }
        kind { $header.Range.Paragraphs.Item(1).Range.ParagraphFormat.TabStops.Item(1).Alignment = 0 }
    }
    try { Assert-WordRunningParts $sample @{} }
    catch {
        if ($_.Exception.Message -notmatch '^Unexpected Word (header|footer)') { throw }
        continue
    }
    throw "Accepted Word running text fault $fault"
}
Write-Output 'Verified simulated Word running text and thirteen failure controls'

function New-AnchorDocument {
    $items = @()
    foreach ($name in 'Paper','Content','Simple','Square','Tight','Through','TopBottom','Front','Back',
            'InOdd','InEven','OutOdd','OutEven','GutterOdd','GutterEven','EdgeOdd','EdgeEven') {
        $page = $items.Count
        $range = [pscustomobject]@{Page=$page}
        $range | Add-Member ScriptMethod Information { param($index) if ($index -ne 3) { throw 'Wrong page query' }; $this.Page }
        $axis = switch -Wildcard ($name) {
            'In*' { 0,-999994,75,84 }
            'Out*' { 0,-999993,75,84 }
            'Gutter*' { 6,-999995,18,24 }
            'Edge*' { 7,-999995,18,24 }
            default { 0,0,75,84 }
        }
        $items += @{AlternativeText=$name; Anchor=$range; RelativeHorizontalPosition=$axis[0]
                    RelativeVerticalPosition=$axis[0]; Left=$axis[1]; Top=$axis[1]; Width=$axis[2]; Height=$axis[3]}
    }
    $collection = [pscustomobject]@{Values=$items; Count=$items.Count}
    $collection | Add-Member ScriptMethod Item { param($i) $this.Values[$this.Count-$i] }
    return @{Shapes=$collection}
}
Assert-WordAnchors (New-AnchorDocument) @{}
foreach ($fault in 'page','inside','outside','axis','width','duplicate','missing') {
    $doc = New-AnchorDocument
    $frames = $doc.Shapes.Values
    switch ($fault) {
        page { $frames[10].Anchor.Page = 9 }
        inside { $frames[9].Left = -999998 }
        outside { $frames[12].Top = -999997 }
        axis { $frames[13].RelativeVerticalPosition = 4 }
        width { $frames[16].Width = 75 }
        duplicate { $frames[14].AlternativeText = 'GutterOdd' }
        missing { $doc.Shapes.Count = 16 }
    }
    $rejected = $false
    try { Assert-WordAnchors $doc @{} } catch { $rejected = $true }
    if (!$rejected) { throw "Word missed the $fault anchor fault" }
}
Write-Output 'Verified simulated Word picture anchors and seven failure controls'

function New-WordTabSample {
    $app = [pscustomobject]@{symbols=@{17=';'; 18=','; 19='.'}}
    $app | Add-Member ScriptMethod International { param([int]$index) $this.symbols[$index] }
    $values = @('14.75','123456.75','42kg','465.75',"`t76.03",'93.5',(('W'*34)+' '+('W'*22)+"`tLast"))
    $cells = @(for ($i=0; $i -lt $values.Length; $i++) {
        $stops = @(@{CustomTab=$false; Position=36; Alignment=0})
        if ($i -eq 5) { $stops += @{CustomTab=$true; Position=90; Alignment=0} }
        if ($i -eq 6) {
            $stops += @{CustomTab=$true; Position=360; Alignment=0}
            $stops += @{CustomTab=$true; Position=456; Alignment=2}
        } else {
            $stops += @{CustomTab=$true; Position=180; Alignment=3}
        }
        $paragraphs = [pscustomobject]@{stops=$stops}
        $paragraphs | Add-Member ScriptMethod Item { param($i) @{TabStops=$this.stops} }
        @{Range=@{Text=$values[$i]+"`r`a"; Paragraphs=$paragraphs}}
    })
    $table = [pscustomobject]@{Rows=@{Count=7}; Cells=$cells}
    $table | Add-Member ScriptMethod Cell { param($i,$j) $this.Cells[$i-1] }
    $tables = [pscustomobject]@{Count=1; Table=$table}
    $tables | Add-Member ScriptMethod Item { param($i) $this.Table }
    @{Tables=$tables; Application=$app}
}

$observed = @{}
foreach ($invalid in '',',') {
    $sample = New-WordTabSample
    $sample.Application.symbols[17] = $invalid
    try {
        Read-WordSeparators $sample @{}
        throw 'Accepted an absent or conflicting Word list separator'
    } catch {
        if ($_.Exception.Message -ne 'Invalid Word list separator') { throw }
    }
}
Assert-WordTabCells (New-WordTabSample) $observed
if ($observed.decimal -cne ',' -or $observed.group -cne '.' -or $observed.list_separator -cne ';' -or $observed.cells.Count -ne 7) {
    throw 'Missing Word tab measurements'
}
foreach ($fault in 'symbol','text','stop','alignment','multiple') {
    $sample = New-WordTabSample
    $cells = $sample.Tables.Table.Cells
    switch ($fault) {
        'symbol' { $sample.Application.symbols[18] = '.' }
        'text' { $cells[0].Range.Text = "`t14.75" }
        'stop' { $cells[3].Range.Paragraphs.stops[1].Position = 192 }
        'alignment' { $cells[4].Range.Paragraphs.stops[1].Alignment = 0 }
        'multiple' { $cells[5].Range.Paragraphs.stops[1].CustomTab = $false }
    }
    try { Assert-WordTabCells $sample @{} }
    catch {
        if ($_.Exception.Message -notmatch 'Invalid Word decimal|Unexpected Word cell') { throw }
        continue
    }
    throw "Accepted Word tab fault $fault"
}
Write-Output 'Verified simulated Word tab stops and five failure controls'

# Check filtered dispatch without opening Office. Both faults must stop before registration.
$inlineFolder = New-Item -ItemType Directory -Path "$Folder/inline-break-readback"
Set-Content -LiteralPath "$inlineFolder/inline-pending.docx" -Value 'changed'
foreach ($fault in 'schema','source') {
    $digest = '0' * 64
    $sdk = if ($fault -eq 'schema') { '1' * 64 } else { $digest }
    @{result='passed'; inline_breaks=@{source_sha256=$digest}; schema=@{inline_break_source=@{sha256=$sdk}}} |
        ConvertTo-Json -Depth 4 | Set-Content -LiteralPath "$Folder/browser-comparison.json"
    $failure = $null
    try {
        & "$PSScriptRoot/../../e2e/tests/check-office-native.ps1" -Folder $Folder -WriterBreaks -FixturePattern inline-pending.docx | Out-Null
    } catch { $failure = $_.Exception.Message }
    $expected = if ($fault -eq 'schema') { 'Missing or stale inline break source' } else { 'Stale Rust output for inline-pending.docx' }
    if ($failure -ne $expected) { throw "Incorrect inline break $fault check ($failure)" }
}

$ada = @{Type=1; Author='Ada'}
$ben = @{Type=2; Author='Ben'}
$insertBen = @{Type=1; Author='Ben'}
$trials = @(
    @('inline-pending','Accept',@($ada,$insertBen),'accepted'),
    @('inline-pending','Reject',@($ada,$insertBen),'rejected'),
    @('inline-pending','Reject',@($ada,$ben),'Unexpected Word revisions for inline-pending'),
    @('inline-pending','Accept',@($insertBen,$ada),'Unexpected Word revisions for inline-pending'),
    @('inline-pending','Accept',@($ada,$insertBen),'Incorrect Word inline page breaks after Accept'),
    @('inline-pending','Reject',@($ada,$insertBen),'Incorrect Word inline page breaks after Reject'),
    @('list-pending','Accept',@(@{Type=2;Author='Reviewer'},@{Type=1;Author='Reviewer'}),'accepted'),
    @('list-pending','Reject',@(@{Type=2;Author='Reviewer'},@{Type=1;Author='Reviewer'}),'rejected'),
    @('list-pending','Reject',@($ada,$ben),'Unexpected Word revisions for list-pending'),
    @('decimal','Open',@(),'decimal'),
    @('decimal','Open',@($ben),'Unexpected Word revisions for decimal'),
    @('pending','Accept',@($ada,$ben),'accepted'),
    @('pending','Reject',@($ada,$ben),'rejected'),
    @('partial','Accept',@($ben),'partial'),
    @('partial','Reject',@($ben),'rejected'),
    @('rejected','Open',@(),'rejected'),
    @('accepted','Open',@(),'accepted'),
    @('pending','Accept',@(),'Unexpected Word revisions for pending'),
    @('partial','Reject',@($ada),'Unexpected Word revisions for partial'),
    @('partial','Accept',@($ben),'Word left unresolved revisions')
)
foreach ($trial in $trials) {
    $stage,$action,$marks,$expected = $trial
    $changes = [pscustomobject]@{Count=$marks.Count; Called='Open'; Marks=$marks; Stuck=($expected -eq 'Word left unresolved revisions')}
    $changes | Add-Member ScriptMethod Item { param($index) $this.Marks[$index-1] }
    $changes | Add-Member ScriptMethod AcceptAll {
        $this.Called = 'Accept'
        if (!$this.Stuck) { $this.Count = 0 }
    }
    $changes | Add-Member ScriptMethod RejectAll { $this.Called = 'Reject'; $this.Count = 0 }
    $observation = @{}
    $gap = if ($action -eq 'Accept') { [string][char]12 } else { '' }
    $second = if ($expected -like 'Incorrect Word inline*') {
        if ($gap) { '' } else { [string][char]12 }
    } else { $gap }
    $document = @{Revisions=$changes; Content=@{Text="N223${gap}M000 M223${second}S000"}}
    try { $actual = Invoke-WordDecision $document $observation $stage $action }
    catch { $actual = $_.Exception.Message }
    if ($actual -cne $expected -or $observation.decision -ne $action -or
        ($actual -notlike 'Unexpected*' -and $changes.Called -ne $action)) {
        throw "Incorrect $stage $action result '$actual' (called $($changes.Called))"
    }
}
Write-Output "Verified $($trials.Count) simulated Word review decisions"

$paragraphs = [pscustomobject]@{Count=2; Labels=@('I.', 'II-G'); Native=1}
$paragraphs | Add-Member ScriptMethod Item {
    param($index)
    @{Range=@{ListFormat=@{ListType=$this.Native; ListString=$this.Labels[$index-1]}}}
}
foreach ($fault in 'none','flattened','missing','case') {
    $paragraphs.Native = [int]($fault -ne 'flattened')
    $report = @{layout=@{labels=@('I.','II-G')}}
    if ($fault -eq 'missing') { $report.layout.labels = @('I.') }
    if ($fault -eq 'case') { $report.layout.labels[1] = 'II-g' }
    try { Assert-WordList @{Paragraphs=$paragraphs} $report }
    catch {
        if ($fault -eq 'none' -or $_.Exception.Message -notmatch 'no native numbering|differs from print') { throw }
        continue
    }
    if ($fault -ne 'none') { throw "Accepted $fault Word list" }
}
Write-Output 'Verified native numbering and three inconsistent list controls'

. "$PSScriptRoot/../../e2e/tests/excel-csv.ps1"
$fields = Join-Path $Folder 'fields.csv'
$inputText = '001,"a,""b""' + "`r`nc`",`r`n=1+2," + [char]0x4E2D + ",last`r`n"
[IO.File]::WriteAllText($fields,$inputText,[Text.UTF8Encoding]::new($false))
$sheet = [pscustomobject]@{UsedRange=@{Rows=@{Count=2}; Columns=@{Count=3}}; Values=@{
    B1=@{Value2="a,`"b`"`nc"}; C1=@{}; C2=@{Value2='last'}
}}
$sheet | Add-Member ScriptMethod Range { param($ref) $this.Values[$ref] }
$worksheets = [pscustomobject]@{Sheet=$sheet}
$worksheets | Add-Member ScriptMethod Item { param($i) $this.Sheet }
$books = [pscustomobject]@{Book=@{Worksheets=$worksheets}; Mode=''; Calls=0}
$books | Add-Member ScriptMethod Open {
    param($file,$links,$readOnly)
    if ($links -ne 0 -or !$readOnly -or $file -notlike '*.csv') { throw 'Wrong CSV open settings' }
    $this.Mode = 'auto'
    $this.Calls++
    return $this.Book
}
$books | Add-Member ScriptMethod OpenText {
    if ($args[0] -notlike '*.txt' -or $args[1] -ne 65001 -or $args[3] -ne 1 -or !$args[8]) { throw 'Wrong CSV import settings' }
    $this.Mode = ($args[12] | ForEach-Object { $_ -join ',' }) -join '/'
    $this.Calls++
}
$books | Add-Member ScriptMethod Item { param($i) $this.Book }
foreach ($mode in 'General','Text','Auto','AutoBom') {
    $file = Join-Path $Folder $(if ($mode -like 'Auto*') { 'probe.csv' } else { 'probe.txt' })
    New-CsvInput $fields $file $mode
    $bytes = [IO.File]::ReadAllBytes($file)
    if (($bytes[0] -eq 239) -ne ($mode -eq 'AutoBom') -or [IO.File]::ReadAllText($file) -cne $inputText) {
        throw "Unexpected encoding for $mode"
    }
    $book = Open-CsvInput $books $file $mode
    $expected = switch ($mode) { 'General' { '1,1/2,1/3,1' }; 'Text' { '1,2/2,2/3,2' }; default { 'auto' } }
    if ($books.Mode -ne $expected) { throw "Unexpected column conversion for $mode" }
    $sheet.Values.A1 = @{Value2=1.0}
    $sheet.Values.A2 = @{Value2=3.0; HasFormula=$true; Formula='=1+2'}
    $sheet.Values.B2 = @{Value2=[string][char]0x4E2D}
    $loss = 'leading-zeros,formula'
    if ($mode -eq 'Text') {
        $sheet.Values.A1 = @{Value2='001'}
        $sheet.Values.A2 = @{Value2='=1+2'}
        $loss = ''
    } elseif ($mode -eq 'Auto') {
        $sheet.Values.B2.Value2 = '?'
        $loss += ',encoding'
    }
    $observation = @{mode=$mode}
    Assert-CsvImport $book $observation
    if (($observation.changes -join ',') -cne $loss) { throw "Incorrect losses for $mode" }
}
if ($books.Calls -ne 4) { throw 'Missing CSV open' }
foreach ($fault in 'Text','encoding','quoted','payload') {
    try {
        switch ($fault) {
            'Text' { Assert-CsvImport $book @{mode='Text'} }
            'encoding' { $sheet.Values.B2.Value2='?'; Assert-CsvImport $book @{mode='AutoBom'} }
            'quoted' { $sheet.Values.B1.Value2='a'; Assert-CsvImport $book @{mode='Auto'} }
            'payload' { Add-Content $fields 'changed'; New-CsvInput $fields $file 'Auto' }
        }
    } catch {
        if ($_.Exception.Message -notmatch 'Explicit CSV|decoding failed|Lost CSV fields|Unexpected CSV payload') { throw }
        continue
    }
    throw "Accepted CSV fault $fault"
}
Write-Output 'Verified four Excel CSV import modes and four failure controls'

. "$PSScriptRoot/../../e2e/tests/excel-filters.ps1"
& {
    $verifier = "$PSScriptRoot/verify_filters.py"
    python -B $verifier $Folder --fixtures
    if ($LASTEXITCODE) { throw 'Filter fixture generation failed' }
    $inputs = Join-Path $Folder filter-fixtures
    $plan = Get-Content -LiteralPath "$inputs/rows.json" -Raw -Encoding UTF8 | ConvertFrom-Json
    $report = Join-Path $Folder mock-filters.jsonl
    $records = foreach ($filename in ($plan.file | Select-Object -Unique)) {
        $scenarios = @($plan | Where-Object file -eq $filename)
        $sheets = [pscustomobject]@{Count=$scenarios.Count; items=@{}}
        $sheets | Add-Member ScriptMethod Item { param($name) $this.items[$name] }
        foreach ($case in $scenarios) {
            $area = switch -Wildcard ($filename) {
                'filtered-*' { @{Column=2; Row=2; Columns=@{Count=3}; Rows=@{Count=8}} }
                'ranked-*'   { @{Column=2; Row=2; Columns=@{Count=2}; Rows=@{Count=9}} }
                default      { @{Column=1; Row=1; Columns=@{Count=2}; Rows=@{Count=$case.end}} }
            }
            $state = [pscustomobject]@{Range=$area; plan=$case; step=-1; visible=$case.rows[0]}
            $state | Add-Member ScriptMethod Item { param($i) @{Hidden=($i -notin $this.visible)} }
            $state | Add-Member ScriptMethod ApplyFilter {
                $this.step++
                $this.visible = $this.plan.rows[$this.step]
            }
            $sheet = [pscustomobject]@{Name=$case.sheet; Rows=$state; AutoFilter=$state}
            $sheet | Add-Member ScriptMethod Range { @{Value2=0; Interior=@{}; Font=@{}} }
            $sheet | Add-Member ScriptMethod Calculate {}
            $sheet | Add-Member ScriptMethod ShowAllData { $this.Rows.visible = $this.Rows.plan.cleared }
            $sheets.items[$case.sheet] = $sheet
        }
        $digest = (Get-FileHash -LiteralPath "$inputs/$filename").Hash.ToLowerInvariant()
        @{application='Excel'; provider='Microsoft Office'; version='16.0'; result='passed'; stage='complete'; simulated=$true
          server=@{provider='Microsoft Office'; executable='EXCEL.EXE'}
          file=$filename; source_sha256=$digest; input_sha256=$digest
          sheets=@(Read-ExcelFilters @{Worksheets=$sheets} $scenarios)}
    }
    if ($records.Count -ne 22 -or $plan.Count -ne 27 -or (Convert-FilterColor 0xDD2233) -ne 0x3322DD) {
        throw 'Incorrect filter coverage or Excel color conversion'
    }
    foreach ($fault in 'row','edit','sheet','provider','file','source','none') {
        $copy = ConvertFrom-Json -InputObject (ConvertTo-Json -InputObject $records -Depth 8)
        switch ($fault) {
            'row'      { $copy[0].sheets[0].refreshed = @(3) }
            'edit'     { $copy[0].sheets[0].edits[0].values.C3 = 40 }
            'sheet'    { $copy[0].sheets = @() }
            'provider' { $copy[0].server.provider = 'WPS' }
            'file'     { $copy = $copy[0..20] }
        }
        $copy | ForEach-Object { $_ | ConvertTo-Json -Depth 8 -Compress } | Set-Content $report -Encoding utf8
        if ($fault -eq 'source') {
            $actual = python -B $verifier $report --excel 2>&1
            if ("$actual" -notmatch 'Unexpected Excel evidence source') { throw "Unexpected replay error $actual" }
        } else {
            $actual = python -B -c @'
from pathlib import Path
import sys
sys.path.insert(0, sys.argv[1])
from verify_filters import verify_excel
result = verify_excel(Path(sys.argv[2]), simulated=True)
assert not result["differences"], result
'@ $PSScriptRoot $report 2>&1
        }
        if (($LASTEXITCODE -eq 0) -ne ($fault -eq 'none')) { throw "Unexpected Excel result $fault $actual" }
    }
}
Write-Output 'Verified Excel filter replay across 27 sheets and six failure controls'

. "$PSScriptRoot/../../e2e/tests/excel-values.ps1"
& {
    $sheet = [pscustomobject]@{cells=@{}; Columns=[pscustomobject]@{ColumnWidth=0}}
    $sheet.Columns | Add-Member ScriptMethod Item { $this }
    $sheet | Add-Member ScriptMethod Range { param($address) $this.cells[$address] }
    $sheet | Add-Member ScriptMethod Item { $this }
    $book = [pscustomobject]@{Worksheets=$sheet; Application=[pscustomobject]@{}; Date1904=$false}
    $book.Application | Add-Member ScriptMethod CalculateFullRebuild {}
    $cells = $sheet.cells
    foreach ($mode in 'dates-1900','dates-1904') {
        $book.Date1904 = $mode -eq 'dates-1904'
        $days = if ($book.Date1904) { '', '1904-01-02','1904-02-29','1904-03-01','1904-03-31 12:00','','' }
                else { '', '1900-01-01','1900-02-28','1900-02-29','1900-03-30 12:00','','' }
        $i = 0
        foreach ($a in 0,1,59,60,61,61.00000142361111,61.5) {
            ++$i
            $cells["A$i"] = @{Value2=[double]$a; Text=$days[$i-1]}
            $cells["B$i"] = @{Value2=[double]$a+1; Formula="=A$i+1"; HasFormula=$true}
        }
        Assert-ExcelValues $book $mode $false @{}
        $cells.A5.Value2 = 90.5
        $cells.B5.Value2 = 91.5
        Assert-ExcelValues $book $mode $true @{}
    }
    foreach ($fault in 'epoch','format','serial','cache','formula','empty','blank','leading') {
        $mode = 'dates-1904'
        if ($fault -in 'empty','blank','leading') {
            $mode = 'values'
            $cells.A1 = @{Value2=$null}
            $cells.B1 = @{Value2=''}
            $cells.C1 = @{Value2='00123'}
            Assert-ExcelValues $book $mode $true @{}
        }
        switch ($fault) {
            'epoch' { $mode = 'dates-1900' }
            'format' { $cells.A5.Text += ':00' }
            'serial' { $cells.A5.Text = $days[4]; $cells.A1.Value2 = $null }
            'cache' { $cells.A1.Value2 = 0.0; $cells.B5.Value2 = 62.0 }
            'formula' { $cells.B5.Value2 = 91.5; $cells.B6.HasFormula = $false }
            'empty' { $cells.B1.Value2 = $null }
            'blank' { $cells.A1.Value2 = '' }
            'leading' { $cells.C1.Value2 = 123.0 }
        }
        try { Assert-ExcelValues $book $mode $true @{} }
        catch {
            if ($_.Exception.Message -notmatch 'Incorrect epoch|Wrong A5|Incorrect type|B1 lost|A1 must|C1 lost') { throw }
            continue
        }
        throw "Accepted Excel value fault $fault"
    }
}
Write-Output 'Verified Excel value checks and eight failure controls'

. "$PSScriptRoot/../../e2e/tests/powerpoint-table.ps1"
& {
    function New-TrackList($values) {
        $tracks = [pscustomobject]@{ Count=3; Values=$values }
        $tracks | Add-Member ScriptMethod Item {
            param($i)
            $points = $this.Values[$i-1] * 0.75
            return @{ Width=$points; Height=$points }
        }
        return $tracks
    }
    foreach ($case in 'original','saved','edited','row','width','height','offset','label') {
        $table = [pscustomobject]@{
            Rows=New-TrackList @(50,40,90)
            Columns=New-TrackList @(160,200,240)
            Labels=@{'1,1'='Merged';'1,3'='Tall';'3,1'='Wide';'3,3'='End'}
        }
        $table | Add-Member ScriptMethod Cell {
            param($r,$c)
            return @{Shape=@{TextFrame=@{TextRange=@{Text=$this.Labels["$r,$c"]}}}}
        }
        $shape = @{ Left=90; Top=360; Table=$table }
        $shapes = [pscustomobject]@{TableShape=$shape}
        $shapes | Add-Member ScriptMethod Item { param($i) if ($i -eq 4) { $this.TableShape } }
        $file = 'merged-bands-edited.pptx'
        if ($case -in 'original','saved') {
            $file = if ($case -eq 'original') { 'merged-bands.pptx' } else { 'merged-bands-saved.pptx' }
            $table.Rows.Values = 50,70,60
            $table.Columns.Values = 160,260,180
        }
        switch ($case) {
            'row' { $table.Rows.Count = 2 }
            'width' { $table.Columns.Values = 160,260,180 }
            'height' { $table.Rows.Values = 50,70,60 }
            'offset' { $shape.Left = 0 }
            'label' { $table.Labels['3,3'] = '' }
        }
        $valid = $case -in 'original','saved','edited'
        try { Test-MergedSlideTable @{Shapes=$shapes} 3 $file @{} }
        catch {
            if ($valid -or $_.Exception.Message -notmatch 'Incorrect merged table|Unexpected merged table offset|Wrong merged table track') { throw }
            continue
        }
        if (!$valid) { throw "Accepted PowerPoint table fault $case" }
    }
}
Write-Output 'Verified PowerPoint merged tables and five failure controls'
