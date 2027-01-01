# Use generated local fixtures on a Windows test desktop with Office installed.
param([Parameter(Mandatory)][string]$Folder, [string]$FixturePattern = "*", [switch]$WpsPivots, [switch]$WpsPatterns, [switch]$WriterBreaks, [switch]$WriterTables, [switch]$WriterNoteTables, [switch]$WriterNoteFields, [switch]$WriterParity, [switch]$WriterSections, [switch]$WriterPictureLayout, [switch]$WriterTextAnchors, [switch]$WriterBodyPictures, [switch]$WriterBodyLines, [switch]$WriterColumnLines, [switch]$WriterForcedLayout, [switch]$WriterColumnContinuations, [switch]$WriterVerticalNotes, [switch]$WriterRowGroups, [switch]$WriterNestedMerges, [switch]$WriterLargeNotes, [switch]$WriterLineFields, [switch]$WriterColumnAnchors, [switch]$WriterColumns, [switch]$WriterBindingWrap, [switch]$WriterWrap, [switch]$WriterWrapCollisions, [switch]$WriterWrapTracks, [switch]$WriterNoteIndent, [switch]$WriterNoteGrid, [switch]$WriterNotePaper, [switch]$WriterTableSizing, [switch]$WriterFonts, [switch]$WriterLists, [switch]$WriterListTabs, [switch]$WriterBodyTabs, [switch]$WriterRowHeights, [switch]$WriterTextFlow, [switch]$WriterAnchors, [switch]$ExcelCsv, [switch]$ExcelValues, [switch]$ExcelFilters)
$tested = 0
$ErrorActionPreference = "Stop"
$Folder = (Resolve-Path -LiteralPath $Folder).Path
$nativeReport = Join-Path $Folder ("office-native-" + [guid]::NewGuid().ToString() + ".jsonl")
$producers = $null
$rustReport = Join-Path $Folder 'rust-tests.json'
if (Test-Path -LiteralPath $rustReport) {
    $rust = Get-Content -LiteralPath $rustReport -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($rust.result -ne 'passed') { throw "Incomplete Rust evidence in $Folder" }
    $producers = $rust.outputs
}
. "$PSScriptRoot/office-fixture.ps1"
. "$PSScriptRoot/word-review.ps1"
Write-Output "Native evidence $nativeReport"

$checks = @($PSBoundParameters.Keys | Where-Object { $_ -match '^(Wps|Writer|Excel)' -and $PSBoundParameters[$_] })
if ($checks.Count -gt 1) {
    throw 'Choose one set of native checks'
}
if ($ExcelFilters) {
    if ($FixturePattern -ne '*') { throw 'Excel filter replay requires the complete sample set' }
    . "$PSScriptRoot/excel-filters.ps1"
    $verifier = "$PSScriptRoot/../../tests/office/verify_filters.py"
    $output = New-Item -ItemType Directory -Path (Join-Path $Folder ("excel-filters-" + [guid]::NewGuid()))
    python -B $verifier $output.FullName --fixtures
    if ($LASTEXITCODE) { throw 'Failed to generate Excel filter fixtures' }
    $Folder = Join-Path $output.FullName 'filter-fixtures'
    $plan = Get-Content -LiteralPath (Join-Path $Folder 'rows.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    foreach ($filename in ($plan.file | Select-Object -Unique)) {
        Test-OfficeFixture Excel $filename {
            param($book)
            $record.sheets = @(Read-ExcelFilters $book ($plan | Where-Object file -eq $filename))
        }
    }
    python -B $verifier $nativeReport --excel
    if ($LASTEXITCODE) { throw "Excel filter replay failed in $nativeReport" }
    return
}
if ($ExcelValues) {
    . "$PSScriptRoot/excel-values.ps1"
    Test-ExcelValueCopies
    if (!$tested -or ($FixturePattern -eq '*' -and $tested -ne 4)) { throw "Incomplete Excel value checks ($tested)" }
    return
}
if ($ExcelCsv) {
    . "$PSScriptRoot/excel-csv.ps1"
    if (!$producers.'fields.csv'.sha256) { throw 'Missing CSV producer evidence' }
    foreach ($mode in 'Text','General','AutoBom','Auto') {
        Test-OfficeFixture Excel fields.csv { param($book) Assert-CsvImport $book $record } -CsvMode $mode
    }
    if ($tested -ne 4) { throw "Incomplete CSV checks ($tested)" }
    return
}
$layouts = @{
    WriterSections = 'sections'
    WriterPictureLayout = 'picture_layout'
    WriterTextAnchors = 'text_anchors'
    WriterBodyPictures = 'body_pictures'
    WriterBodyLines = 'body_lines'
    WriterColumnLines = 'column_lines'
    WriterForcedLayout = 'forced_layout'
    WriterColumnContinuations = 'column_continuations'
    WriterVerticalNotes = 'vertical_notes'
    WriterRowGroups = 'row_groups'
    WriterNestedMerges = 'nested_merges'
    WriterLargeNotes = 'large_notes'
    WriterLineFields = 'line_fields'
    WriterColumnAnchors = 'column_anchors'
    WriterColumns = 'columns'
    WriterBindingWrap = 'binding_wrap'
    WriterWrap = 'wrap'
    WriterWrapCollisions = 'wrap_collisions'
    WriterWrapTracks = 'wrap_tracks'
    WriterNoteIndent = 'note_indent'
    WriterNoteGrid = 'note_grid'
    WriterNotePaper = 'note_paper'
    WriterTableSizing = 'table_sizing'
}
if ($checks.Count -and $layouts.ContainsKey($checks[0])) {
    $root = $Folder
    $suite = $layouts[$checks[0]]
    $tool = "$PSScriptRoot/../../tests/office/probe_$suite.py"
    $inputs = & python -B $tool --word-inputs $root
    if ($LASTEXITCODE) { throw "Invalid $suite samples or SDK evidence in $root" }
    $samples = @($inputs | ConvertFrom-Json)
    $producers = @{}
    foreach ($sample in $samples) {
        $edited = $sample.phase -eq 'browser-edits'
        $case = if ($edited) { $sample.case } else { $sample.name }
        $Folder = if ($edited) { Join-Path $root 'browser-edits' }
                  elseif ($sample.phase -eq 'original') { $root }
                  else { Join-Path $root 'syntra' }
        $file = "$($sample.name).docx"
        $producers[$file] = @{test="$suite/$($sample.phase)"; sha256=$sample.sha256}
        Test-OfficeFixture Word $file {
            param($document)
            if (($WriterForcedLayout -or $WriterColumnContinuations) -and !$edited -and $sample.expected) {
                Assert-WordContinuousColumns $document $record $sample.expected
            } elseif (($WriterForcedLayout -and $sample.name -like 'kept-*') -or
                ($WriterRowGroups -and $case -in 'kept','kept-critical','fit','chain-pair','paragraph-pair')) {
                Assert-WordKeptRow $document $record
            } elseif ($WriterForcedLayout -and $case -in 'fixed-left','fixed-right') {
                Assert-WordMergedText $document $case $record -Edited:$edited
            }
            if ($WriterNestedMerges) {
                Assert-WordTableWords $document $record $sample.expected
            }
            if ($WriterRowGroups -and $case -match '^(chain|paragraph)(-|$)') {
                Assert-WordCellText $document $case $record
            }
            $pdf = Export-WordLayout $document $path $record
            $options = @('--word', $case, $pdf)
            if ($edited) { $options += '--edited' }
            $layout = & python -B $tool @options
            if ($LASTEXITCODE) { throw "Word $suite layout differs. Inspect $pdf" }
            $record.layout = $layout | ConvertFrom-Json
            if ($record.layout.sha256 -ne $record.pdf_sha256) { throw "Missing Word layout evidence for $file" }
        }
    }
    if (!$tested -or ($FixturePattern -eq '*' -and $tested -ne $samples.Count)) { throw "Incomplete Word run ($tested)" }
    return
}
if ($WriterParity) {
    $root = Join-Path $Folder 'parity-fields'
    $parity = Get-Content -LiteralPath (Join-Path $root 'report.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    $producers = @{}
    foreach ($phase in 'sdk','saved_sdk') {
        $Folder = if ($phase -eq 'sdk') { $root } else { Join-Path $root 'syntra' }
        foreach ($key in 'odd','odd-short','even','even-short','odd-restart','body','body-short','running-leader','running-mid','running-hyphen','running-thin','running-heavy','running-rtl','running-grid64','running-grid72') {
            $entry = $parity.cases.$key.$phase
            if ($entry.name -ne "$key.docx" -or !$entry.sha256) { throw "Missing parity fixture $key" }
            $producers[$entry.name] = @{test="parity-fields/$phase"; sha256=$entry.sha256}
            Test-OfficeFixture Word $entry.name {
                param($document)
                $pdf = Export-WordLayout $document $path $record
                if ($key.StartsWith('body')) { Assert-WordRunningParts $document $record }
                $layout = & python -B (Join-Path $PSScriptRoot '../../tests/office/probe_parity_fields.py') --word $key $pdf
                if ($LASTEXITCODE) { throw "Incorrect page fields for $key. Inspect $pdf" }
                $record.layout = $layout | ConvertFrom-Json
                if ($record.layout.sha256 -ne $record.pdf_sha256) { throw "Missing Word layout evidence for $file" }
            }
        }
    }
    if (!$tested -or ($FixturePattern -eq '*' -and $tested -ne 30)) { throw "Incomplete Word run ($tested)" }
    return
}
if ($WriterTextFlow -or $WriterFonts -or $WriterBreaks -or $WriterTables -or $WriterNoteTables -or $WriterNoteFields) {
    $comparison = Get-Content -LiteralPath (Join-Path $Folder 'browser-comparison.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($comparison.result -ne 'passed') { throw 'Incomplete browser evidence' }
}
if ($WriterTextFlow) {
    $root = $Folder
    foreach ($stem in 'rotated-text','vertical-flow') {
        $key = $stem.Replace('-','_')
        $evidence = $comparison.$key
        $Folder = Join-Path $root "$stem-readback"
        $producers = @{'original.docx' = @{test=$stem; sha256=$evidence.source_sha256}}
        foreach ($browser in 'chromium','firefox') {
            $digest = $evidence.browsers.$browser.sha256."$stem-edited.docx"
            $producers["$browser-edited.docx"] = @{test="browser-$stem"; sha256=$digest}
        }
        foreach ($sample in 'original.docx','chromium-edited.docx','firefox-edited.docx') {
            Test-OfficeFixture Word $sample {
                param($document)
                Assert-WordTextFlow $document $stem $sample $path $record
            }
        }
    }
    if (!$tested -or ($FixturePattern -eq '*' -and $tested -ne 6)) { throw "Incomplete Word run ($tested)" }
    return
}
if ($WriterNoteTables -or $WriterNoteFields) {
    $kind = if ($WriterNoteFields) { 'fields' } else { 'tables' }
    $Folder = Join-Path $Folder "note-$kind-readback"
    $producers = @{}
    $noteCases = $comparison.citations."note_$kind".cases
    $samples = @('original')
    foreach ($browser in 'chromium','firefox') {
        $samples += $browser
        if ($WriterNoteFields) { continue }
        foreach ($suffix in 'direct','grid','accepted','rejected','pending') { $samples += "$browser-$suffix" }
    }
    foreach ($stem in $samples) {
        $key = if ($stem -like '*-pending') { "$stem-Accept" } else { $stem }
        $hash = $noteCases.$key.sha256
        if ($hash -notmatch '^[0-9a-f]{64}$') { throw "Missing $stem note $kind input" }
        if ($stem -like '*-pending' -and $noteCases."$stem-Reject".sha256 -ne $hash) { throw "Note decision inputs differ" }
        $producers["$stem.docx"] = @{test="browser-note-$kind"; sha256=$hash}
    }
} elseif ($WriterTables) {
    $Folder = Join-Path $Folder 'tables-readback'
    $tables = $comparison.nested_tables
    $producers = @{'original.docx' = @{test='folio-tables'; sha256=$tables.source_sha256}}
    foreach ($browser in 'chromium','firefox') {
        $producers["$browser-edited.docx"] = @{test='browser-tables'; sha256=$tables.browsers.$browser.sha256}
    }
} elseif ($WriterFonts) {
    $Folder = Join-Path $Folder 'font-readback'
    $producers = @{'source.docx' = @{test='fonts'; sha256=$comparison.fonts.source_sha256}}
    foreach ($browser in 'chromium','firefox') {
        $fonts = $comparison.fonts.browsers.$browser
        $producers["$browser.docx"] = @{test='browser-fonts'; sha256=$fonts.docx_sha256}
        $producers["$browser-switch.docx"] = @{test='browser-fonts'; sha256=$fonts.switch_sha256}
        $producers["$browser-resaved.docx"] = @{test='browser-fonts'; sha256=$fonts.resaved_sha256}
    }
}
if ($WriterTables -or $WriterFonts -or $WriterNoteTables -or $WriterNoteFields) {
    $expectedRuns = 0
    foreach ($sample in $producers.Keys | Sort-Object) {
        $actions = if ($WriterNoteTables -and $sample -like '*-pending.docx') { 'Accept','Reject' } else { 'Open' }
        foreach ($decision in $actions) {
            $expectedRuns++
            Test-OfficeFixture Word $sample {
                param($document)
                if ($WriterNoteTables) {
                    $stem = [IO.Path]::GetFileNameWithoutExtension($sample)
                    $author = if ($decision -ne 'Open') { $noteCases."$stem-$decision".changes[0][1] } else { '' }
                    Invoke-WordNoteDecision $document $record $decision $author
                } elseif ($WriterNoteFields) {
                    Update-WordNoteFields $document $record
                }
                $pdf = Export-WordLayout $document $path $record
                if ($WriterNoteTables) {
                    $stage = if ($decision -ne 'Open') { $decision.ToLowerInvariant() + 'ed' }
                             elseif ($sample -match '-(direct|grid|accepted|rejected)\.docx$') { $Matches[1] }
                             else { 'preserved' }
                    Test-WordCitations $document ($sample -ne 'original.docx') -NoteStage $stage
                } elseif ($WriterNoteFields) {
                    Assert-WordNoteFields $record ($sample -ne 'original.docx')
                    $result = & python -B (Join-Path $PSScriptRoot '../../tests/office/note_fields.py') $sample $pdf
                    if ($LASTEXITCODE) { throw "Incorrect note field layout in $sample. Inspect $pdf" }
                    $record.noteLayout = $result | ConvertFrom-Json
                    if ($record.noteLayout.sha256 -ne $record.pdf_sha256) { throw "Wrong PDF for $sample" }
                } elseif ($WriterTables) {
                    $result = & python -B (Join-Path $PSScriptRoot '../../tests/office/nested_tables.py') $sample $pdf
                    if ($LASTEXITCODE) { throw "Incorrect nested table layout in $file. Inspect $pdf" }
                    $record.tables = $result | ConvertFrom-Json
                    if ($record.tables.sha256 -ne $record.pdf_sha256) { throw "Wrong PDF for $file" }
                } else {
                    & python -B (Join-Path $PSScriptRoot '../../tests/office/font_readback.py') $sample $pdf
                    if ($LASTEXITCODE) { throw "Incorrect run fonts in $file. Inspect $pdf" }
                }
            }
        }
    }
    if (!$tested -or ($FixturePattern -eq '*' -and $tested -ne $expectedRuns)) { throw "Incomplete Word run ($tested)" }
    return
}
if ($WriterBreaks) {
    $breaks = $comparison.breaks
    $root = $Folder
    $inline = $comparison.inline_breaks.source_sha256
    $producers = @{
        'source-pending.docx' = @{test='folio-breaks'; sha256=$breaks.source_sha256}
        'inline-pending.docx' = @{test='folio-break-flow'; sha256=$inline}
    }
    foreach ($browser in 'chromium','firefox') {
        foreach ($stage in 'pending','partial','accepted','rejected') {
            $producers["$browser-breaks-$stage.docx"] = @{
                test='browser-breaks'; sha256=$breaks.browsers.$browser.stages.$stage.docx_sha256
            }
        }
    }
}
if ($WriterListTabs) {
    $Folder = Join-Path $Folder 'numbering-tabs'
    $tabs = Get-Content -LiteralPath (Join-Path $Folder 'report.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    if (!$producers.'list-accepted.docx'.sha256 -or $tabs.source -ne $producers.'list-accepted.docx'.sha256) {
        throw 'Missing or stale tab fixture source'
    }
    $producers = @{}
    foreach ($key in 'baseline','move-direct','move-level','direct-only','grid-32','grid-36') {
        $entry = $tabs.cases.$key.sdk
        if ($entry.name -ne "$key.docx" -or !$entry.sha256) { throw "Missing tab fixture $key" }
        $producers[$entry.name] = @{test='numbering-tabs'; sha256=$entry.sha256}
    }
}
if ($WriterBreaks -or $WriterLists -or $WriterListTabs -or $WriterBodyTabs -or $WriterRowHeights -or $WriterAnchors) {
    if ($WriterAnchors) {
        $samples = @('writer-anchors.docx', 'anchors-edited.docx')
    } elseif ($WriterRowHeights) {
        $samples = @('writer-row-heights.docx', 'row-heights-edited.docx')
    } elseif ($WriterBodyTabs) {
        $samples = @('writer-body-tabs.docx', 'body-tabs-edited.docx',
                     'writer-vertical-tabs.docx', 'vertical-tabs-edited.docx')
    } elseif ($WriterLists) {
        $samples = @('writer-numbering.docx','numbering-edited.docx','numbering-saved.docx',
                     'writer-list-overrides.docx','list-pending.docx','list-accepted.docx','list-rejected.docx')
    } else {
        $samples = $producers.Keys | Sort-Object
    }
    foreach ($sample in $samples) {
        if ($sample -notlike $FixturePattern) { continue }
        if (!$producers.$sample.sha256) { throw "Missing evidence for $sample" }
        if ($WriterBreaks) {
            if ($sample -eq 'inline-pending.docx') {
                if ($inline -ne $comparison.schema.inline_break_source.sha256) { throw 'Missing or stale inline break source' }
                $Folder = Join-Path $root 'inline-break-readback'
            } else {
                $Folder = Join-Path $root 'break-readback'
            }
        }
        $stage = if ($sample -eq 'inline-pending.docx') { 'inline-pending' }
                 elseif ($WriterAnchors) { 'anchors' }
                 elseif ($WriterBodyTabs) { 'body-tabs' }
                 elseif ($WriterRowHeights) { 'row-heights' }
                 elseif ($WriterListTabs) { 'accepted' }
                 elseif ($sample -in 'writer-list-overrides.docx','list-pending.docx') { 'list-pending' }
                 elseif ($sample -like '*numbering*.docx') { 'decimal' }
                 else { [IO.Path]::GetFileNameWithoutExtension($sample).Split('-')[-1] }
        $actions = if ($stage -in 'pending','partial','list-pending','inline-pending') { 'Accept','Reject' } else { 'Open' }
        foreach ($action in $actions) {
            Test-OfficeFixture Word $sample {
                param($document)
                if ($WriterAnchors) {
                    $document.Repaginate()
                    Assert-WordAnchors $document $record
                } elseif ($WriterBodyTabs) {
                    if ($sample -notlike '*vertical-tabs*') { Assert-WordTabCells $document $record }
                } elseif ($WriterRowHeights) {
                    $text = $document.Content.Text
                    foreach ($word in 'Hidden', 'Buried', 'V6', 'OffGrid') {
                        if (!$text.Contains($word)) { throw "Word dropped $word from $sample" }
                    }
                } else {
                    $target = Invoke-WordDecision $document $record $stage $action
                }
                if (!$WriterAnchors) { $document.Repaginate() }
                $pdf = [IO.Path]::ChangeExtension($path, "$action.pdf")
                $document.ExportAsFixedFormat($pdf, 17)
                $record.render = [IO.Path]::GetFileName($pdf)
                $record.pdf_sha256 = (Get-FileHash -LiteralPath $pdf).Hash.ToLowerInvariant()
                $layout = if ($WriterAnchors) {
                    & python -B "$PSScriptRoot/../../tests/office/word_anchors.py" $pdf
                } elseif ($WriterRowHeights) {
                    & python -B "$PSScriptRoot/../../tests/office/row_heights.py" $sample $pdf
                } elseif ($WriterBodyTabs) {
                    & python -B "$PSScriptRoot/../../tests/office/body_tabs.py" $sample $pdf
                } else {
                    & python -B "$PSScriptRoot/../../tests/office/word_layout.py" $sample $pdf $target
                }
                $status = $LASTEXITCODE
                if ($layout) { $record.layout = $layout | ConvertFrom-Json }
                if ($status -or !$record.layout) { throw "Incorrect Word layout. Inspect $pdf" }
                if ($WriterLists -or $WriterListTabs) {
                    Assert-WordList $document $record
                }
            }
        }
    }
    $expected = if ($WriterBodyTabs) { 4 } elseif ($WriterAnchors -or $WriterRowHeights) { 2 } elseif ($WriterLists) { 9 } elseif ($WriterListTabs) { 6 } else { 16 }
    if (!$tested -or ($FixturePattern -eq '*' -and $tested -ne $expected)) { throw "Incomplete Word run ($tested)" }
    return
}

Test-OfficeFixture PowerPoint timeline.pptx {
    param($deck)
    $page = $deck.Slides.Item(1)
    $seq = $page.TimeLine.MainSequence
    Write-Output "Effects $($seq.Count), interactive $($page.TimeLine.InteractiveSequences.Count)"
    if ($seq.Count -ne 3) { throw "Expected three effects" }
    for ($i = 1; $i -le $seq.Count; $i++) {
        $effect = $seq.Item($i)
        Write-Output "$i target=$($effect.Shape.Id) trigger=$($effect.Timing.TriggerType) duration=$($effect.Timing.Duration) delay=$($effect.Timing.TriggerDelayTime) behaviors=$($effect.Behaviors.Count)"
        if ($effect.Shape.Id -ne $page.Shapes.Item(2).Id -or
            $effect.Timing.TriggerType -ne $i -or
            [Math]::Abs($effect.Timing.Duration - (0.5 + $i * 0.1)) -gt 0.001 -or
            [Math]::Abs($effect.Timing.TriggerDelayTime - (($i-1) * 0.12)) -gt 0.001 -or
            $effect.Behaviors.Count -ne @(2,1,1)[$i-1]) { throw "Unexpected effect $i" }
    }
}
function Test-SlidePixels($slide, [ValidateSet('geometry','bands','paint','media')][string]$kind) {
    $png = [IO.Path]::ChangeExtension($path, 'png')
    $slide.Export($png, 'PNG', 960, 720)
    $module = Join-Path $PSScriptRoot '../../crates/export/tests'
    $checkImage = @'
import importlib, sys, pymupdf
if not __debug__:
    sys.exit(2)
module, path, name, kind = sys.argv[1:]
sys.path.insert(0, module)
image = pymupdf.Pixmap(path)
edited = name.endswith('-edited.pptx')
if kind == 'bands':
    import geometry_cases
    print(geometry_cases.raster(image, edited, bands=True))
else:
    print(importlib.import_module(kind+'_cases').raster(image, edited))
'@
    & python -c $checkImage $module $png $file $kind
    if ($LASTEXITCODE) { throw "Incorrect PowerPoint rendering of $file. Inspect $png" }
    Write-Output "PowerPoint $kind passed for $file. Inspect $png"
}

. "$PSScriptRoot/powerpoint-table.ps1"
foreach ($stage in '', '-saved', '-edited') {
    Test-OfficeFixture PowerPoint "merged-bands$stage.pptx" {
        param($deck)
        if ($deck.Slides.Count -ne 1) { throw "Wrong slide count in $file" }
        $slide = $deck.Slides.Item(1)
        Test-MergedSlideTable $slide 3 $file $record
        Test-SlidePixels $slide bands
    }
    Test-OfficeFixture PowerPoint "nested-geometry$stage.pptx" {
        param($deck)
        if ($deck.Slides.Count -ne 1) { throw "Wrong slide count in $file" }
        $slide = $deck.Slides.Item(1)
        if ($slide.Shapes.Count -ne 4 -or $slide.Shapes.Item(1).GroupItems.Count -ne 2 -or
            $slide.Shapes.Item(1).GroupItems.Item(1).GroupItems.Count -ne 2) {
            throw "Missing or flattened group in $file"
        }
        if ([Math]::Abs($slide.Shapes.Item(2).Fill.Transparency - 0.5) -gt 0.001) {
            throw "Incorrect overlay transparency in $file"
        }
        Test-MergedSlideTable $slide 4 $file $record
        Test-SlidePixels $slide geometry
    }
    Test-OfficeFixture PowerPoint "media-turns$stage.pptx" {
        param($deck)
        if ($deck.Slides.Count -ne 1) { throw "Wrong slide count in $file" }
        $slide = $deck.Slides.Item(1)
        if ($slide.Shapes.Count -ne 4 -or $slide.Shapes.Item(1).Type -ne 16 -or
            $slide.Shapes.Item(2).GroupItems.Count -ne 2) { throw "Video or group missing in $file" }
        foreach ($index in 3,4) {
            $chart = $slide.Shapes.Item($index).Chart
            $title = if ($stage -eq '-edited' -and $index -eq 4) { 'Updated' } else { 'F' }
            if ($chart.ChartTitle.Text -cne $title -or $chart.SeriesCollection().Count -ne 1 -or
                ($chart.SeriesCollection(1).Values -join ',') -ne '1,6') {
                throw "Incorrect chart $index in $file"
            }
        }
        Test-SlidePixels $slide media
    }
    Test-OfficeFixture PowerPoint "paint-limits$stage.pptx" {
        param($deck)
        if ($deck.Slides.Count -ne 1) { throw "Wrong slide count in $file" }
        $slide = $deck.Slides.Item(1)
        if ($slide.Shapes.Count -ne 12) { throw "Missing image or text in $file" }
        foreach ($index in 5,6) {
            if ($slide.Shapes.Item($index).TextFrame.TextRange.Text -ne 'MMMMMMMMMM') {
                throw "Horizontal overflow discarded text in $file"
            }
        }
        foreach ($index in 7,8,9,10,11) {
            if (($slide.Shapes.Item($index).TextFrame.TextRange.Text -replace '\s','') -ne 'FIRSTLOWER') {
                throw "Vertical overflow discarded text in $file"
            }
        }
        if ($slide.Shapes.Item(12).TextFrame.TextRange.Text -ne 'FIRST') { throw "Wrong fitting control in $file" }
        Test-SlidePixels $slide paint
    }
}

# This deck is downloaded by the browser overflow test, outside the Rust corpus.
if ($FixturePattern -eq 'overflow.pptx' -or (Test-Path -LiteralPath (Join-Path $Folder 'overflow.pptx'))) {
    Test-OfficeFixture PowerPoint 'overflow.pptx' {
        param($deck)
        if ($deck.Slides.Count -ne 1) { throw "Wrong slide count in $file" }
        $slide = $deck.Slides.Item(1)
        if ($slide.Shapes.Count -ne 10) { throw "Missing overflow controls in $file" }
        $lines = $slide.Shapes.Item(2).TextFrame.TextRange.Text -split '[\v\r\n]+'
        if ($lines.Count -ne 516 -or $lines[514] -ne 'Line 515' -or $lines[515] -ne 'footer') {
            throw "Truncated hidden lines in $file"
        }
        $png = [IO.Path]::ChangeExtension($path, 'png')
        $slide.Export($png, 'PNG', 1920, 1080)
        $record.render = [IO.Path]::GetFileName($png)
        $record.render_sha256 = (Get-FileHash -LiteralPath $png -Algorithm SHA256).Hash.ToLowerInvariant()
        $module = Join-Path $PSScriptRoot '../../crates/export/tests'
        $check = 'import sys,pathlib; sys.path.insert(0,sys.argv[1]); import verify_text_edges as t; __debug__ or sys.exit(2); t.package(pathlib.Path(sys.argv[2]).read_bytes()); print(t.raster(t.pdf.Pixmap(sys.argv[3])))'
        & python -B -c $check $module $path $png
        if ($LASTEXITCODE) { throw "Incorrect PowerPoint text or clipping in $file. Inspect $png" }
    }
}

function Assert-PresentationBackground($page, $title, [bool]$changed, $path) {
    $alpha = $title -eq 'Alpha'
    $direct = $changed -and $title -eq 'Copy'
    $expected = if ($direct) { 'FDF0CE' } elseif (!$alpha) { 'E0EFFA' } elseif ($changed) { 'DAF3DA' } else { 'FCFAF2' }
    if ($direct -ne ($page.FollowMasterBackground -eq 0)) {
        throw "Wrong background ownership on $title"
    }
    $owner = if ($direct) { $page } elseif ($alpha) { $page.Design.SlideMaster } else { $page.CustomLayout }
    $bgr = [int]$owner.Background.Fill.ForeColor.RGB
    $actual = '{0:X2}{1:X2}{2:X2}' -f ($bgr -band 255),(($bgr -shr 8) -band 255),(($bgr -shr 16) -band 255)
    if ($actual -ne $expected) { throw "Expected $expected background on $title, got $actual" }
    $png = [IO.Path]::ChangeExtension($path, "$title.png")
    $page.Export($png, 'PNG')
    & python -B "$PSScriptRoot/impress_pages.py" --powerpoint-png $png $path $title
    if ($LASTEXITCODE) { throw "Unexpected background or template drawings on $title. Inspect $png" }
    Remove-Item -LiteralPath $png
}

function Assert-PresentationLayouts($deck, $ratio, $titles) {
    $portrait = $ratio -eq 'portrait'
    $count = if ($portrait) { 2 } else { 1 }
    if ($deck.Designs.Count -ne $count) { throw "Wrong number of masters in $ratio" }
    foreach ($i in 1..$count) {
        $layouts = $deck.Designs.Item($i).SlideMaster.CustomLayouts
        if ($layouts.Count -ne 2) { throw "Missing layout on master $i" }
    }
    foreach ($i in 1..$titles.Count) {
        $page = $deck.Slides.Item($i)
        $switched = $portrait -and $titles[$i-1] -eq 'Copy'
        $owner = if ($switched) { 2 } else { 1 }
        $index = if ($switched -or $titles[$i-1] -eq 'Alpha') { 1 } else { 2 }
        if ($page.Design.Index -ne $owner -or $page.CustomLayout.Index -ne $index) {
            throw "Wrong master or layout on page $i in $ratio"
        }
    }
}

function Assert-PresentationSections($deck, [bool]$edited) {
    $sections = $deck.SectionProperties
    if ($sections.Count -ne 3) { throw "Expected three sections, including empty sections" }
    $ids = '2D997534-BA17-4056-9338-9F399BE79A87','5917E92E-DA28-44D0-B8C0-955D11094FBE','53637D31-26D0-4C22-9897-9AE505DE125F'
    $names = if ($edited) { 'Main','Q&A','Details & "Q2"' } else { 'Main','Q&A','Details' }
    $counts = if ($edited) { 0,0,3 } else { 1,0,1 }
    $next = 1
    foreach ($number in 1..3) {
        $count = $counts[$number-1]
        $first = if ($count) { $next } else { -1 }
        if ([guid]$sections.SectionID($number) -ne [guid]$ids[$number-1] -or
            $sections.Name($number) -cne $names[$number-1] -or
            $sections.SlidesCount($number) -ne $count -or
            $sections.FirstSlide($number) -ne $first) {
            throw "Wrong section identity, name or range at section $number"
        }
        for ($i = 0; $i -lt $count; $i++) {
            if ($deck.Slides.Item($next).SectionIndex -ne $number) {
                throw "Slide $next must belong to section $number"
            }
            $next++
        }
    }
}

function Assert-LocalTextDefaults($deck, [bool]$edited) {
    $page = $deck.Slides.Item(1)
    if ($deck.Slides.Count -ne 4 -or $page.Shapes.Count -ne 4) { throw "Unexpected local text page or shape count" }
    $labels = 'Typography', 'This paragraph checks wrapping', 'Center alignment', 'Right aligned'
    $sizes = 30,21,22.5,21
    $alignment = 1,1,2,3
    foreach ($i in 0..3) {
        $shape = $page.Shapes.Item($i+1)
        $text = $shape.TextFrame.TextRange
        if ($shape.Type -eq 14 -or !$text.Text.Contains($labels[$i]) -or
            $text.Font.Name -ne 'Microsoft YaHei' -or $text.Font.Color.RGB -ne 0x4F3216 -or
            [Math]::Abs($text.Font.Size - $sizes[$i]) -gt 0.1 -or
            $text.Font.Bold -ne -[int]($i -in 0,3) -or $text.ParagraphFormat.Alignment -ne $alignment[$i]) {
            throw "Unexpected local text formatting in box $($i+1)"
        }
    }
    if ($edited) {
        $notes = @($page.NotesPage.Shapes.Placeholders | Where-Object { $_.PlaceholderFormat.Type -eq 2 })
        if ($notes.Count -ne 1 -or $notes[0].TextFrame.TextRange.Text.TrimEnd() -cne '页内文字样式 — local text defaults') {
            throw "Wrong notes in render-audit-edited.pptx"
        }
    }
}

$patternPair = @{}
foreach ($stage in '','-edited') {
    foreach ($kind in "patterns","gradients","tiles","maps","formats","schemes") {
        Test-OfficeFixture PowerPoint "$kind$stage.pptx" {
            param($deck)
            $count = if ($kind -eq "schemes") { 1 } elseif ($kind -eq "patterns") { 58 } else { 6 }
            if ($deck.Slides.Count -ne $count) { throw "Wrong background page count in $file" }
            $images = foreach ($number in 1..$count) {
                $png = [IO.Path]::ChangeExtension($path, "$number.png")
                [void]$deck.Slides.Item($number).Export($png, 'PNG', 960, 720)
                $png
            }
            if ($WpsPatterns) {
                $probe = & python -B "$PSScriptRoot/../../crates/export/tests/background_cases.py" patterns --pattern-probe @images
                if ($LASTEXITCODE) { throw "Incomplete WPS pattern observations for $file" }
                $record.patterns = $probe | ConvertFrom-Json
                $patternPair[$file] = $record.patterns
                if ($stage -and (Compare-Object $patternPair['patterns.pptx'].pages $record.patterns.pages -SyncWindow 0)) {
                    throw 'WPS background pixels changed after the notes edit'
                }
                return
            }
            & python -B "$PSScriptRoot/../../crates/export/tests/background_cases.py" $kind --png $(if ($stage) { "edited" } else { "original" }) @images
            if ($LASTEXITCODE) { throw "Unexpected background colors in $file. Inspect $images" }
            if ($kind -eq "maps") {
                # PowerPoint exposes RGB as an OLE_COLOR with the red channel first in memory.
                $expected = @(0x605040,0x60B020,0x605040,0xD04020,0x302010,0x8844AA)
                foreach ($number in 1..6) {
                    $run = $deck.Slides.Item($number).Shapes.Item(4).TextFrame.TextRange
                    if ($run.Text -cne "Text" -or $run.Font.Color.RGB -ne $expected[$number-1]) {
                        throw "Unexpected tx1 text on page $number in $file"
                    }
                }
            }
        }
    }
    Test-OfficeFixture PowerPoint "render-audit$stage.pptx" {
        param($deck)
        Assert-LocalTextDefaults $deck ($stage -eq '-edited')
    }
}

foreach ($ratio in 'standard','portrait') {
    foreach ($stage in '','-saved','-edited') {
        Test-OfficeFixture PowerPoint "pages-$ratio$stage.pptx" {
            param($deck)
            $width, $height = if ($ratio -eq 'standard') { 720,540 } else { 540,720 }
            $titles = if ($stage -eq '-edited') { 'Beta','Copy','Alpha' } else { 'Alpha','Beta' }
            if ($deck.Slides.Count -ne $titles.Count -or
                [Math]::Abs($deck.PageSetup.SlideWidth - $width) -gt 0.1 -or
                [Math]::Abs($deck.PageSetup.SlideHeight - $height) -gt 0.1) { throw "Wrong pages in $file" }
            Assert-PresentationSections $deck ($stage -eq '-edited')
            Assert-PresentationLayouts $deck $ratio $titles
            for ($i = 1; $i -le $titles.Count; $i++) {
                $page = $deck.Slides.Item($i)
                $title = $titles[$i-1]
                $alpha = $title -eq 'Alpha'
                $size, $left, $original = if ($alpha) { 36,52.5,'Alpha' } else { 24,82.5,'Beta' }
                $changed = $stage -eq '-edited' -and $ratio -eq 'portrait'
                Assert-PresentationBackground $page $title $changed $path
                if ($alpha -and $changed) { $left = 67.5 }
                $id = $page.SlideID
                if (($alpha -and $id -ne 913) -or ($title -eq 'Beta' -and $id -ne 280) -or
                    ($title -eq 'Copy' -and ($id -lt 256 -or $id -in 913,280))) { throw "Wrong ID for $title" }
                $shape = $page.Shapes.Item(1)
                $text = $shape.TextFrame.TextRange
                $rgb = if (!$alpha) { 0x5020A0 } elseif ($changed) { 0x45711E } else { 0x996633 }
                if ($text.Font.Color.RGB -ne $rgb -or $text.Font.Bold -ne -[int]$alpha -or $text.Text -cne $title -or $text.Font.Name -ne 'Georgia' -or
                    [Math]::Abs($text.Font.Size - $size) -gt 0.1 -or
                    [Math]::Abs($shape.Left - $left) -gt 0.1) { throw "Wrong title formatting in $file on page $i" }
                if (!$alpha) {
                    $detail = $page.Shapes.Item(2).TextFrame.TextRange
                    $bodySize = if ($changed -and $title -eq 'Beta') { 21 } else { 17 }
                    if ($detail.Text -cne 'Detail' -or $detail.Font.Size -ne $bodySize -or
                        $detail.Font.Bold -ne -1 -or $detail.Font.Italic -ne -1) { throw "Wrong detail on $title" }
                }
                $notes = @($page.NotesPage.Shapes.Placeholders | Where-Object { $_.PlaceholderFormat.Type -eq 2 })
                if ($notes.Count -ne 1 -or $notes[0].TextFrame.TextRange.Text.TrimEnd() -cne "$original notes`rSecond line") {
                    throw "Wrong notes on $title"
                }
            }
        }
    }
}

function Assert-ExcelThreads($book, [string]$stage) {
    $address = if ($stage -eq "threads") { "B2" } else { "B3" }
    $sheet = $book.Worksheets.Item("Sparse")
    $root = $sheet.Range($address).CommentThreaded
    $other = $book.Worksheets.Item("Unchanged").Range("AA60").CommentThreaded
    $author = [string][char]0x8D75
    $review = -join [char[]](0x5DF2, 0x5BA1, 0x6838)
    if (!$root -or $root.Author.Name -cne "Lee" -or $root.Text() -cne "See @$author & <check>" -or
        !$other -or $other.Author.Name -cne "Lee" -or $other.Text() -cne "Other tab" -or
        $other.Replies.Count -ne 0) { throw "$stage changed a root message or its address" }
    # Replies are exposed as a flat collection. Verify parent IDs separately from the saved file.
    $replies = $root.Replies
    if ($replies.Count -ne 2) { throw "$stage showed $($replies.Count) replies, expected 2" }
    $expected = @{$author = $review; Lee = " Third`nline "}
    for ($i = 1; $i -le $replies.Count; $i++) {
        $reply = $replies.Item($i)
        $name = $reply.Author.Name
        if (!$expected.ContainsKey($name) -or $reply.Text().Replace("`r`n","`n") -cne $expected[$name]) {
            throw "$stage changed reply $i by $name"
        }
        $expected.Remove($name)
    }
}

foreach ($fixture in "threads-direct.xlsx", "threads-edited.xlsx", "threads.xlsx") {
    Test-OfficeFixture Excel $fixture {
        param($book)
        $stage = [IO.Path]::GetFileNameWithoutExtension($fixture)
        $saved = Join-Path $Folder ("excel-" + [guid]::NewGuid().ToString() + "-" + $fixture)
        $book.Worksheets.Item("Sparse").Range("G7").Value2 = 17.0
        $book.SaveCopyAs($saved)
        Write-Output "Saved $saved"
        Assert-ExcelThreads $book $stage
        $copy = $app.Workbooks.Open($saved, 0, $true)
        try {
            Assert-ExcelThreads $copy $stage
            if ($copy.Worksheets.Item("Sparse").Range("G7").Value2 -ne 17) { throw "$stage lost the edit" }
        } finally {
            $copy.Close(0)
            [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($copy)
        }
        & python -B (Join-Path $PSScriptRoot "../../crates/export/tests/check_excel_threads.py") $stage $saved
        if ($LASTEXITCODE) { throw "$stage changed thread metadata" }
    }
}

Test-OfficeFixture Excel imported-standard.xlsx {
    param($book)
    $data = $book.Worksheets.Item("Data")
    $book.Application.CalculateFullRebuild()
    Write-Output "C1 $($data.Range('C1').Value2)"
    if ($data.Range("C1").Value2 -ne 35) { throw "Incorrect initial formula" }
    $data.Range("B2").Value2 = 40.0
    $book.Application.CalculateFullRebuild()
    if ($data.Range("C1").Value2 -ne 65) { throw "Incorrect recalculation" }
    Write-Output "C1 changed $($data.Range('C1').Value2)"
}
$spillRows = [ordered]@{
    "spill.xlsx" = 2
    "spill-grown.xlsx" = 3
    "spill-shrunk.xlsx" = 1
    "spill-blocked.xlsx" = 5
    "spill-restored.xlsx" = 5
}
foreach ($fixture in $spillRows.Keys) {
    Test-OfficeFixture Excel $fixture {
        param($book)
        $sheet = $book.Worksheets.Item("Data")
        $anchor = $sheet.Range("C2")
        if ($anchor.Formula2 -ne "=SEQUENCE(A1,2,5,B1)" -or $sheet.Range("F1").Formula2 -ne "=SUM(C2#)") {
            throw "Unexpected dynamic array formulas"
        }
        foreach ($stage in "opened", "grown", "shrunk", "blocked", "restored") {
            $rows = switch ($stage) {
                "opened" { $spillRows[$fixture] }
                "grown" { 3 }
                "shrunk" { 1 }
                default { 5 }
            }
            $step = if ($stage -eq "restored") { 3 } else { 2 }
            if ($stage -eq "blocked") { $sheet.Range("D6").Value2 = "STOP" }
            if ($stage -eq "restored") {
                $sheet.Range("D6").ClearContents() | Out-Null
                $sheet.Range("B1").Value2 = [double]$step
            }
            if ($stage -ne "opened") { $sheet.Range("A1").Value2 = [double]$rows }
            $book.Application.CalculateFullRebuild()
            if ($sheet.Range("A1").Value2 -ne $rows -or $sheet.Range("B1").Value2 -ne $step -or
                $sheet.Range("H2").CurrentArray.Address($false,$false) -ne "H2:H3" -or
                $sheet.Range("H2").Value2 -ne ($rows+2) -or $sheet.Range("H3").Value2 -ne 2 -or
                $sheet.Range("J2").Value2 -ne "C2#") { throw "Wrong input or fixed matrix after $stage" }
            $stop = $stage -eq "blocked" -or ($fixture -ne "spill-restored.xlsx" -and $stage -ne "restored")
            $blocked = $stop -and $rows -eq 5
            if ($blocked) {
                # Excel returns xlErrSpill (2045) in the low word of the COM error.
                if ($anchor.HasSpill -or !($sheet.Evaluate("ISERROR(C2)*ISERROR(F1)")) -or
                    ($anchor.Value2 -band 0xffff) -ne 2045 -or
                    ($sheet.Range("F1").Value2 -band 0xffff) -ne 2045 -or $sheet.Range("F2").Value2 -ne 1) {
                    throw "Expected #SPILL! at the anchor and its dependent"
                }
            } elseif (!$anchor.HasSpill -or $anchor.SpillingToRange.Address($false,$false) -ne "C2:D$($rows+1)" -or
                $sheet.Range("F1").Value2 -ne ($rows*(10+$step*(2*$rows-1))) -or
                $sheet.Range("F2").Value2 -ne (6+$step)) { throw "Wrong spill or total after $stage" }
            for ($i = 0; $i -lt 10; ++$i) {
                if ($blocked -and $i -eq 0) { continue }
                $address = "$('CD'[$i % 2])$([Math]::Floor($i / 2) + 2)"
                $expected = if ($stop -and $address -eq "D6") { "STOP" }
                            elseif (!$blocked -and $i -lt 2*$rows) { 5+$step*$i }
                if ($sheet.Range($address).Value2 -ne $expected) { throw "Wrong $address after $stage" }
            }
        }
    }
}

foreach ($fixture in "arrays.xlsx", "arrays-saved.xlsx", "arrays-edited.xlsx") {
    Test-OfficeFixture Excel $fixture {
        param($book)
        $sheet = $book.Worksheets.Item("Arrays")
        foreach ($area in "C2:D4", "E2:E4", "F2", "G2:G4", "H2:H4") {
            $cell = $sheet.Range($area.Split(':')[0])
            if (!$cell.HasArray -or $cell.CurrentArray.Address($false, $false) -ne $area) {
                throw "Missing array or incorrect coverage in $area"
            }
        }
        $edited = $fixture -eq "arrays-edited.xlsx"
        foreach ($step in 0,1) {
            $factor = if ($edited) { 5.0 } else { 2.0 }
            if ($step) { $sheet.Range("A2").Value2 = $factor }
            if ($sheet.Range("A2").Value2 -ne $factor) { throw "Incorrect array input" }
            $book.Application.CalculateFullRebuild()
            $expected = if ($edited) {
                @(10,16,40,106,8,4, 6,12,18,182,6,$null, 8,24,48,64,12,12)
            } else {
                @(4,16,16,82,0,-8, 6,12,18,152,6,$null, 8,24,48,40,12,12)
            }
            for ($i = 0; $i -lt 18; ++$i) {
                $address = "$('CDEFGH'[$i % 6])$([Math]::Floor($i / 6) + 2)"
                if ($null -eq $expected[$i]) {
                    if ($sheet.Evaluate("ERROR.TYPE($address)") -ne 2) { throw "Expected #DIV/0! at $address" }
                } else {
                    $actual = $sheet.Range($address).Value2
                    if ($actual -isnot [double] -or $actual -ne $expected[$i]) {
                        throw "Unexpected array result at $address for input $factor"
                    }
                }
            }
            $edited = !$edited
        }
        $sheet.Range("B3").Value2 = 10.0
        $book.Application.CalculateFullRebuild()
        $product, $total = if ($factor -eq 5) { 118,202 } else { 94,172 }
        if ($sheet.Range("D3").Value2 -ne 20 -or $sheet.Range("E3").Value2 -ne 30 -or
            $sheet.Range("G3").Value2 -ne 10 -or $sheet.Range("F2").Value2 -ne $product -or
            $sheet.Range("F3").Value2 -ne $total) { throw "Stale array members after B3 edit" }
    }
}

foreach ($fixture in "formula-errors.xlsx", "formula-errors-saved.xlsx") {
    Test-OfficeFixture Excel $fixture {
        param($book)
        $sheet = $book.Worksheets.Item("Tests")
        $other = $book.Worksheets.Item("Other")
        $sheet.Activate()
        $book.Application.Iteration = $false
        $book.Application.CalculateFullRebuild()
        $cycle = $book.Application.CircularReference
        if (!$cycle -or $cycle.Row -ne 1 -or $cycle.Column -ne 1) { throw "Missing circular reference at A1" }
        if ($sheet.Evaluate("ERROR.TYPE(B1)") -ne 5 -or $sheet.Range("C1").Value2 -ne 17 -or
            $sheet.Range("F1").Value2 -ne 6) { throw "Incorrect unknown function, fallback or independent result" }
        $other.Range("A1").Value2 = 8.0
        $sheet.Range("B1").Formula = "=ABS(D1)"
        $book.Application.CalculateFullRebuild()
        if ($book.Application.CircularReference) { throw "Circular reference remained after repair" }
        foreach ($cell in @{ A1=9; B1=4; C1=4; E1=18; F1=6 }.GetEnumerator()) {
            $result = $sheet.Range($cell.Key)
            if (!$result.HasFormula -or $result.Value2 -ne $cell.Value) { throw "Incorrect repaired result at $($cell.Key)" }
        }
    }
}

function Test-FunctionResults($book, $cases, [bool]$edited, [bool]$date1904) {
    $sheet = $book.Worksheets.Item("Tests")
    $offset = if ($date1904) { 1462 } else { 0 }
    $start = [DateTime]::Now.AddSeconds(-1).ToOADate() - $offset
    $book.Application.CalculateFullRebuild()
    $end = [DateTime]::Now.AddSeconds(1).ToOADate() - $offset
    $factor = if ($edited) { 12 } else { 4 }
    if ($sheet.Range("A2").Value2 -ne $factor -or !$sheet.Range("C3").HasFormula -or
        $sheet.Range("C3").Value2 -ne (10 * $factor)) { throw "Incorrect function input or dependent cell" }
    $errors = @{"#N/A"=7; "#DIV/0!"=2; "#VALUE!"=3}
    for ($i = 0; $i -lt $cases.Count; ++$i) {
        $entry = $cases[$i]
        if ($entry.cases.Count -ne 4 -or $sheet.Range("H$($i+2)").Value2 -cne $entry.name) {
            throw "Unexpected formula row $($i+2)"
        }
        for ($j = 0; $j -lt 4; ++$j) {
            $address = "$('DEFG'[$j])$($i+2)"
            $cell = $sheet.Range($address)
            $case = $entry.cases[$j]
            $expected = if ($edited) { $case[-1] } else { $case[1] }
            if (!$cell.HasFormula) { throw "Missing formula in $address" }
            $actual = $cell.Value2
            $ok = if ($expected -is [string] -and $errors.ContainsKey($expected)) {
                $sheet.Evaluate("ERROR.TYPE($address)") -eq $errors[$expected]
            } elseif ($expected -is [bool]) {
                $actual -is [bool] -and $actual -eq $expected
            } elseif ($expected -is [string] -and $expected -eq "@now") {
                $actual -is [double] -and $actual -ge $start -and $actual -le $end
            } elseif ($expected -is [string] -and $expected -eq "@today") {
                $actual -is [double] -and $actual -in @([Math]::Floor($start),[Math]::Floor($end))
            } elseif ($expected -is [string]) {
                $actual -is [string] -and $actual -ceq $expected
            } else {
                $actual -is [double] -and [Math]::Abs($actual - $expected) -lt 1e-9
            }
            if (!$ok) { throw "$address $($case[0]) returned $actual, expected $expected" }
        }
    }
}

$functions = Get-Content -Raw -Encoding UTF8 (Join-Path $PSScriptRoot "../../tests/office/formulas.json") | ConvertFrom-Json
foreach ($epoch in 1900, 1904) {
    foreach ($stage in "", "-recalculated", "-edited") {
        Test-OfficeFixture Excel "functions-$epoch$stage.xlsx" {
            param($book)
            $edited = $stage -eq "-edited"
            if ([bool]$book.Date1904 -ne ($epoch -eq 1904)) { throw "Incorrect date system in $file" }
            Test-FunctionResults $book $functions $edited ($epoch -eq 1904)
            $book.Worksheets.Item("Tests").Range("A2").Value2 = if ($edited) { 4.0 } else { 12.0 }
            Test-FunctionResults $book $functions (!$edited) ($epoch -eq 1904)
        }
    }
}

foreach ($fixture in "scopes.xlsx", "scopes-edited.xlsx") {
    Test-OfficeFixture Excel $fixture {
        param($book)
        $edited = $fixture -eq "scopes-edited.xlsx"
        $west = $book.Worksheets.Item("West")
        $east = $book.Worksheets.Item("East")
        $summary = $book.Worksheets.Item("Report")
        $row = if ($edited) { 2 } else { 1 }
        $position = if ($edited) { 1 } else { 2 }
        if ($east.Index -ne $position) { throw "Incorrect East position in $fixture" }
        $cells = @($west.Range("B1"), $east.Range("B$row"), $summary.Range("B1"), $west.Range("C1"))
        foreach ($stage in "before", "after") {
            $expected = @(5, 18, 72, 8)
            if ($stage -eq "after") {
                $east.Range("A$row").Value2 = 17.0
                $expected = @(5, 28, 72, 18)
            }
            $book.Application.CalculateFullRebuild()
            for ($i = 0; $i -lt $cells.Count; $i++) {
                $cell = $cells[$i]
                if (!$cell.HasFormula -or $cell.Value2 -ne $expected[$i]) {
                    throw "$fixture $stage $($cell.Parent.Name)!$($cell.Address()) returned $($cell.Value2), expected $($expected[$i])"
                }
            }
            Write-Output "$fixture $stage $($cells.Value2 -join ', ')"
        }
    }
}
foreach ($fixture in "visibility.xlsx", "visibility-edited.xlsx") {
    Test-OfficeFixture Excel $fixture {
        param($book)
        $edited = $fixture -eq "visibility-edited.xlsx"
        $expected = if ($edited) { "Notes" } else { "Overview" }
        if ($book.ActiveSheet.Name -ne $expected) { throw "$fixture opened on an unexpected tab" }
        $states = @{ Inputs = 0; Internal = 2; Overview = -1; Notes = -1 }
        foreach ($name in $states.Keys) {
            if ($book.Worksheets.Item($name).Visible -ne $states[$name]) {
                throw "Unexpected visibility for $name in $fixture"
            }
        }
        $total = $book.Worksheets.Item("Overview").Range("B1")
        $book.Application.CalculateFullRebuild()
        if (!$total.HasFormula -or $total.Value2 -ne 18) { throw "Bad initial total in $fixture" }
        $address = if ($edited) { "B2" } else { "B1" }
        $book.Worksheets.Item("Internal").Range($address).Value2 = 21.0
        $book.Application.CalculateFullRebuild()
        if ($total.Value2 -ne 28) { throw "Bad hidden input reference in $fixture" }
        Write-Output "$fixture opened on $expected and recalculated 18 to 28"
    }
}
function Test-FilteredRows($sheet, [string]$stage, [int]$shift, [int[]]$expected) {
    $hidden = foreach ($row in 1..(11 + $shift)) {
        if ($sheet.Rows.Item($row).Hidden) { $row }
    }
    $wanted = $expected | ForEach-Object { $_ + $shift }
    Write-Output "$stage hidden rows $($hidden -join ',')"
    if (($hidden -join ',') -ne ($wanted -join ',')) {
        throw "$stage expected hidden rows $($wanted -join ',')"
    }
}

foreach ($fixture in "filtered.xlsx", "filtered-edited.xlsx", "filtered-cleared.xlsx") {
    Test-OfficeFixture Excel $fixture {
        param($book)
        $sheet = $book.Worksheets.Item("Data")
        $shift = [int]($fixture -ne "filtered.xlsx")
        $cleared = $fixture -eq "filtered-cleared.xlsx"
        $sumAddress = if ($shift) { "D11" } else { "C10" }
        $total = $sheet.Range($sumAddress)
        $book.Application.CalculateFullRebuild()
        if (!$total.HasFormula -or $total.Value2 -ne 133) { throw "Incorrect sum in $fixture" }
        if ($cleared) {
            if ($sheet.AutoFilterMode -or $sheet.FilterMode) { throw "Unexpected filter in $fixture" }
            Test-FilteredRows $sheet "$fixture opened" $shift @(6, 11)
            return
        }
        $range = if ($shift) { '$B$3:$E$10' } else { '$B$2:$D$9' }
        if (!$sheet.AutoFilterMode -or $sheet.AutoFilter.Range.Address() -ne $range) {
            throw "Incorrect filter range in $fixture"
        }
        Test-FilteredRows $sheet "$fixture opened" $shift @(4, 5, 6, 9, 11)
        # Change a score so a no-op ApplyFilter cannot pass on saved visibility alone.
        $score = if ($shift) { "D6" } else { "C5" }
        $sheet.Range($score).Value2 = 15.0
        $sheet.AutoFilter.ApplyFilter()
        Test-FilteredRows $sheet "$fixture reapplied" $shift @(4, 6, 9, 11)
        $sheet.ShowAllData()
        Test-FilteredRows $sheet "$fixture cleared" $shift @(6, 11)
    }
}
function Assert-ExcelSeries($series, [string]$title, [string[]]$labels, [double[]]$values) {
    $actualLabels = @($series.XValues)
    $actualValues = @($series.Values)
    if ($series.Name -cne $title -or $actualLabels.Count -ne $labels.Count -or $actualValues.Count -ne $values.Count) {
        throw "Excel series $title has an unexpected title or number of points"
    }
    for ($i = 0; $i -lt $labels.Count; $i++) {
        if ($actualLabels[$i] -cne $labels[$i]) { throw "Excel series $title differs at category $($i + 1)" }
    }
    for ($i = 0; $i -lt $values.Count; $i++) {
        if ($actualValues[$i] -ne $values[$i]) {
            throw "Excel series $title differs at point $($i + 1)"
        }
    }
}
function Assert-PowerPointChart($chart, [string]$fixture, [bool]$changed) {
    if ($fixture -like 'scatter-*') {
        if ($chart.SeriesCollection().Count -ne 2 -or !$chart.Axes(1).ReversePlotOrder) {
            throw "Incorrect scatter series or axis direction in $fixture"
        }
        $x = if ($changed) { -1 } else { 4 }
        Assert-ExcelSeries $chart.SeriesCollection(1) 'West' @(-2,2,6) @(2,5,8)
        Assert-ExcelSeries $chart.SeriesCollection(2) 'East' @($x,0) @(4,6)
    } else {
        $edited = $fixture -like '*-edited.pptx'
        $label = if ($edited) { 'Central' } else { 'East' }
        $values = if ($changed) { 15,35,20 } elseif ($edited) { 9,21,12 } else { 6,14,8 }
        if ($chart.SeriesCollection().Count -ne 1) { throw "Unexpected series count in $fixture" }
        $last = if ($changed) { 'Remote' } else { 'South' }
        $title = if ($edited -xor $changed) { 'Adjusted net' } else { 'Net sales' }
        Assert-ExcelSeries $chart.SeriesCollection(1) $title @('North',$label,$last) $values
    }
}

foreach ($fixture in 'label-positions-saved.pptx', 'label-positions-edited.pptx') {
    Test-OfficeFixture PowerPoint $fixture {
        param($presentation)
        $chart = $presentation.Slides.Item(1).Shapes.Item(1).Chart
        $edited = $file -like '*-edited.pptx'
        if ([bool]$chart.Axes(2).ReversePlotOrder -ne $edited) { throw "Incorrect value axis in $file" }
        # Excel XlDataLabelPosition values for outside end, inside end, center, inside base.
        $first = if ($edited) { 3 } else { 2 }
        $positions = @($first,$first,$first,$first,-4108,3,4)
        $text = @('25.0%','(50.0%)','75.0%','(62.5%)','45.00%','(0.800)','C / 60.00%')
        for ($i=0; $i -lt 8; $i++) {
            $point = $chart.SeriesCollection(1+[math]::Floor($i/4)).Points(1+($i%4))
            if ($i -eq 7) {
                if ($point.HasDataLabel) { throw "Deleted label reappeared in $file" }
                continue
            }
            if (!$point.HasDataLabel -or $point.DataLabel.Position -ne $positions[$i] -or
                $point.DataLabel.Text -cne $text[$i]) {
                throw "Incorrect text or placement of label $i in $file"
            }
        }
    }
}

foreach ($fixture in 'embedded-formulas-saved.pptx','embedded-formulas-edited.pptx','scatter-axes-edited.pptx') {
    Test-OfficeFixture PowerPoint $fixture {
        param($presentation)
        $chart = $presentation.Slides.Item(1).Shapes.Item(1).Chart
        Assert-PowerPointChart $chart $fixture $false
        $chart.ChartData.Activate()
        $book = $chart.ChartData.Workbook
        $save = $false
        try {
            if ($book.Application.Path -notmatch 'Microsoft Office') { throw 'Expected Microsoft Excel.' }
            if ($fixture -like 'scatter-*') {
                $book.Worksheets.Item('Data').Range('C2').Value2 = -1.0
            } else {
                $sheet = $book.Worksheets.Item("Q1's Net")
                if ($book.Worksheets.Count -ne 2 -or !$sheet.Range('E9').HasFormula) {
                    throw "Embedded source was flattened in $fixture"
                }
                $inputs = $book.Worksheets.Item('Inputs')
                $inputs.Range('D8').Value2 = 5.0
                $inputs.Range('B2').Value2 = if ($fixture -like '*-edited.pptx') { 2.0 } else { 1.0 }
                $sheet.Range('H5').Value2 = 'Remote'
            }
            $book.Application.CalculateFull()
            if ($fixture -like 'embedded-formulas-*') {
                $totals = if ($fixture -like '*-edited.pptx') { 53,20,30 } else { 14,26,14 }
                if ($inputs.Range('G2').Value2 -ne $totals[0] -or $inputs.Range('H2').Value2 -ne $totals[1] -or $inputs.Range('I2').Value2 -ne $totals[2]) {
                    throw "Wrong row or column selected in $fixture"
                }
            }
            $save = $true
        } finally {
            $book.Close($save)
            [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($book)
        }
        $chart.Refresh()
        Assert-PowerPointChart $chart $fixture $true
        $copy = Join-Path $Folder ("reopened-" + [guid]::NewGuid().ToString() + ".pptx")
        $reopened = $null
        try {
            $presentation.SaveCopyAs($copy, 24)
            $reopened = $app.Presentations.Open($copy, -1, 0, 0)
            Assert-PowerPointChart $reopened.Slides.Item(1).Shapes.Item(1).Chart $fixture $true
        } finally {
            if ($reopened) {
                $reopened.Close()
                [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($reopened)
            }
            if (Test-Path -LiteralPath $copy) { Remove-Item -LiteralPath $copy }
        }
    } -EditChart
}

function Assert-PivotValues($report, [hashtable]$expected, [int]$records, [bool]$changed) {
    $cache = $report.PivotCache()
    $body = $report.DataBodyRange
    if ($cache.RecordCount -ne $records -or $report.PageFields().Count -ne 2 -or
        $report.PivotFields("Channel").CurrentPage.Name -cne "Web" -or
        (!$changed -and $report.PivotFields("State").PivotItems("Void").Visible) -or
        $body.Columns.Count -ne 1 -or $body.Rows.Count -ne $expected.Count) {
        throw "Invalid report filters, shape or record count in $($report.Name)"
    }
    $seen = @{}
    for ($i = 1; $i -le $body.Rows.Count; $i++) {
        $cell = $body.Cells.Item($i, 1)
        $key = $cell.Offset(0, -1).Value2
        if (!$expected.ContainsKey($key) -or $seen.ContainsKey($key) -or $cell.Value2 -ne $expected[$key]) {
            throw "Unexpected group $key or value in $($report.Name)"
        }
        $seen[$key] = $true
    }
}

foreach ($fixture in "report-pivots.xlsx", "report-pivots-edited.xlsx") {
    Test-OfficeFixture Excel $fixture {
        param($book)
        $edited = $fixture.EndsWith("-edited.xlsx")
        $records = if ($edited) { 9 } else { 8 }
        $east = if ($edited) { 44,3,22 } else { 24,3,12 }
        $data = $book.Worksheets.Item("Data")
        foreach ($changed in $false, $true) {
            if ($changed) {
                $data.Range("B3").Value2 = 50.0
                $data.Range("B8").Value2 = 8.0
                $data.Range("D6").Value2 = "Open"
                $data.Range("C7").Value2 = "Web"
            }
            $i = 0
            foreach ($name in "Sum","Count","Average") {
                $sheet = $book.Worksheets.Item($name)
                if ($sheet.PivotTables().Count -ne 1) { throw "Missing report on $name" }
                $report = $sheet.PivotTables(1)
                if ($changed -and !$report.RefreshTable()) { throw "Could not refresh $name" }
                $expected = @{ East = $east[$i]; West = @(20,1,20)[$i] }
                if ($edited) { $expected.North = @(9,1,9)[$i] }
                if ($changed) {
                    $expected.East = @(72,3,24)[$i]
                    $expected.West = @(420,2,210)[$i]
                    $expected.Other = @(800,1,800)[$i]
                }
                if ($WpsPivots) {
                    # WPS includes headings in DataBodyRange and misreports RecordCount.
                    # Check worksheet coordinates and refreshed results independently.
                    if ($sheet.Range("B1").Value2 -cne "Web" -or $report.PageFields().Count -ne 2) {
                        throw "Missing page fields on $name"
                    }
                    $row = 5
                    $seen = @{}
                    while ($row -lt (5 + $expected.Count)) {
                        $key = $sheet.Range("A$row").Value2
                        if (!$key -or !$expected.ContainsKey($key) -or $seen.ContainsKey($key) -or
                            $sheet.Range("B$row").Value2 -ne $expected[$key]) {
                            throw "Unexpected group $key at $name row $row"
                        }
                        $seen[$key] = $true
                        $row++
                    }
                    if ($sheet.Range("A$row").Value2) { throw "Extra result on $name" }
                } else {
                    Assert-PivotValues $report $expected $records $changed
                }
                $i++
            }
        }
    }
}

foreach ($fixture in "linked-series.xlsx", "linked-series-edited.xlsx", "named-series.xlsx", "named-series-last.xlsx", "named-series-edited.xlsx") {
    Test-OfficeFixture Excel $fixture {
        param($book)
        $edited = $fixture.EndsWith("-edited.xlsx")
        $report = $book.Worksheets.Item("Report")
        $chart = $report.ChartObjects(1).Chart
        if ($chart.SeriesCollection().Count -ne 2 -or $report.ChartObjects(1).TopLeftCell.Address() -ne '$B$2') {
            throw "Incorrect series count or report anchor in $fixture"
        }
        $labels = if ($edited) { "East","North","West" } else { "East","West","South" }
        $first = if ($edited) { 10,15,20 } else { 10,20,5 }
        $second = if ($edited) { 1,8,2 } else { 1,2,3 }
        $title = if ($edited) { "Revenue" } else { "Sales" }
        Assert-ExcelSeries $chart.SeriesCollection(1) $title $labels $first
        Assert-ExcelSeries $chart.SeriesCollection(2) "Returns" $labels $second
        $sourceName = if ($edited) { "Q2's Net" } else { "Q1's Data" }
        $inputs = $book.Worksheets.Item($sourceName)
        $inputs.Cells.Item(1, (2 + [int]$edited)).Value2 = "Adjusted"
        $inputs.Cells.Item(3, (3 + [int]$edited)).Value2 = -4.5
        $book.Worksheets.Item("Places").Range("A3").Value2 = "Other"
        $book.Application.CalculateFull()
        $chart.Refresh()
        $labels[1] = "Other"
        $second[1] = -4.5
        Assert-ExcelSeries $chart.SeriesCollection(1) "Adjusted" $labels $first
        Assert-ExcelSeries $chart.SeriesCollection(2) "Returns" $labels $second
        if ($fixture.StartsWith("named-series")) {
            # Retarget only the workbook name. The identically named local
            # series must keep its original cells and the updated middle point.
            $replacement = 41,42,43
            for ($i = 0; $i -lt $replacement.Count; $i++) {
                $inputs.Cells.Item(2 + $i, 6).Value2 = [double]$replacement[$i]
            }
            $globalName = $book.Names.Item("Amounts")
            $globalName.RefersTo = "='" + $sourceName.Replace("'", "''") + "'!" + '$F$2:$F$4'
            $book.Application.CalculateFull()
            $chart.Refresh()
            Assert-ExcelSeries $chart.SeriesCollection(1) "Adjusted" $labels $replacement
            Assert-ExcelSeries $chart.SeriesCollection(2) "Returns" $labels $second
        }
    }
}
foreach ($fixture in "dynamic-series-edited.xlsx", "index-series-edited.xlsx") {
    Test-OfficeFixture Excel $fixture {
        param($book)
        $chart = $book.Worksheets.Item("Report").ChartObjects(1).Chart
        $inputs = $book.Worksheets.Item("Q1's Data")
        $labels = "East","Central","South"
        Assert-ExcelSeries $chart.SeriesCollection(1) "Revenue" $labels @(10,20,17)
        Assert-ExcelSeries $chart.SeriesCollection(2) "Returns" $labels @(1,7.5,3)
        $inputs.Range("C5").Value2 = 31
        $places = $book.Worksheets.Item("Places")
        if ($fixture -eq "index-series-edited.xlsx") {
            $book.Application.CalculateFull()
            $chart.Refresh()
            Assert-ExcelSeries $chart.SeriesCollection(1) "Revenue" $labels @(10,20,17)
            $places.Range("B5").Value2 = 1
            $places.Range("C7").Value2 = -6
            $inputs.Range("F7").Value2 = "Remote"
        } else {
            $inputs.Range("D7").Value2 = -6
            $places.Range("A7").Value2 = "Remote"
        }
        $book.Application.CalculateFull()
        $chart.Refresh()
        $labels[2] = "Remote"
        Assert-ExcelSeries $chart.SeriesCollection(1) "Revenue" $labels @(10,20,17,31)
        Assert-ExcelSeries $chart.SeriesCollection(2) "Returns" $labels @(1,7.5,-6)
    }
}
foreach ($fixture in "drawing-areas.xlsx", "drawing-areas-edited.xlsx") {
    Test-OfficeFixture Excel $fixture {
        param($book)
        $sheet = $book.Worksheets.Item("Data")
        $edited = $fixture -eq "drawing-areas-edited.xlsx"
        $area = if ($edited) { '$C$4:$E$35,$H$41:$J$44' } else { '$C$4:$E$35,$G$40:$I$43' }
        $setup = $sheet.PageSetup
        if ($setup.PrintArea -ne $area -or $setup.PrintTitleRows -ne '$1:$1' -or $setup.PrintTitleColumns -ne '$A:$A') {
            throw "Incorrect print areas or titles in $fixture"
        }
        $chartOrigin = if ($edited) { '$G$41' } else { '$F$40' }
        if ($sheet.Shapes.Count -ne 7 -or $sheet.ChartObjects().Count -ne 1 -or
            $sheet.ChartObjects(1).TopLeftCell.Address() -ne $chartOrigin) {
            throw "Incorrect drawing count or chart anchor in $fixture"
        }
        $pdf = Join-Path $Folder ($fixture.Replace(".xlsx", "-excel.pdf"))
        $sheet.ExportAsFixedFormat(0, $pdf, 0, $false, $false)
        Write-Output "Excel PDF $pdf"
        $chart = $sheet.ChartObjects(1).Chart
        Assert-ExcelSeries $chart.SeriesCollection(1) "Sales" @("East","West","East") @(10,20,5)
        $sheet.Range("A3").Value2 = "South"
        $sheet.Range("B3").Value2 = -7.5
        $book.Application.CalculateFull()
        $chart.Refresh()
        Assert-ExcelSeries $chart.SeriesCollection(1) "Sales" @("East","South","East") @(10,-7.5,5)
    }
}
foreach ($fixture in "rich-colors.xlsx", "rich-roundtrip.xlsx") {
    Test-OfficeFixture Excel $fixture {
        param($book)
        $sheet = $book.Worksheets.Item("Runs")
        if (!$sheet.AutoFilterMode -or $sheet.AutoFilter.Filters.Item(2).Operator -ne 9 -or
            $sheet.Range("B2").Value2 -ne $sheet.Range("B3").Value2 -or
            $sheet.Range("B2").Characters(5,4).Font.Color -ne 0xFF6633) {
            throw "Incorrect rich text or color criterion in $fixture"
        }
        Test-FilteredRows $sheet "$fixture opened" 0 @(3,5,6,8)
        $sheet.AutoFilter.ApplyFilter()
        Test-FilteredRows $sheet "$fixture reapplied" 0 @(3,5,6,8)
        $sheet.Range("B4").Characters(4,3).Font.Color = 0
        $sheet.AutoFilter.ApplyFilter()
        Test-FilteredRows $sheet "$fixture changed" 0 @(3,4,5,6,8)
        $sheet.ShowAllData()
        Test-FilteredRows $sheet "$fixture cleared" 0 @()
    }
}

foreach ($fixture in "colored.xlsx", "colored-edited.xlsx", "colored-replaced.xlsx", "colored-defaults.xlsx") {
    Test-OfficeFixture Excel $fixture {
        param($book)
        foreach ($tab in "Fill", "Font") {
            $sheet = $book.Worksheets.Item($tab)
            $expected = switch ("$fixture/$tab") {
                "colored.xlsx/Fill"          { 3,6,7,8 }
                "colored.xlsx/Font"          { 2,5,6,8 }
                "colored-defaults.xlsx/Fill" { 2,3,4,5,6,7 }
                "colored-defaults.xlsx/Font" { 2,3,4,7 }
                "colored-edited.xlsx/Fill"   { 2,3,7,8 }
                "colored-edited.xlsx/Font"   { 5,6,8 }
                "colored-replaced.xlsx/Fill" { 3,4,5,6,8 }
                "colored-replaced.xlsx/Font" { 3,6,7,8 }
            }
            $font = $tab -eq "Font" -and $fixture -ne "colored-replaced.xlsx"
            $defaults = $fixture -eq "colored-defaults.xlsx"
            $operator = if ($font) { 9 } else { 8 }
            if (!$sheet.AutoFilterMode -or $sheet.AutoFilter.Range.Address() -ne '$A$1:$B$8' -or
                !$sheet.AutoFilter.Filters.Item(2).On -or
                (!$defaults -and $sheet.AutoFilter.Filters.Item(2).Operator -ne $operator)) {
                throw "Incorrect color criterion in $fixture/$tab"
            }
            Test-FilteredRows $sheet "$fixture/$tab opened" 0 $expected
            $sheet.AutoFilter.ApplyFilter()
            Test-FilteredRows $sheet "$fixture/$tab reapplied" 0 $expected
            # Excel's Color property encodes red in the low byte.
            $row = if ($defaults) { 8 } else { 4 }
            $sheet.Range("B$row").Interior.Color = 0x3322DD
            $sheet.Range("B$row").Font.Color = 0
            $sheet.AutoFilter.ApplyFilter()
            $changed = if ($expected -contains $row) { $expected | Where-Object { $_ -ne $row } } else { ($expected + $row) | Sort-Object }
            Test-FilteredRows $sheet "$fixture/$tab changed" 0 $changed
            $sheet.ShowAllData()
            Test-FilteredRows $sheet "$fixture/$tab cleared" 0 @()
        }
    }
}
foreach ($system in 1900, 1904) {
    foreach ($stage in "", "-edited", "-regrouped") {
        $fixture = "grouped-$system$stage.xlsx"
        Test-OfficeFixture Excel $fixture {
            param($book)
            $sheet = $book.Worksheets.Item("Data")
            $february = if ($system -eq 1904) { 43861.0 } else { 45323.0 }
            if ([bool]$book.Date1904 -ne ($system -eq 1904) -or $sheet.Range("B3").Value2 -ne $february -or
                $sheet.Range("B10").Value2 -isnot [string] -or $sheet.Range("B10").Value2 -ne "2024-02-01") {
                throw "Incorrect date system, serial or text in $fixture"
            }
            if (!$sheet.AutoFilterMode -or $sheet.AutoFilter.Range.Address() -ne '$A$1:$B$11' -or
                !$sheet.AutoFilter.Filters.Item(2).On) { throw "Missing date group filter in $fixture" }
            $hidden = switch ($stage) {
                "-regrouped" { 2,4,5,8,9,10,11 }
                "-edited" { 4,5,7,10,11 }
                default { 2,5,7,10,11 }
            }
            Test-FilteredRows $sheet "$fixture opened" 0 $hidden
            $sheet.AutoFilter.ApplyFilter()
            Test-FilteredRows $sheet "$fixture reapplied" 0 $hidden
            $sheet.Range("B3").Value2 = $february - 1
            $sheet.AutoFilter.ApplyFilter()
            Test-FilteredRows $sheet "$fixture changed" 0 (($hidden + 3) | Sort-Object)
            $sheet.ShowAllData()
            Test-FilteredRows $sheet "$fixture cleared" 0 @()
        }
    }
}
foreach ($fixture in "ranked.xlsx", "ranked-edited.xlsx", "ranked-low.xlsx", "ranked-bottom.xlsx") {
    Test-OfficeFixture Excel $fixture {
        param($book)
        $sheet = $book.Worksheets.Item("Data")
        if (!$sheet.AutoFilterMode -or $sheet.AutoFilter.Range.Address() -ne '$B$2:$C$10') {
            throw "Incorrect rank range in $fixture"
        }
        $rank = $sheet.AutoFilter.Filters.Item(2)
        $bottom = $fixture -in "ranked-low.xlsx", "ranked-bottom.xlsx"
        $operator = if ($bottom) { 6 } else { 3 } # xlBottom10Percent or xlTop10Items
        $amount = if ($bottom) { 25 } else { 2 }
        if (!$rank.On -or $rank.Operator -ne $operator -or [int]($rank.Criteria1.ToString().TrimStart('=')) -ne $amount) {
            throw "Incorrect rank criteria in $fixture"
        }
        $original = $fixture -eq "ranked.xlsx"
        $hidden = if ($bottom) { 3,4,5,6,7 } elseif ($original) { 3,7,8,9,10 } else { 4,6,7,8,9,10 }
        Test-FilteredRows $sheet "$fixture opened" 0 $hidden
        $sheet.AutoFilter.ApplyFilter()
        Test-FilteredRows $sheet "$fixture reapplied" 0 $hidden
        $sheet.Range("C3").Value2 = if ($original) { 100.0 } else { 0.0 }
        $sheet.AutoFilter.ApplyFilter()
        $changed = if ($bottom) { 4,5,6,7,9,10 } elseif ($original) { 4,6,7,8,9,10 } else { 3,7,8,9,10 }
        Test-FilteredRows $sheet "$fixture changed" 0 $changed
        $sheet.ShowAllData()
        Test-FilteredRows $sheet "$fixture cleared" 0 @()
    }
}
Test-OfficeFixture Word writer-citations.docx { param($doc) Test-WordCitations $doc $false }
Test-OfficeFixture Word citations-edited.docx { param($doc) Test-WordCitations $doc $true }
# Browser downloads can also be checked independently of the fixture set.
foreach ($variant in $WordNoteStarts.Keys) {
    $download = "citations-$variant.docx"
    if ($FixturePattern -ne $download -and !(Test-Path -LiteralPath (Join-Path $Folder $download))) { continue }
    Test-OfficeFixture Word $download {
        param($doc)
        Test-WordCitations $doc $true -Variant $variant
        $pdf = [IO.Path]::ChangeExtension($path, 'pdf')
        $doc.ExportAsFixedFormat($pdf, 17)
        $record.render = [IO.Path]::GetFileName($pdf)
        $record.pdf_sha256 = (Get-FileHash -LiteralPath $pdf -Algorithm SHA256).Hash.ToLowerInvariant()
        & python -B (Join-Path $PSScriptRoot '../../crates/export/tests/writer_citations.py') --native $variant $pdf
        if ($LASTEXITCODE) { throw "Wrong note markers in $file. Inspect $pdf" }
    }
}

$cases = Get-Content -LiteralPath (Join-Path $PSScriptRoot '../../tests/office/writer-pagination.json') -Raw | ConvertFrom-Json
foreach ($stem in $cases.PSObject.Properties.Name) {
    Test-OfficeFixture Word "$stem.docx" {
        param($doc)
        $pagination = Get-Content -LiteralPath (Join-Path $Folder 'pagination.json') -Raw -Encoding UTF8 | ConvertFrom-Json
        if ($record.input_sha256 -ne $pagination.sha256.$file) { throw "Unexpected pagination input $file" }
        $doc.Repaginate()
        $referenceError = $null
        if ($stem -match '^folio-(fallback|regional)(-edited)?$') {
            Read-WordSeparators $doc $record
        }
        if ($stem -like 'note-grid*') {
            if ($doc.Footnotes.Count -ne 2) { throw "Missing notes in $file" }
            $fields = $doc.Footnotes.Item(1).Range.Fields
            $record.field_count = $fields.Count
            if ($fields.Count -ne 3 -or $fields.Update() -ne 0) { throw "Note page fields failed in $file" }
            $doc.Repaginate()
        }
        if ($stem -in 'folio-sequences','folio-sequences-edited') {
            $expected = if ($stem -eq 'folio-sequences') { 5 } else { 4 }
            $record.field_count = $doc.Fields.Count
            if ($record.field_count -ne $expected) { throw "Lost sequence or formula in $file" }
        }
        if ($stem -like 'column-note-next*' -or
            $stem -match '^folio-(sequences|nested|branch|locations|running|bookmark|references|ranges|crossrefs|fallback|regional)(-edited)?$') {
            $record.field_update = $doc.Fields.Update()
            if ($record.field_update -ne 0) { throw "Field update failed in $file" }
            if ($stem -match '^folio-(ranges|crossrefs)(-edited)?$') {
                try { Assert-WordReferences $doc $stem $record } catch { $referenceError = $_ }
            }
            if ($stem -match '^folio-bookmark(-edited)?$') {
                Assert-WordSequenceBookmark $doc
            }
            if ($stem -match '^folio-(running|references|fallback|regional)(-edited)?$') {
                $doc.Repaginate()
                foreach ($band in @($doc.Sections.Item(1).Headers.Item(1), $doc.Sections.Item(1).Footers.Item(1))) {
                    if ($band.Range.Fields.Update() -ne 0) { throw "Running field update failed in $file" }
                }
            }
            $doc.Repaginate()
            if ($stem -like 'column-note-next*') {
                try { Assert-WordColumnSections $doc $stem $record } catch { $referenceError = $_ }
            }
        }
        $pdf = Join-Path $Folder "$stem-word.pdf"
        $doc.ExportAsFixedFormat($pdf, 17)
        $record.pdf_sha256 = (Get-FileHash -LiteralPath $pdf -Algorithm SHA256).Hash.ToLowerInvariant()
        $observed = & python -B (Join-Path $PSScriptRoot "../../crates/export/tests/writer_pagination.py") --word $stem $pdf
        $status = $LASTEXITCODE
        if ($observed) { $record.numbering = $observed | ConvertFrom-Json }
        if ($referenceError) { throw $referenceError }
        if ($stem -like 'long-body-*') { Assert-WordLongBody $doc $record }
        if ($status -ne 0) { throw "Word page or note numbering mismatch for $file" }
    }
}

function Test-WordColumns($document, [bool]$edited) {
    $document.Repaginate()
    if ($document.Sections.Count -ne 3 -or $document.ComputeStatistics(2) -ne 3 -or $document.Shapes.Count -ne 2) {
        throw "Expected three sections, three pages and two floating pictures"
    }
    $labels = @($(if ($edited) { 'West!' } else { 'West' }), 'Alpha', 'Narrow')
    foreach ($index in 1..3) {
        $section = $document.Sections.Item($index)
        $widths = switch ($index) {
            1 { 252, 252 }
            2 { 168, 168, 168 }
            3 { 180, 330 }
        }
        $gap = @(24, 12, 18)[$index - 1]
        $first = ($section.Range.Text -split '[\r\x0c\x0e]')[0].Trim()
        if ($first -cne $labels[$index - 1]) { throw "Incorrect first paragraph in section $index" }
        Assert-WordSectionGrid $section.PageSetup.TextColumns $index $widths $gap ($index -eq 1)
    }
}
Test-OfficeFixture Word writer-columns.docx { param($doc) Test-WordColumns $doc $false }
Test-OfficeFixture Word columns-edited.docx { param($doc) Test-WordColumns $doc $true }
Test-OfficeFixture Word sections.docx {
    param($doc)
    $doc.Repaginate()
    $second = $doc.Sections.Item(2)
    Write-Output "Sections $($doc.Sections.Count), header $($second.Headers.Item(1).Range.Text.Trim()), even $($second.Headers.Item(3).Range.Text.Trim()), start $($second.Footers.Item(1).PageNumbers.StartingNumber)"
    if ($doc.Sections.Count -ne 2 -or $second.Headers.Item(1).Range.Text.Trim() -ne "Chapter" -or
        $second.Headers.Item(3).Range.Text.Trim() -ne "Verso" -or
        $second.Footers.Item(1).PageNumbers.StartingNumber -ne 7) { throw "Incorrect section layout" }
}
if ($WpsPatterns -and $tested -ne 2) { throw 'WPS pattern comparison requires the source and the edited file' }
if (!$tested) { throw "No Office fixture matched $FixturePattern" }
