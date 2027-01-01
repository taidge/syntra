function Test-MergedSlideTable($slide, [int]$size, [string]$file, $record) {
    $shape = $slide.Shapes.Item(4)
    $table = $shape.Table
    if ($table.Rows.Count -ne $size -or $table.Columns.Count -ne $size -or
        $table.Cell(1,1).Shape.TextFrame.TextRange.Text -ne 'Merged' -or
        $table.Cell(1,3).Shape.TextFrame.TextRange.Text -ne 'Tall' -or
        $table.Cell(3,1).Shape.TextFrame.TextRange.Text -ne 'Wide' -or
        $table.Cell(3,3).Shape.TextFrame.TextRange.Text -ne 'End') {
        throw "Incorrect merged table in $file"
    }
    if ([Math]::Abs($shape.Left - 90) -gt 0.5 -or [Math]::Abs($shape.Top - 360) -gt 0.5) {
        throw "Unexpected merged table offset in $file"
    }
    if ($size -eq 3) {
        $edited = $file -eq 'merged-bands-edited.pptx'
        $widths = if ($edited) { 160,200,240 } else { 160,260,180 }
        $heights = if ($edited) { 50,40,90 } else { 50,70,60 }
        $record.widths = @(1..3 | ForEach-Object { $table.Columns.Item($_).Width })
        $record.heights = @(1..3 | ForEach-Object { $table.Rows.Item($_).Height })
        for ($i = 0; $i -lt 3; $i++) {
            if ([math]::Abs($record.widths[$i] - 0.75 * $widths[$i]) -gt 0.5 -or
                [math]::Abs($record.heights[$i] - 0.75 * $heights[$i]) -gt 0.5) {
                throw "Wrong merged table track $($i+1) in $file"
            }
        }
    }
}
