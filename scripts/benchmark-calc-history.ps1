# Run separate processes because peak working set cannot be reset between samples.
[CmdletBinding()]
param(
    [ValidateRange(1, 20)]
    [int]$Samples = 3,
    [switch]$Release
)

$ErrorActionPreference = "Stop"
$previousDepth = $env:SYNTRA_HISTORY_DEPTH
$previousCase = $env:SYNTRA_STRUCTURE_CASE
Push-Location (Join-Path $PSScriptRoot "..")
try {
    $metadata = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed" }
    $output = Join-Path $metadata.target_directory "calc-history.json"
    $arguments = @("test", "--locked", "-p", "syntra-frontend", "--features", "ssr", "--lib", "--quiet")
    if ($Release) { $arguments += "--release" }
    $arguments += @("calc_history_profile", "--", "--ignored", "--nocapture", "--test-threads=1")
    $env:SYNTRA_STRUCTURE_CASE = $null
    $results = foreach ($sample in 1..$Samples) {
        foreach ($depth in 0, 20, 100) {
            $env:SYNTRA_HISTORY_DEPTH = "$depth"
            $lines = cargo @arguments
            if ($LASTEXITCODE -ne 0) { throw "Calc history run failed at depth $depth. $lines" }
            $row = $lines | Where-Object { $_ -match '^\{' } | ConvertFrom-Json
            if (($null -eq $row) -or ($row.depth -ne $depth)) { throw "Missing sample at depth $depth" }
            $row | Add-Member -NotePropertyName sample -NotePropertyValue $sample -PassThru
        }
    }
    $isolated = foreach ($sample in 1..$Samples) {
        foreach ($case in "first_move", "moves", "sparse", "media_delete", "media_reject", "media_evict", "layout", "validations") {
            $env:SYNTRA_STRUCTURE_CASE = $case
            $lines = cargo @arguments
            if ($LASTEXITCODE -ne 0) { throw "Calc structure run failed for $case. $lines" }
            $row = $lines | Where-Object { $_ -match '^\{' } | ConvertFrom-Json
            if ($row.scenario -ne $case) { throw "Missing scenario $case" }
            $row | Add-Member -NotePropertyName sample -NotePropertyValue $sample -PassThru
        }
    }
    [ordered]@{
        profile = if ($Release) { "release" } else { "test" }
        results = $results
        isolated = $isolated
    } | ConvertTo-Json -Depth 4 | Set-Content -Encoding utf8 -LiteralPath $output
    $results | Format-Table
    $isolated | Format-Table
    Write-Output $output
}
finally {
    $env:SYNTRA_HISTORY_DEPTH = $previousDepth
    $env:SYNTRA_STRUCTURE_CASE = $previousCase
    Pop-Location
}
