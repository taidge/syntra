# X01. Keep Excel's live values distinct from the stored OOXML caches.
function Assert-ExcelValues($Book, [string]$Mode, [bool]$Edited, $Sample) {
    $sheet = $Book.Worksheets.Item(1)
    $Book.Application.CalculateFullRebuild()
    if ($Mode -like 'values*') {
        $Sample.cells = @{}
        foreach ($address in 'A1','B1','C1') {
            $cell = $sheet.Range($address)
            $Sample.cells[$address] = @{value=$cell.Value2; formula=[bool]$cell.HasFormula}
        }
        $cells = $Sample.cells
        if ($null -ne $cells.A1.value -or $cells.A1.formula) { throw 'A1 must be blank' }
        if ($cells.B1.value -isnot [string] -or $cells.B1.value.Length -or $cells.B1.formula) {
            throw 'B1 lost its empty text type'
        }
        if ($cells.C1.value -isnot [string] -or $cells.C1.value -cne '00123' -or $cells.C1.formula) {
            throw 'C1 lost its leading zeroes or text type'
        }
        return
    }

    $later = $Mode -eq 'dates-1904'
    $Sample.date1904 = [bool]$Book.Date1904
    if ($Sample.date1904 -ne $later) { throw "Incorrect epoch for $Mode" }
    $sheet.Columns.Item(1).ColumnWidth = 32
    $serials = @(0,1,59,60,61,(61 + 123 / 86400000),61.5)
    if ($Edited) { $serials[4] = 90.5 }
    $Sample.rows = @()
    for ($i = 1; $i -le 7; ++$i) {
        $inputCell = $sheet.Range("A$i")
        $outputCell = $sheet.Range("B$i")
        $a = $inputCell.Value2
        $b = $outputCell.Value2
        $Sample.rows += @{a=$a; b=$b; display=$inputCell.Text; formula=$outputCell.Formula}
        if ($a -isnot [double] -or $b -isnot [double] -or $inputCell.HasFormula -or
            !$outputCell.HasFormula -or $outputCell.Formula -cne "=A$i+1" -or
            [math]::Abs($a - $serials[$i-1]) -ge 1e-10 -or [math]::Abs($b - $a - 1) -ge 1e-10) {
            throw "Incorrect type, serial or formula at A$i or B$i"
        }
    }
    $days = if ($later) { '1904-01-02','1904-02-29','1904-03-01' }
            else { '1900-01-01','1900-02-28','1900-02-29' }
    for ($i = 1; $i -le 3; ++$i) {
        if (!$Sample.rows[$i].display.StartsWith($days[$i-1])) { throw "Date display drift at A$($i+1)" }
    }
    if ($Edited) {
        $day = if ($later) { '1904-03-31' } else { '1900-03-30' }
        if ($Sample.rows[4].display -cne "$day 12:00") { throw 'Wrong A5 format or date' }
    }
}

function Test-ExcelValueCopies {
    foreach ($mode in 'dates-1900','dates-1904','values','values-roundtrip') {
        $name = "$mode.xlsx"
        if ($name -notlike $FixturePattern) { continue }
        if (!$producers.$name.sha256) { throw "Missing Rust fixture evidence for $name" }
        Test-OfficeFixture Excel $name {
            param($book)
            $record.initial = @{}
            Assert-ExcelValues $book $mode $false $record.initial
            $sheet = $book.Worksheets.Item(1)
            if ($mode -like 'dates-*') {
                $sheet.Range('A5').NumberFormat = 'yyyy-mm-dd hh:mm'
                $sheet.Range('A5').Value2 = 90.5
            } else {
                $sheet.Range('C1').NumberFormat = '@'
            }
            $book.Application.CalculateFullRebuild()
            $record.stage = 'save'
            $record.saved = Join-Path 'excel-readback' ([IO.Path]::GetFileName($path))
            $saved = Join-Path $Folder $record.saved
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $saved) | Out-Null
            $book.SaveCopyAs($saved)
            $record.stage = 'package'
            $xml = & python -B "$PSScriptRoot/worksheet_values.py" $saved $mode
            if ($LASTEXITCODE) { throw "Invalid saved workbook for $mode" }
            $record.package = $xml | ConvertFrom-Json
            if ($record.package.empty_string_after_save -eq 'blank') { throw 'B1 missing from saved workbook' }
            $record.stage = 'reopen'
            $copy = $book.Application.Workbooks.Open($saved, 0, $true)
            try {
                $record.reopened = @{}
                Assert-ExcelValues $copy $mode $true $record.reopened
            } catch {
                try { $copy.Close(0) } catch { $record.reopenCleanupError = $_.Exception.Message }
                throw
            }
            $record.stage = 'close-copy'
            $copy.Close(0)
        }
    }
}
