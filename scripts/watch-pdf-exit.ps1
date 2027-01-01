#requires -Version 7.2
# Observe an isolated E2E server or Writer print test without changing browser flags.
# No document contents, command lines or unrelated process data are recorded.
param([Parameter(Mandatory)][string]$Instance,
      [switch]$Pagination, [switch]$PrintProbes, [switch]$Capacity,
      [ValidateRange(0,3600)][int]$WaitForLaunchSeconds = 0,
      [ValidateRange(50, 2000)][int]$IntervalMs = 200)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'Windows process counters are required.' }
if ([int]$Pagination.IsPresent + [int]$PrintProbes.IsPresent + [int]$Capacity.IsPresent -gt 1) { throw "Choose one print source" }
. "$PSScriptRoot/windows-process-io.ps1"
if ($Pagination -or $PrintProbes -or $Capacity) {
    # Print probes create the directory themselves. Start compiling the
    # sampler before the first browser is launched, even on a warm build.
    $directory = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Instance)
    if ($Capacity) {
        $suite, $testLog, $identityFile = 'pdf_capacity', "$directory.log", 'capacity.pid'
    } elseif ($PrintProbes) {
        $suite, $testLog, $identityFile = 'writer_print_probes', (Join-Path $directory 'syntra.log'), 'syntra/probe.pid'
    } else {
        $suite, $testLog, $identityFile = 'writer_pagination', (Join-Path $directory 'pagination.log'), 'pagination.pid'
    }
    $pidFile = Join-Path $directory $identityFile
    $limit = [Diagnostics.Stopwatch]::StartNew()
    do {
        if ([IO.File]::Exists($pidFile) -and ([IO.FileInfo]$pidFile).Length -gt 0) { break }
        if ($limit.Elapsed.TotalSeconds -ge $WaitForLaunchSeconds) { throw "Missing test identity at $pidFile" }
        Start-Sleep -Milliseconds 50
    } while ($true)
    $launch = @(Get-Content -LiteralPath $testLog | Where-Object { $_ -match "Running tests[\\/]$suite\.rs \(.+\.exe\)$" })
    if ($launch.Count -ne 1) { throw "Expected one $suite launch in $testLog" }
    $executable = $launch[0].Substring($launch[0].IndexOf('(') + 1).TrimEnd(')')
    $binary = (Resolve-Path -LiteralPath $executable).Path
    # Concurrent print tests can share a binary. Only observe the process
    # that wrote this output folder's PID, checking for PID reuse.
    $identity = Get-Item -LiteralPath $pidFile
    $processId = [int](Get-Content -LiteralPath $pidFile -Raw)
    $servers = @(Get-Process -Id $processId | Where-Object {
        $_.Path -eq $binary -and $_.StartTime.ToUniversalTime() -le $identity.LastWriteTimeUtc
    })
} else {
    $directory = (Resolve-Path -LiteralPath $Instance).Path
    $binary = Join-Path $directory 'syntra-server.exe'
    $servers = @(Get-Process -Name syntra-server | Where-Object Path -eq $binary)
}
if ($servers.Count -ne 1) { throw "Expected one running process at $binary" }
$server = $servers[0]
$null = $server.Handle
$log = [IO.StreamWriter]::new([IO.File]::Open(
    (Join-Path $directory 'pdf-process.jsonl'), 'CreateNew', 'Write', 'Read'))
$log.AutoFlush = $true
$active = @{}
$clock = [Diagnostics.Stopwatch]::StartNew()
function Write-PdfSample($sample) {
    $sample.at_ms = $clock.ElapsedMilliseconds
    $log.WriteLine(($sample | ConvertTo-Json -Compress -Depth 4))
}
try {
    Write-PdfSample @{ event='watch'; server=$server.Id; interval_ms=$IntervalMs; utc=[DateTime]::UtcNow.ToString('o') }
    # Check retained handles once more after the parent exits. Otherwise
    # the final print often misses its exit record between samples.
    do {
        $stopped = $server.HasExited
        $children = if (!$stopped) { Get-Process -Name chrome,chrome-headless-shell -ErrorAction SilentlyContinue }
        foreach ($proc in $children) {
            if ($active.ContainsKey($proc.Id) -or $proc.Parent.Id -ne $server.Id) { continue }
            try {
                $null = $proc.Handle
                if ($proc.StartTime -lt $server.StartTime) { continue }
                $active[$proc.Id] = $proc
                Write-PdfSample @{ event='start'; pid=$proc.Id; utc=$proc.StartTime.ToUniversalTime().ToString('o') }
            } catch { Write-PdfSample @{ event='missed'; pid=$proc.Id } }
        }
        foreach ($id in @($active.Keys)) {
            $proc = $active[$id]
            $proc.Refresh()
            # HasExited can see a termination code before Windows signals
            # the process object. Only read ExitTime after the handle signals.
            $age = [long]([DateTime]::UtcNow - $proc.StartTime.ToUniversalTime()).TotalMilliseconds
            if ($proc.WaitForExit(0)) {
                Write-PdfSample @{ event='exit'; pid=$id; code=$proc.ExitCode
                    observed_age_ms=[long]([DateTime]::UtcNow - $proc.StartTime.ToUniversalTime()).TotalMilliseconds
                    age_ms=[long]($proc.ExitTime - $proc.StartTime).TotalMilliseconds }
                $proc.Dispose()
                $active.Remove($id)
                continue
            }
            $row = @{ event='sample'; pid=$id; age_ms=$age }
            try {
                # Only treat the code as observed before signalling when both
                # zero-duration waits bracket the query with a negative result.
                [uint32]$code = 0
                if ([SyntraIo]::GetExitCodeProcess($proc.Handle, [ref]$code) -and !$proc.WaitForExit(0)) {
                    $row.status_code = $code
                }
                $io = [SyntraIo+Counts]::new()
                if ([SyntraIo]::GetProcessIoCounters($proc.Handle, [ref]$io)) {
                    $row.read_bytes = $io.ReadBytes
                    $row.write_bytes = $io.WriteBytes
                    $row.other_io = $io.Other
                }
                $row.cpu_ms = [long]$proc.TotalProcessorTime.TotalMilliseconds
                $row.priority = [string]$proc.PriorityClass
                $states = @{}
                # Never hold a thread between polls or infer a negative
                # result from a failed query.
                $row.detail = [Collections.Generic.List[object]]::new()
                foreach ($thread in $proc.Threads) {
                    $key = if ($thread.ThreadState -eq 'Wait') { 'Wait.' + $thread.WaitReason } else { [string]$thread.ThreadState }
                    $states[$key]++
                    $row.detail.Add([SyntraIo]::Inspect($id, $thread.Id, $key))
                }
                $row.threads = $states
            } catch { $row.partial = $true }
            Write-PdfSample $row
        }
        if (!$stopped) { Start-Sleep -Milliseconds $IntervalMs }
    } until ($stopped)
    Write-PdfSample @{ event='end'; pending=@($active.Keys) }
} finally {
    foreach ($proc in $active.Values) { $proc.Dispose() }
    $server.Dispose()
    $log.Dispose()
}
