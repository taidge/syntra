function Export-WordLayout($Document, [string]$Path, $Record) {
    $Document.Repaginate()
    $pdf = [IO.Path]::ChangeExtension($Path, 'pdf')
    $Document.ExportAsFixedFormat($pdf, 17)
    $Record.render = [IO.Path]::GetFileName($pdf)
    $Record.pdf_sha256 = (Get-FileHash -LiteralPath $pdf).Hash.ToLowerInvariant()
    return $pdf
}

function Assert-WordTableWords($Document, $Record, [string[]]$Expected) {
    # Avoid Rows.Item on vertically merged tables. Word exposes paragraph
    # and end-of-cell marks in the range, plus U+0002 for note references.
    $range = $Document.Tables.Item(1).Range
    $actual = @($range.Text -csplit '[\r\a]+' | Where-Object { $_.Length })
    $Record.table_words = $actual.Count
    $Record.table_notes = $range.Footnotes.Count
    if ($Record.table_notes -ne 3) { throw 'Expected three table footnotes' }
    if ($actual.Count -ne $expected.Count) { throw 'Incorrect merged table word count' }
    for ($i = 0; $i -lt $expected.Count; $i++) {
        if (![string]::Equals($actual[$i], $expected[$i], [StringComparison]::Ordinal)) {
            throw "Merged table word $i differs. Expected $($expected[$i]), found $($actual[$i])"
        }
    }
}

function Assert-WordMergedText($Document, [string]$Case, $Record, [switch]$Edited) {
    $left = $Case -eq 'fixed-left'
    $lastX, $lastY = if ($left) { 94,94 } else { 93,65 }
    $x = @(0..$lastX | ForEach-Object {
        $word = 'X{0:00000}' -f $_
        if ($_ -in 1,50,88) { $word += [char]2 }
        $word
    })
    if ($Edited) { $x[93] += '!' }
    $y = @(0..$lastY | ForEach-Object { 'Y{0:00}' -f $_ })
    # Word enumerates nested paragraphs at their owner's position.
    $expected = if ($left) { $x + $y } else { @($x[0]) + $y + $x[1..93] }
    Assert-WordTableWords $Document $Record $expected
}

function Assert-WordKeptRow($Document, $Record) {
    # A forced visual continuation must not create new source rows or
    # silently turn on "Allow row to break across pages".
    $rows = $Document.Tables.Item(1).Rows
    $Record.outer_rows = $rows.Count
    if ($rows.Count -ne 1) { throw 'Expected one outer row' }
    $Record.allow_break = $rows.Item(1).AllowBreakAcrossPages
    if ($null -eq $Record.allow_break -or $Record.allow_break -ne 0) {
        throw 'Word did not retain cantSplit'
    }
}

function Assert-WordCellText($Document, [string]$Case, $Record) {
    # Distinguish a keep chain, explicit line breaks and soft wrapping
    # even when all three produce identical printed lines.
    $cells = $Document.Tables.Item(1).Range.Cells
    $Record.cell_text = @()
    $width = if ($Case -like '*-pair' -or $Case -eq 'paragraph-both') { 2 } else { 1 }
    if ($cells.Count -ne $width) { throw 'Unexpected source cell count' }
    for ($i = 1; $i -le $width; $i++) {
        $range = $cells.Item($i).Range
        $paragraphs = $range.Paragraphs
        $lines = if ($i -eq 2) { 26 } elseif ($Case -like '*-critical') { 15 }
                 elseif ($Case -eq 'chain-fit') { 11 } else { 40 }
        $single = $Case -like 'paragraph*' -and ($i -eq 1 -or $Case -eq 'paragraph-both')
        $count = if ($single) { 1 } else { $lines }
        $breaks = if ($single -and $Case -ne 'paragraph-wrap') { $lines - 1 } else { 0 }
        $observed = @{ paragraphs=$paragraphs.Count; breaks=([regex]::Matches($range.Text, '\x0b')).Count; followed=@() }
        $Record.cell_text += $observed
        if ($observed.paragraphs -ne $count -or $observed.breaks -ne $breaks) {
            throw "Wrong paragraph or line break count in cell $i"
        }
        for ($j = 1; $j -le $count; $j++) {
            $follow = $i -eq 1 -and $Case -like 'chain*' -and $j -lt $count
            if ($Case -eq 'chain-mixed') { $follow = $j -le 19 -or $j -in 31,32,33 }
            $keep = $paragraphs.Item($j).KeepWithNext
            if ($keep -eq -1) { $observed.followed += $j }
            if ($null -eq $keep -or $keep -ne (-[int]$follow)) {
                throw "Wrong keep-with-next flag in cell $i paragraph $j"
            }
        }
    }
}

function Assert-WordTextFlow($Document, [string]$Stem, [string]$Sample, [string]$Path, $Record) {
    $pdf = Export-WordLayout $Document $Path $Record
    $tool = Join-Path $PSScriptRoot '../../tests/office/writer_readback.py'
    $layout = & python -B $tool $Stem $Sample $Path $pdf
    if ($LASTEXITCODE) { throw "Incorrect $Stem layout. Inspect $pdf" }
    $Record.layout = $layout | ConvertFrom-Json
    $result = $Record.layout
    if ($result.stem -ne $Stem -or $result.sample -ne $Sample -or
        $result.input_sha256 -ne $Record.input_sha256 -or $result.pdf_sha256 -ne $Record.pdf_sha256 -or
        $result.differences -isnot [array]) { throw "Stale $Stem evidence" }
    if ($result.differences.Count) { throw "Word differs from the requested $Stem layout. Inspect $pdf" }
}

function Read-WordFieldResults($Document, $Record) {
    $Record.field_count = $Document.Fields.Count
    $Record.field_results = @(for ($i = 1; $i -le $Record.field_count; $i++) {
        $field = $Document.Fields.Item($i)
        [ordered]@{ code = $field.Code.Text.Trim(); result = $field.Result.Text }
    })
}

function Assert-WordLongBody($Document, $Record) {
    $notes = $Document.Footnotes
    $Record.body_notes = [ordered]@{
        rule = $notes.NumberingRule
        first = $notes.StartingNumber
        pages = @(for ($i = 1; $i -le $notes.Count; $i++) {
            $note = $notes.Item($i)
            # Only the first line of a continued note belongs on its reference page.
            $start = $note.Range.Duplicate
            $start.Collapse(1) # wdCollapseStart
            [ordered]@{ reference = $note.Reference.Information(3); start = $start.Information(3) }
        })
    }
    # https://learn.microsoft.com/en-us/office/vba/api/word.wdnumberingrule
    if ($notes.Count -ne 4 -or $notes.NumberingRule -ne 2 -or $notes.StartingNumber -ne 5) {
        throw 'Wrong Word footnote count, restart rule or starting number'
    }
    $printed = $Record.numbering
    if ($printed.anchors.Count -ne 4 -or $printed.starts.Count -ne 4) {
        throw 'Incomplete printed footnote evidence'
    }
    for ($i = 0; $i -lt 4; $i++) {
        $pages = $Record.body_notes.pages[$i]
        if ($pages.reference -lt 1 -or $pages.reference -ne $pages.start -or
            $pages.reference -ne $printed.anchors[$i][0] -or $pages.start -ne $printed.starts[$i][0]) {
            throw "Word reference and footnote pages disagree at note $($i+1)"
        }
    }
}

function Assert-WordSectionGrid($Columns, $Index, $Widths, $Gap, $Separator) {
    if ($columns.Count -ne $Widths.Count -or [bool]$columns.LineBetween -ne $Separator) {
        throw "Incorrect column count or separator in section $Index"
    }
    foreach ($n in 1..$columns.Count) {
        $column = $columns.Item($n)
        if ([Math]::Abs($column.Width - $Widths[$n - 1]) -gt 0.5 -or
            ($n -lt $columns.Count -and [Math]::Abs($column.SpaceAfter - $Gap) -gt 0.5)) {
            throw "Incorrect width or gap in section $Index column $n"
        }
    }
}

function Assert-WordContinuousColumns($Document, $Record, $Expected) {
    if ($Document.Sections.Count -ne $Expected.Count) { throw 'Incorrect continuous section count' }
    $Record.column_sections = @(foreach ($index in 1..$Expected.Count) {
        $section = $Document.Sections.Item($index)
        if ($index -gt 1 -and $section.PageSetup.SectionStart -ne 0) {
            throw "Section $index no longer starts continuously"
        }
        $grid = $Expected[$index - 1]
        if (!$section.Range.Text.StartsWith($grid.first, [StringComparison]::Ordinal)) {
            throw "Incorrect first text in continuous section $index"
        }
        $columns = $section.PageSetup.TextColumns
        Assert-WordSectionGrid $columns $index $grid.widths 20 ($grid.widths.Count -gt 1)
        [ordered]@{ first=$section.Range.Text.Substring(0,6); start=$section.PageSetup.SectionStart
            widths=@(foreach ($n in 1..$columns.Count) { $columns.Item($n).Width })
            gaps=@(for ($n = 1; $n -lt $columns.Count; $n++) { $columns.Item($n).SpaceAfter }) }
    })
}

function Assert-WordColumnSections($Document, [string]$Stem, $Record) {
    Read-WordFieldResults $Document $Record
    $Record.column_sections = @(for ($i = 1; $i -le $Document.Sections.Count; $i++) {
        $setup = $Document.Sections.Item($i).PageSetup
        [ordered]@{ start = $setup.SectionStart; columns = $setup.TextColumns.Count }
    })
    $count = switch ($Stem -replace '-edited$','') {
        'column-note-next' { 2 }
        'column-note-next-unequal' { 3 }
        'column-note-next-three' { 4 }
        default { throw "Unknown column sample $Stem" }
    }
    $columns = if ($count -eq 4) { 3 } else { 2 }
    if ($Record.column_sections.Count -ne $count) { throw "Wrong section count in $Stem" }
    for ($i = 0; $i -lt $count; $i++) {
        $section = $Record.column_sections[$i]
        # https://learn.microsoft.com/en-us/office/vba/api/word.wdsectionstart
        if ($section.columns -ne $columns -or ($i -gt 0 -and $section.start -ne 1)) {
            throw "Wrong column layout at section $($i+1) in $Stem"
        }
    }
    # One triple at each section end, plus the first line after Middle07.
    $codes = @('PAGE','SECTIONPAGES','NUMPAGES') * ($count+1)
    if ($Record.field_count -ne $codes.Count) { throw "Wrong field count in $Stem" }
    for ($i = 0; $i -lt $codes.Count; $i++) {
        $field = $Record.field_results[$i]
        if ($field.code -ne $codes[$i] -or $field.result -notmatch '^[1-9][0-9]*$' -or $field.result -eq '999') {
            throw "Wrong $($codes[$i]) field at index $i in $Stem"
        }
    }
}

function Assert-WordReferences($Document, [string]$Stem, $Record) {
    Read-WordFieldResults $Document $Record
    if ($Stem.StartsWith('folio-crossrefs')) {
        $root = if ($Stem.EndsWith('-edited')) { 1 } else { 2 }
        $expected = "Part $root.a) below", 'a) below', 'a) above', "Part $root.a) above", "$root.a)", 'Leaf'
    } else {
        $expected = 'below','5','20','6','4','14','above','14','4','10','92','5'
    }
    if ($Record.field_count -ne $expected.Count) { throw "Wrong body field count for $Stem" }
    for ($i = 0; $i -lt $expected.Count; $i++) {
        if ($Record.field_results[$i].result -cne $expected[$i]) {
            throw "Wrong result for $($Record.field_results[$i].code) in $Stem"
        }
    }
}

function Assert-WordSequenceBookmark($Document) {
    $marks = $Document.Bookmarks
    $show = $marks.ShowHidden
    try {
        $marks.ShowHidden = $true
        if (-not $marks.Exists('_RefTarget')) { throw "Missing SEQ bookmark" }
        $range = $marks.Item('_RefTarget').Range
        if ($range.Tables.Count -ne 1 -or $range.Fields.Count -ne 1 -or
            $range.Fields.Item(1).Code.Text.Trim() -cnotmatch '^SEQ\s+Figure\s+\\n$') {
            throw "Wrong SEQ bookmark target"
        }
    } finally {
        $marks.ShowHidden = $show
    }
}

function Assert-WordAnchors($Document, $Record) {
    # WdShapePosition and WdRelative{Horizontal,Vertical}Position. A shape's
    # collection index is its stacking order, not its order in the text.
    $shapes = $Document.Shapes
    if ($shapes.Count -ne 17) { throw "Expected 17 floating pictures, got $($shapes.Count)" }
    $Record.anchors = @{}
    for ($i = 1; $i -le $shapes.Count; $i++) {
        $shape = $shapes.Item($i)
        $name = [string]$shape.AlternativeText
        if (!$name -or $Record.anchors.ContainsKey($name)) { throw "Missing or duplicate picture name '$name'" }
        $Record.anchors[$name] = @{
            page = [int]$shape.Anchor.Information(3)
            horizontal = [int]$shape.RelativeHorizontalPosition
            vertical = [int]$shape.RelativeVerticalPosition
            x = [double]$shape.Left
            y = [double]$shape.Top
            width = [double]$shape.Width
            height = [double]$shape.Height
        }
    }
    $index = 0
    foreach ($name in 'InOdd','InEven','OutOdd','OutEven','GutterOdd','GutterEven','EdgeOdd','EdgeEven') {
        $frame = $Record.anchors[$name]
        $group = $index -shr 1
        $origin = @(0,0,6,7)[$group]
        $position = @(-999994,-999993,-999995,-999995)[$group]
        $width, $height = if ($index -lt 4) { 75,84 } else { 18,24 }
        if (!$frame -or $frame.page -ne ($index+9) -or $frame.horizontal -ne $origin -or
            $frame.vertical -ne $origin -or $frame.x -ne $position -or $frame.y -ne $position -or
            [Math]::Abs($frame.width-$width) -gt 0.1 -or [Math]::Abs($frame.height-$height) -gt 0.1) {
            throw "Word anchor mismatch for $name"
        }
        $index++
    }
}

# Evaluate the Word object model separately from the rendered PDF. A copied
# header with the same text would look correct but lose section inheritance.
function Assert-WordRunningParts($Document, $Record) {
    $Record.running = @()
    if ($Document.Sections.Count -ne 2) { throw 'Unexpected Word section count' }
    foreach ($i in 1,2) {
        $section = $Document.Sections.Item($i)
        foreach ($edge in 'header','footer') {
            $header = $edge -eq 'header'
            # wdHeaderFooterPrimary
            $part = if ($header) { $section.Headers.Item(1) } else { $section.Footers.Item(1) }
            $paragraphs = $part.Range.Paragraphs
            $row = [ordered]@{
                section = $i
                edge = $edge
                distance = if ($header) { $section.PageSetup.HeaderDistance } else { $section.PageSetup.FooterDistance }
                linked = [bool]$part.LinkToPrevious
                paragraphs = $paragraphs.Count
            }
            $Record.running += $row
            if ($row.paragraphs -ne 2 -or ($i -eq 2 -and !$row.linked) -or
                [Math]::Abs($row.distance - 20) -gt 0.1) {
                throw "Unexpected Word $edge in section $i"
            }
            $outer, $middle = if ($header) { 1,2 } else { 2,1 }
            $range = $paragraphs.Item($outer).Range
            $row.label = $range.Text.TrimEnd([char]13)
            $format = $range.ParagraphFormat
            $row.alignment = $format.Alignment
            $row.middleAlignment = $paragraphs.Item($middle).Range.ParagraphFormat.Alignment
            $row.spacing = if ($header) { $format.SpaceAfter } else { $format.SpaceBefore }
            $row.line = $format.LineSpacing
            $row.rule = $format.LineSpacingRule
            $row.indent = if ($header) { $format.LeftIndent } else { $format.RightIndent }
            $row.firstLine = $format.FirstLineIndent
            # wdLineSpaceExactly for the header and wdLineSpaceAtLeast for the footer.
            $label, $align, $spacing, $line, $rule, $indent, $first = if ($header) {
                "Atlas`tNΩ文Z`tEast",0,3,16,4,18,-6
            } else { 'Ledger',2,4,14,3,12,0 }
            $row.tabs = @()
            $tabs = $format.TabStops
            $alignments = if ($header) { 4,1,2 } else { 4 }
            $positions = if ($header) { 60,120,240 } else { 120 }
            if ($tabs.Count -ne $alignments.Count) { throw "Unexpected Word $edge tab count in section $i" }
            for ($index=0; $index -lt $tabs.Count; $index++) {
                $stop = $tabs.Item($index + 1)
                $row.tabs += @{alignment=$stop.Alignment; position=$stop.Position}
                if ($stop.Alignment -ne $alignments[$index] -or [Math]::Abs($stop.Position - $positions[$index]) -gt 0.1) {
                    throw "Unexpected Word $edge tab $index in section $i"
                }
            }
            if ($row.label -cne $label -or $row.alignment -ne $align -or $row.middleAlignment -ne 1 -or
                $row.rule -ne $rule -or [Math]::Abs($row.line - $line) -gt 0.1 -or
                [Math]::Abs($row.indent - $indent) -gt 0.1 -or [Math]::Abs($row.firstLine - $first) -gt 0.1 -or
                [Math]::Abs($row.spacing - $spacing) -gt 0.1) {
                throw "Unexpected Word $edge paragraphs in section $i"
            }
        }
    }
}

function Read-WordSeparators($Document, $Record) {
    # wdDecimalSeparator and wdThousandsSeparator belong to the application,
    # independently of the proofing language on the text runs.
    $Record.decimal = [string]$Document.Application.International(18)
    $Record.group = [string]$Document.Application.International(19)
    $Record.list_separator = [string]$Document.Application.International(17)
    if (!$Record.decimal -or $Record.group -ceq $Record.decimal) { throw 'Invalid Word decimal separator' }
    if (!$Record.list_separator -or $Record.list_separator -ceq $Record.decimal) { throw 'Invalid Word list separator' }
}

function Assert-WordTabCells($Document, $Record) {
    Read-WordSeparators $Document $Record
    $table = $Document.Tables.Item(1)
    if ($Document.Tables.Count -ne 1 -or $table.Rows.Count -ne 7) { throw 'Changed tab probe table' }
    $Record.cells = @(for ($row = 1; $row -le 7; $row++) {
        $range = $table.Cell($row, 1).Range
        $stops = @(foreach ($stop in $range.Paragraphs.Item(1).TabStops) {
            if ($stop.CustomTab) {
                [ordered]@{pt=[double]$stop.Position; alignment=[int]$stop.Alignment}
            }
        })
        [ordered]@{text=([string]$range.Text).TrimEnd([char[]]@(13,7)); stops=$stops}
    })
    $texts = @('14.75', '123456.75', '42kg', '465.75', "`t76.03", '93.5', (('W'*34)+' '+('W'*22)+"`tLast"))
    # wdAlignTabDecimal = 3, wdAlignTabLeft = 0, wdAlignTabRight = 2.
    for ($i=0; $i -lt $texts.Count; $i++) {
        $cell = $Record.cells[$i]
        if ($cell.text -cne $texts[$i]) { throw "Unexpected Word cell text at row $($i+1)" }
        $expected = if ($i -eq 5) { '90/0,180/3' } elseif ($i -eq 6) { '360/0,456/2' } else { '180/3' }
        $actual = ($cell.stops | ForEach-Object { "$($_.pt)/$($_.alignment)" }) -join ','
        if ($expected -cne $actual) { throw "Unexpected Word cell tabs at row $($i+1) ($actual)" }
    }
}

function Assert-WordList($Document, $Record) {
    $paragraphs = $Document.Paragraphs
    $Record.labels = @(for ($i = 1; $i -le $paragraphs.Count; $i++) {
        $list = $paragraphs.Item($i).Range.ListFormat
        if (!$list.ListType) { throw "Paragraph $i has no native numbering" }
        [string]$list.ListString
    })
    if ($Record.labels.Count -ne $Record.layout.labels.Count) { throw 'Word paragraph count differs from print' }
    for ($i = 0; $i -lt $Record.labels.Count; $i++) {
        if ($Record.labels[$i] -cne $Record.layout.labels[$i]) { throw "Word paragraph $($i+1) differs from print" }
    }
}

# Review an independent copy for each decision. A partial rejection has
# already removed Ada's insertion, leaving only Ben's deletion to review.
function Invoke-WordDecision($Document, $Record, [string]$Stage, [string]$Decision) {
    $Record.decision = $Decision
    $changes = $Document.Revisions
    $Record.marks = @(for ($i = 1; $i -le $changes.Count; $i++) {
        $item = $changes.Item($i)
        "$([int]$item.Type)/$($item.Author)"
    })
    $expected = switch ($Stage) {
        'list-pending' { '2/Reviewer,1/Reviewer' }
        'decimal' { '' }
        'pending' { '1/Ada,2/Ben' }
        'inline-pending' { '1/Ada,1/Ben' }
        'partial' { '2/Ben' }
        'accepted' { '' }
        'rejected' { '' }
        default { throw "Unknown review stage $Stage" }
    }
    if (($Record.marks -join ',') -cne $expected) { throw "Unexpected Word revisions for $Stage" }
    if (!$expected) {
        if ($Decision -ne 'Open') { throw 'Already resolved' }
        return $Stage
    }
    switch ($Decision) {
        'Accept' { $changes.AcceptAll() }
        'Reject' { $changes.RejectAll() }
        default { throw 'A pending revision needs a decision' }
    }
    if ($Document.Revisions.Count) { throw 'Word left unresolved revisions' }
    if ($Stage -eq 'inline-pending') {
        # Natural page boundaries can coincide with the original manual breaks.
        # Check the main story separately from the PDF produced by Word.
        $separator = if ($Decision -eq 'Accept') { [string][char]12 } else { '' }
        $text = [string]$Document.Content.Text
        $Record.manual_breaks = $text.Length - $text.Replace([string][char]12, '').Length
        if ($Record.manual_breaks -ne (2 * $separator.Length) -or
            !$text.Contains("N223${separator}M000") -or !$text.Contains("M223${separator}S000")) {
            throw "Incorrect Word inline page breaks after $Decision"
        }
    }
    if ($Decision -eq 'Reject') { return 'rejected' }
    if ($Stage -eq 'partial') { return 'partial' }
    return 'accepted'
}

# Document.Revisions alone can omit changes in other stories. Inspect and
# resolve each note range on a fresh copy for each decision.
function Update-WordNoteFields($Document, $Record) {
    if ($Document.Footnotes.Count -ne 2 -or $Document.Endnotes.Count -ne 1) { throw 'Wrong note counts' }
    $Document.Repaginate()
    $stories = [ordered]@{
        body = $Document.Content.Fields
        first = $Document.Footnotes.Item(1).Range.Fields
        second = $Document.Footnotes.Item(2).Range.Fields
        endnote = $Document.Endnotes.Item(1).Range.Fields
    }
    $Record.noteFields = @{}
    foreach ($name in $stories.Keys) {
        $fields = $stories[$name]
        $failed = $fields.Update()
        $items = for ($i = 1; $i -le $fields.Count; $i++) {
            $field = $fields.Item($i)
            @{ code=([string]$field.Code.Text).Trim(); result=([string]$field.Result.Text).Trim() }
        }
        $Record.noteFields[$name] = @{failed=$failed; items=@($items)}
    }
}

function Assert-WordNoteFields($Record, [bool]$edited) {
    $rate, $product = if ($edited) { '127','72' } else { '17','39' }
    $expected = @{
        body = 'SEQ:40','PAGE:9','SEQ:41','PAGE:11'
        first = 'PAGE:9','NUMPAGES:3',"REF:$rate",'SEQ:1','IF:First',"=:$product"
        second = 'PAGE:10','SECTIONPAGES:3','SEQ:2'
        endnote = 'PAGE:11','NUMPAGES:3',"REF:$rate",'SEQ:1'
    }
    foreach ($name in $expected.Keys) {
        $story = $Record.noteFields[$name]
        if ($story.failed -ne 0) { throw "Word failed to update $name field $($story.failed)" }
        $observed = foreach ($field in $story.items) {
            $command = ($field.code -split '\s+')[0]
            "$($command.ToUpperInvariant()):$($field.result)"
        }
        if (($observed -join '|') -cne ($expected[$name] -join '|')) { throw "Wrong Word fields in $name ($observed)" }
    }
}

function Invoke-WordNoteDecision($Document, $Record, [string]$Decision, [string]$Author) {
    $Record.decision = $Decision
    $Record.marks = @()
    if ($Decision -notin 'Open','Accept','Reject') { throw 'Invalid note decision' }
    if ($Document.Footnotes.Count -ne 2 -or $Document.Endnotes.Count -ne 1) { throw 'Missing note ranges' }
    foreach ($item in @(
        @{note=$Document.Footnotes.Item(1); expected='2/itle,1/opic,2/Link,1/Page'}
        @{note=$Document.Endnotes.Item(1); expected='2/Link,1/Page'}
        @{note=$Document.Footnotes.Item(2); expected='2/Memo,1/Idea'}
    )) {
        $changes = $item.note.Range.Revisions
        $marks = @(for ($i=1; $i -le $changes.Count; $i++) {
            $change = $changes.Item($i)
            if (!$Author -or $change.Author -cne $Author) { throw 'Unexpected note author' }
            "$([int]$change.Type)/$($change.Range.Text)"
        })
        $Record.marks += $marks
        $expected = if ($Decision -eq 'Open') { '' } else { $item.expected }
        if (($marks -join ',') -cne $expected) { throw 'Wrong note revisions' }
        if ($Decision -eq 'Accept') { $changes.AcceptAll() }
        if ($Decision -eq 'Reject') { $changes.RejectAll() }
        if ($item.note.Range.Revisions.Count) { throw 'Unresolved note revisions' }
    }
}

function Get-WordNoteImage($Range, [string]$Badge, [string]$Variant) {
    $Floating = $Variant -in 'floating','offset'
    $inline = $Range.InlineShapes
    if ($inline.Count -ne [int]($Badge -and !$Floating)) { throw "Unexpected inline pictures in note '$Badge'" }
    if ($Floating -and $Range.ShapeRange.Count -ne [int][bool]$Badge) { throw "Unexpected floating pictures in note '$Badge'" }
    if (!$Badge) { return }
    $image = if ($Floating) { $Range.ShapeRange.Item(1) } else { $inline.Item(1) }
    if ([Math]::Abs($image.Width - 30) -gt 1 -or [Math]::Abs($image.Height - 24) -gt 1) {
        throw "Wrong image extent in $Badge"
    }
    if ($Floating) {
        $x,$y = if ($Variant -eq 'offset') {
            if ($Badge -eq 'Foot badge') { -36,-30 } else { 144,-12 }
        } elseif ($Badge -eq 'Foot badge') {108,36} else {144,18}
        if ($image.RelativeHorizontalPosition -ne 2 -or $image.RelativeVerticalPosition -ne 2 -or
            [Math]::Abs($image.Left - $x) -gt 1 -or [Math]::Abs($image.Top - $y) -gt 1) {
            throw "Wrong floating position in $Badge"
        }
    }
    $image
}

$WordNoteStarts = [ordered]@{
    floating = @(4,2)
    offset = @(4,2)
    symbols = @(4,2)
    custom = @(4,28)
}
$spellingCases = Get-Content -LiteralPath "$PSScriptRoot/../../tests/office/citation-spelling.json" -Encoding UTF8 -Raw | ConvertFrom-Json
foreach ($entry in $spellingCases.PSObject.Properties) {
    $WordNoteStarts[$entry.Name] = $entry.Value[2,4]
}

function Test-WordCitations($document, [bool]$edited, [string]$Variant, [ValidateSet('preserved','direct','grid','accepted','rejected')][string]$NoteStage) {
    $document.Repaginate()
    if ($document.Footnotes.Count -ne 2 -or $document.Endnotes.Count -ne 1) {
        throw "Expected two footnotes and one endnote"
    }
    $record.notes = @()
    $prefix = if ($edited) { '!' } else { 'e' }
    $first, $last, $second, $header, $left, $after = if ($NoteStage -eq 'accepted') {
        'FirstPage','LastPage','SecondIdea','Topic','West','Final'
    } elseif ($NoteStage -in 'direct','grid','rejected') {
        'FirstLink','LastLink','SecondMemo','Title','West','Final'
    } else {
        'FirstNote','LastNote','SecondNote','Header','Left','After'
    }
    foreach ($case in @(
        @{ note=$document.Footnotes.Item(1); body=$first; badge='Foot badge'; before=$prefix; after='A'; link='https://example.org/footnote' }
        @{ note=$document.Endnotes.Item(1); body=$last; badge='End badge'; before='l'; after='M'; link='https://example.org/endnote' }
        @{ note=$document.Footnotes.Item(2); body=$second; badge=''; before='e'; after='T'; link='' }
    )) {
        $reference = $case.note.Reference
        $range = $case.note.Range
        $links = $range.Hyperlinks
        $observed = @{
            before = $document.Range(($reference.Start-1), $reference.Start).Text
            after = $document.Range($reference.End, ($reference.End+1)).Text
            body = ($range.Text -replace '^[\s\x02]+|[\s\x01]+$', '')
            link = if ($links.Count) { $links.Item(1).Address } else { '' }
        }
        $record.notes += $observed
        $image = Get-WordNoteImage $range $case.badge $Variant
        $observed.badge = if ($image) { $image.AlternativeText } else { '' }
        $splitLink = $NoteStage -in 'accepted','rejected' -and $case.badge -eq 'End badge'
        if ($links.Count -gt (1 + [int]$splitLink)) { throw "Unexpected links in $($case.body)" }
        if ($Variant -in 'floating','offset' -and $image) {
            $observed.position = @($image.RelativeHorizontalPosition, $image.RelativeVerticalPosition, $image.Left, $image.Top)
        }
        if ($NoteStage -and $case.badge) {
            $role = $case.badge.Split(' ')[0]
            $expected, $widths = if ($NoteStage -notin 'grid','accepted','rejected') {
                ($role + $header + $role + $left + $role + 'Top' + $case.body + $role + 'Bottom' + $role + $after),
                    @{'1,1'=186; '2,1'=72; '2,2'=114; '3,2'=114}
            } elseif ($role -eq 'Foot') {
                "Foot${header}CenterEastFootWestBridgeLowerFootTop${first}NestedRowBandFootBottomFootFinal",
                    @{'1,1'=72; '1,2'=114; '1,3'=114; '2,1'=72; '2,2'=114; '2,3'=114; '3,3'=114; '4,2'=114; '4,3'=114}
            } else {
                "EndTitleEndTop${last}EndFinal", @{'1,1'=114; '2,1'=114}
            }
            $observed.body = $observed.body -replace '[\x01\x07\r]', ''
            $case.body = $expected
            $observed.tables = $range.Tables.Count
            if (!$observed.tables) { throw "Missing $role table" }
            $table = $range.Tables.Item(1)
            $observed.outerCells = @{}
            $cells = $table.Range.Cells
            for ($index = 1; $index -le $cells.Count; $index++) {
                $cell = $cells.Item($index)
                if ($cell.NestingLevel -ne 1) { continue }
                $key = "$($cell.RowIndex),$($cell.ColumnIndex)"
                if ($observed.outerCells.ContainsKey($key)) { throw "Wrong $role merged cells" }
                $observed.outerCells[$key] = $cell.Width
            }
            if ($observed.outerCells.Count -ne $widths.Count) { throw "Wrong $role merged cells" }
            foreach ($key in $widths.Keys) {
                if (!$observed.outerCells.ContainsKey($key)) { throw "Wrong $role merged cells" }
                if ([Math]::Abs($observed.outerCells[$key] - $widths[$key]) -gt 1) { throw "Wrong $role table widths" }
            }
            $imageCell = $image.Range.Cells.Item(1)
            $observed.imageLevel = $imageCell.NestingLevel
            if ($observed.imageLevel -ne 2) { throw "Missing nested $role image" }
            for ($i=1; $i -le $links.Count; $i++) {
                $link = $links.Item($i)
                if ($link.Range.Cells.Item(1).Range.Start -ne $imageCell.Range.Start) { throw "Wrong $role link cell" }
                if ($link.Address -cne $observed.link) { throw "Wrong $role link target" }
            }
        }
        foreach ($field in 'before', 'after', 'body', 'link', 'badge') {
            if ($observed[$field] -cne $case[$field]) {
                throw "Wrong $field for $($case.body), got $($observed[$field])"
            }
        }
    }
    $footStart, $endStart = if ($Variant) { $WordNoteStarts[$Variant] } else { 4,2 }
    if ($document.Footnotes.StartingNumber -ne $footStart -or $document.Endnotes.StartingNumber -ne $endStart) {
        throw "Unexpected note numbering"
    }
}
