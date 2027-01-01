#requires -Version 7.2
param([Parameter(Mandatory)][string]$TestBinary,
      [switch]$TraceThreads, [ValidateRange(10,1000)][int]$IntervalMs = 50)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/workspace.ps1"
$target = (Get-SyntraWorkspaceMetadata).target_directory
$binary = (Resolve-Path -LiteralPath $TestBinary).Path
$hash = (Get-FileHash -LiteralPath $binary).Hash

if ($TraceThreads) {
    if (!$IsWindows) { throw 'Thread tracing requires Windows.' }
    . "$PSScriptRoot/windows-process-io.ps1"
}

function Get-CheckoutIo([Diagnostics.Process]$Child) {
    $io = [SyntraIo+Counts]::new()
    if ([SyntraIo]::GetProcessIoCounters($Child.Handle, [ref]$io)) {
        return $io
    }
}

function Get-CheckoutSample([Diagnostics.Process]$Child) {
    $row = [ordered]@{ before_us = [long](([DateTime]::UtcNow - [DateTime]::UnixEpoch).Ticks / 10) }
    try {
        $Child.Refresh()
        $row.io_before = Get-CheckoutIo $Child
        $row.threads = @(
            foreach ($thread in $Child.Threads) {
                $key = if ($thread.ThreadState -eq 'Wait') { 'Wait.' + $thread.WaitReason } else { [string]$thread.ThreadState }
                [SyntraIo]::Inspect($Child.Id, $thread.Id, $key)
            }
        )
        $row.io_after = Get-CheckoutIo $Child
    } catch { $row.partial = $true }
    $row.after_us = [long](([DateTime]::UtcNow - [DateTime]::UnixEpoch).Ticks / 10)
    return $row
}

$records = [System.Collections.Generic.List[object]]::new()
$trace = [System.Collections.Generic.List[object]]::new()
$start = [Diagnostics.ProcessStartInfo]::new($binary)
$start.UseShellExecute = $false
$start.RedirectStandardOutput = $true
$start.CreateNoWindow = $true
$start.WindowStyle = 'Hidden'
foreach ($argument in 'database::tests::profile_cold_sqlite_checkout','--ignored','--exact','--nocapture') {
    $start.ArgumentList.Add($argument)
}

# The three-second deliberate lock at the end must not count as a build overlap.
$before = Get-SyntraCompilerTimes
$time = [DateTime]::UtcNow
$child = [Diagnostics.Process]::Start($start)
try {
    $processId = $child.Id
    while ($true) {
        $line = $child.StandardOutput.ReadLineAsync()
        if ($TraceThreads) {
            while (!$line.Wait($IntervalMs)) {
                $trace.Add((Get-CheckoutSample $child))
            }
        }
        $text = $line.GetAwaiter().GetResult()
        if ($null -eq $text) { break }
        if ($text -match '^sqlite_checkout (.+)$') {
            $records.Add(($Matches[1] | ConvertFrom-Json))
            if ($records.Count -eq 40) { $after = Get-SyntraCompilerTimes }
        } else {
            Write-Host $text
        }
    }
    $child.WaitForExit()
    $status = $child.ExitCode
} finally {
    $child.Dispose()
}
if ($records.Count -ne 41) { throw "Incomplete timing run ($($records.Count) samples)" }
$overlap = @($before.Keys | Where-Object { $after.ContainsKey($_) -and $after[$_] -gt $before[$_] })
$load = if ($overlap.Count) { 'building' } elseif ($before.Count + $after.Count) { 'unknown' } else { 'idle' }
$report = Join-Path $target ("sqlite-$load-" + [guid]::NewGuid().ToString("N") + '.json')
[ordered]@{
    started_utc = $time.ToString("o")
    binary_sha256 = $hash
    compiler_load = $load
    cpu_before = $before
    cpu_after = $after
    exit_code = $status
    pid = $processId
    trace_interval_ms = if ($TraceThreads) { $IntervalMs } else { $null }
    trace = $trace
    samples = $records
} | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $report -Encoding utf8
Write-Host "SQLite checkout timings in $report"
if ($TraceThreads) {
    & python -B (Join-Path $PSScriptRoot 'inspect-sqlite-checkout.py') $report
    if ($LASTEXITCODE) { throw 'Could not correlate SQLite worker samples' }
}
if ($status -ne 0) { throw "SQLite checkout profiling failed ($status)" }
if ($load -eq 'unknown') { throw 'Compiler activity changed during measurement. Repeat for a comparable sample.' }
foreach ($limit in 3, 15) {
    $values = @($records | Where-Object { !$_.exclusive_lock -and $_.deadline_s -eq $limit } |
        Sort-Object elapsed_us)
    Write-Host "$limit s deadline, p95 $($values[18].elapsed_us) us, max $($values[19].elapsed_us) us"
}
