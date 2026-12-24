# Use generated local fixtures on a Windows test desktop with Office installed.
param([Parameter(Mandatory)][string]$Folder)
$ErrorActionPreference = "Stop"
$Folder = (Resolve-Path -LiteralPath $Folder).Path
function Test-OfficeFixture([string]$name, [string]$file, [scriptblock]$check) {
    $app = $null
    $doc = $null
    $owned = $false
    $wps = $false
    $processName = @{ PowerPoint = "POWERPNT"; Word = "WINWORD"; Excel = "EXCEL" }[$name]
    if (Get-Process -Name $processName -ErrorAction SilentlyContinue) { throw "$name already running. Use an isolated test desktop." }
    $path = Join-Path $Folder ("test-" + [guid]::NewGuid().ToString() + "-" + $file)
    Copy-Item -LiteralPath (Join-Path $Folder $file) -Destination $path
    try {
        Write-Output "Opening $file"
        $app = New-Object -ComObject "$name.Application"
        $collection = @{ PowerPoint = "Presentations"; Word = "Documents"; Excel = "Workbooks" }[$name]
        if ($app.$collection.Count -ne 0) { throw "$name already has open documents." }
        $owned = $true
        $app.AutomationSecurity = 3
        $provider = if ($app.Path -match 'Kingsoft|WPS') { 'WPS' } elseif ($app.Path -match 'Microsoft Office') { 'Microsoft Office' } else { 'Unknown' }
        $wps = $provider -eq "WPS"
        Write-Output "$name API via $provider $($app.Version)"
        switch ($name) {
            "PowerPoint" {
                $app.DisplayAlerts = 1
                $doc = $app.Presentations.Open($path, -1, 0, 0)
            }
            "Excel" {
                $app.DisplayAlerts = $false
                $doc = $app.Workbooks.Open($path, 0, $true)
            }
            "Word" {
                $app.DisplayAlerts = 0
                $doc = $app.Documents.Open($path, $false, $true, $false)
            }
        }
        & $check $doc
    }
    finally {
        if ($doc) {
            if ($name -eq "PowerPoint") { $doc.Close() } else { $doc.Close(0) }
            [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($doc)
        }
        if ($app) {
            # WPS tears down its COM server on closing the last window.
            if ($owned -and !$wps -and $app.$collection.Count -eq 0) { $app.Quit() }
            [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($app)
        }
        [GC]::Collect()
        [GC]::WaitForPendingFinalizers()
        Remove-Item -LiteralPath $path
    }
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
Test-OfficeFixture Word sections.docx {
    param($doc)
    $doc.Repaginate()
    $second = $doc.Sections.Item(2)
    Write-Output "Sections $($doc.Sections.Count), header $($second.Headers.Item(1).Range.Text.Trim()), even $($second.Headers.Item(3).Range.Text.Trim()), start $($second.Footers.Item(1).PageNumbers.StartingNumber)"
    if ($doc.Sections.Count -ne 2 -or $second.Headers.Item(1).Range.Text.Trim() -ne "Chapter" -or
        $second.Headers.Item(3).Range.Text.Trim() -ne "Verso" -or
        $second.Footers.Item(1).PageNumbers.StartingNumber -ne 7) { throw "Incorrect section layout" }
}
