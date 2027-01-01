param([switch]$SkipBuild, [ValidateRange(2, 100)][int]$Samples = 3)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/workspace.ps1"
$metadata = Get-SyntraWorkspaceMetadata
$root = Join-Path $metadata.target_directory ("calc-ui-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $root | Out-Null
Write-Host "Calc timing evidence in $root"
$scenarios = [ordered]@{
    save = 'Calc CSV keeps'
    filter = 'Calc separates manual hiding from filter history'
}
$failures = @()
foreach ($scenario in $scenarios.Keys) {
    foreach ($workers in 1, 2) {
        $case = "$scenario-workers-$workers"
        $report = Join-Path $root "$case.json"
        $previous = $env:SYNTRA_CALC_BARRIER
        try {
            $env:SYNTRA_CALC_BARRIER = if ($workers -eq 2) { $root } else { $null }
            & "$PSScriptRoot/test-e2e.ps1" -Release -SkipBuild:$SkipBuild -Grep $scenarios[$scenario] -RepeatEach $Samples -Workers $workers -ReportCopy $report
            # The build completed even if Playwright exited before writing JSON.
            $SkipBuild = $true
            $reported = Test-Path -LiteralPath $report -PathType Leaf
            if ($LASTEXITCODE -or !$reported) {
                throw "Playwright exited with $LASTEXITCODE. Report present = $reported"
            }
        }
        catch {
            # A failed initial build leaves no shared binary to measure.
            if (!$SkipBuild) { throw }
            $failures += "$case ($($_.Exception.Message))"
            Write-Warning $failures[-1]
        }
        finally { $env:SYNTRA_CALC_BARRIER = $previous }
    }
}
if ($failures.Count) {
    throw "Incomplete Calc measurements in $root. Failed runs = $($failures -join ', ')"
}
& node "$PSScriptRoot/compare-calc-ui.mjs" $root $Samples
if ($LASTEXITCODE) { throw 'Invalid Calc timing evidence' }
if ($IsWindows) {
    $rows = & python -B "$PSScriptRoot/inspect_calc_scheduling.py" "$root/comparison.json" --local-logs
    if ($LASTEXITCODE) { throw 'Invalid Calc server timing evidence' }
    $rows | Set-Content -LiteralPath "$root/scheduling.jsonl" -Encoding utf8NoBOM
}
