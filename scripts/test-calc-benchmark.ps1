# Test the real batch runner with deterministic failing Playwright launchers.
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/workspace.ps1"
$target = (Get-SyntraWorkspaceMetadata).target_directory
$dir = Join-Path $target ("calc-batch-control-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $dir | Out-Null
Copy-Item -LiteralPath "$PSScriptRoot/benchmark-calc-ui.ps1" -Destination $dir
Set-Content -LiteralPath "$dir/workspace.ps1" -Value 'function Get-SyntraWorkspaceMetadata { @{target_directory=$PSScriptRoot} }'
Set-Content -LiteralPath "$dir/test-e2e.ps1" -Value @'
param([switch]$Release, [switch]$SkipBuild, [string]$Grep, [int]$RepeatEach, [int]$Workers, [string]$ReportCopy)
$batch = Split-Path -Parent $ReportCopy
$name = [IO.Path]::GetFileNameWithoutExtension($ReportCopy)
$valid = $Release -and $RepeatEach -eq 3 -and ($SkipBuild -eq ($name -ne 'save-workers-1')) -and
    ($name -like "*-$Workers") -and ($Grep -like 'Calc *') -and
    (($Workers -eq 1 -and !$env:SYNTRA_CALC_BARRIER) -or ($Workers -eq 2 -and $env:SYNTRA_CALC_BARRIER -eq $batch))
Add-Content -LiteralPath "$batch/attempts.txt" -Value "$name $valid"
if ($name -eq 'save-workers-2') { throw 'startup failure' }
if ($name -eq 'filter-workers-1') { exit 0 }
Set-Content -LiteralPath $ReportCopy -Value $name
if ($name -eq 'save-workers-1') { exit 9 }
exit 0
'@

$previous = $env:SYNTRA_CALC_BARRIER
try {
    $env:SYNTRA_CALC_BARRIER = 'parent'
    $failure = $null
    try { & "$dir/benchmark-calc-ui.ps1" } catch { $failure = $_.Exception.Message }
    if ($env:SYNTRA_CALC_BARRIER -ne 'parent') { throw 'Leaked parallel barrier' }
} finally {
    $env:SYNTRA_CALC_BARRIER = $previous
}
$batch = (Get-ChildItem -LiteralPath $dir -Directory -Filter 'calc-ui-*').FullName
$attempts = (Get-Content -LiteralPath "$batch/attempts.txt") -join ','
if ($attempts -ne 'save-workers-1 True,save-workers-2 True,filter-workers-1 True,filter-workers-2 True') {
    throw "Skipped, reused or misconfigured Calc run ($attempts)"
}
if ($failure -notlike 'Incomplete Calc measurements*save-workers-1*9*save-workers-2*startup failure*filter-workers-1*False*' -or
    $failure -like '*filter-workers-2*') { throw "Incorrect failure summary ($failure)" }
$reports = (Get-ChildItem -LiteralPath $batch -Filter '*.json' | Sort-Object Name).BaseName
if (($reports -join ',') -ne 'filter-workers-2,save-workers-1') { throw 'Wrong retained Calc reports' }
foreach ($name in $reports) {
    if ((Get-Content -LiteralPath "$batch/$name.json") -ne $name) { throw "Overwritten $name" }
}
foreach ($trace in @(@{DatabaseTrace=$true}, @{PdfSaveTrace=$true})) {
    $failure = $null
    try {
        & "$PSScriptRoot/test-e2e.ps1" -ReportCopy "$batch/invalid.json" -SkipBuild @trace
    } catch { $failure = $_.Exception.Message }
    if ($failure -ne 'Calc timing requires summary-only request logging') { throw "Mixed tracing accepted ($failure)" }
}
# A failed initial build must not fall back to an old release binary.
Set-Content -LiteralPath "$dir/test-e2e.ps1" -Value @'
Add-Content -LiteralPath "$PSScriptRoot/build-attempts.txt" -Value 'build'
throw 'Build unavailable'
'@
$failure = $null
try { & "$dir/benchmark-calc-ui.ps1" } catch { $failure = $_.Exception.Message }
if ($failure -ne 'Build unavailable' -or @(Get-Content -LiteralPath "$dir/build-attempts.txt").Count -ne 1) {
    throw 'Continued with an unverified build'
}
& node "$PSScriptRoot/test-calc-host.mjs"
if ($LASTEXITCODE) { throw 'Calc host sample checks failed' }
Write-Output 'Verified Calc host counters, four attempts, trace isolation, partial-batch rejection and the failed-build guard'
