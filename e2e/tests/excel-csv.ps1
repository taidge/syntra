# Only the independently checked arithmetic example is eligible for Excel inference.
function New-CsvInput([string]$Source, [string]$Path, [string]$Mode) {
    $bytes = [IO.File]::ReadAllBytes($Source)
    $example = '001,"a,""b""' + "`r`nc`",`r`n=1+2," + [char]0x4E2D + ",last`r`n"
    if ([Convert]::ToBase64String($bytes) -cne [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($example))) {
        throw 'Unexpected CSV payload'
    }
    if ($Mode -eq 'AutoBom') {
        $bytes = [byte[]]([Text.Encoding]::UTF8.GetPreamble() + $bytes)
    }
    [IO.File]::WriteAllBytes($Path, $bytes)
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($Path)) -cne [Convert]::ToBase64String($bytes)) {
        throw 'CSV bytes changed before opening'
    }
}

function Open-CsvInput($Books, [string]$Path, [string]$Mode) {
    if ($Mode -in 'Auto','AutoBom') { return $Books.Open($Path, 0, $true) }
    # Same UTF-8 bytes with a .txt extension to select the delimited text importer.
    $type = if ($Mode -eq 'Text') { 2 } else { 1 } # xlTextFormat / xlGeneralFormat
    $fields = @(@(1,$type),@(2,$type),@(3,$type))
    [void]$Books.OpenText($Path, 65001, 1, 1, 1, $false, $false, $false, $true, $false, $false,
                          [Type]::Missing, $fields)
    return $Books.Item(1)
}

function Assert-CsvImport($Book, $Record) {
    $sheet = $Book.Worksheets.Item(1)
    $cells = @{}
    foreach ($ref in 'A1','B1','C1','A2','B2','C2') {
        $cell = $sheet.Range($ref)
        $cells[$ref] = @{
            value = $cell.Value2
            text = $cell.Text
            formula = if ($cell.HasFormula) { $cell.Formula } else { $null }
        }
    }
    $Record.cells = $cells
    $Record.rows = $sheet.UsedRange.Rows.Count
    $Record.columns = $sheet.UsedRange.Columns.Count
    if ($Record.rows -ne 2 -or $Record.columns -ne 3 -or
        ([string]$cells.B1.value).Replace("`r`n","`n") -cne "a,`"b`"`nc" -or
        $null -ne $cells.C1.value -or $cells.C2.value -cne 'last') { throw 'Lost CSV fields or quoted newline' }
    $Record.changes = @(
        if ($cells.A1.value -isnot [string] -and $cells.A1.value -eq 1) { 'leading-zeros' }
        elseif ($cells.A1.value -isnot [string] -or $cells.A1.value -cne '001') { throw 'Unexpected CSV identifier' }
        if ($cells.A2.formula -ceq '=1+2' -and $cells.A2.value -isnot [string] -and $cells.A2.value -eq 3) { 'formula' }
        elseif ($cells.A2.formula -or $cells.A2.value -cne '=1+2') { throw 'Unexpected CSV formula' }
        if ($cells.B2.value -cne [string][char]0x4E2D) { 'encoding' }
    )
    if ($Record.mode -eq 'Text' -and $Record.changes.Count) { throw 'Explicit CSV text import changed values' }
    if ($Record.mode -ne 'Auto' -and 'encoding' -in $Record.changes) { throw 'CSV UTF-8 decoding failed' }
}
