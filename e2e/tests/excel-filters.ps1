function Convert-FilterColor([int]$color) {
    (($color -band 255) -shl 16) + ($color -band 65280) + ($color -shr 16)
}

function Get-VisibleFilterRows($sheet, $scenario) {
    foreach ($i in $scenario.start..$scenario.end) {
        $hidden = $sheet.Rows.Item($i).Hidden
        if ($hidden -isnot [bool]) { throw "Missing visibility on row $i" }
        if (!$hidden) { $i }
    }
}

function Read-ExcelFilters($book, $scenarios) {
    if ($book.Worksheets.Count -ne @($scenarios).Count) { throw 'Incorrect worksheet count' }
    foreach ($scenario in $scenarios) {
        $sheet = $book.Worksheets.Item($scenario.sheet)
        $area = $sheet.AutoFilter.Range
        $result = [ordered]@{
            sheet = $sheet.Name
            area = @(($area.Column-1), ($area.Row-1), ($area.Column+$area.Columns.Count-2), ($area.Row+$area.Rows.Count-2))
            opened = @(Get-VisibleFilterRows $sheet $scenario)
        }
        [void]$sheet.AutoFilter.ApplyFilter()
        $result.refreshed = @(Get-VisibleFilterRows $sheet $scenario)
        $result.edits = @(foreach ($change in $scenario.edits) {
            $values = @{}
            if ($null -ne $change.fill) {
                $cell = $sheet.Range('B4')
                # Excel stores the red component in the low byte of an OLE color.
                $cell.Interior.Color = Convert-FilterColor $change.fill
                $cell.Font.Color = Convert-FilterColor $change.font
                $color = $cell.Interior.Color
                if ($null -eq $color) { throw 'Missing fill color' }
                $values.fill = Convert-FilterColor $color
                $values.font = $cell.Font.Color
            } else {
                foreach ($edit in $change.PSObject.Properties) {
                    $cell = $sheet.Range($edit.Name)
                    $cell.Value2 = [double]$edit.Value
                    $values[$edit.Name] = $cell.Value2
                }
            }
            [void]$sheet.Calculate()
            [void]$sheet.AutoFilter.ApplyFilter()
            @{ values = $values; visible = @(Get-VisibleFilterRows $sheet $scenario) }
        })
        [void]$sheet.ShowAllData()
        $result.cleared = @(Get-VisibleFilterRows $sheet $scenario)
        $result
    }
}
