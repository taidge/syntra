#requires -Version 7.2
# Wrap one foreground test run. No request bodies, URLs, command lines or
# remote endpoints are written to the trace. Preserve the child's exit code.
param(
    [Parameter(Mandatory)][string]$TracePath,
    [Parameter(Mandatory)][scriptblock]$Run,
    [ValidateRange(100,10000)][int]$IntervalMs = 500
)
$ErrorActionPreference = 'Stop'
if (!$IsWindows) { throw 'Windows TCP counters are required' }
$target = (& cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory
if ($LASTEXITCODE -or !$target) { throw 'Cannot locate workspace binaries' }

# Parse the numeric values only. Headings vary with the OS display language.
$range = @(& netsh interface ipv4 show dynamicport tcp | ForEach-Object {
    if ($_ -match ':\s*(\d+)\s*$') { [int]$Matches[1] }
})
if ($LASTEXITCODE -or $range.Count -ne 2) { throw 'Cannot read IPv4 dynamic port range' }
$start, $count = $range
$end = $start + $count - 1
$excluded = @(& netsh interface ipv4 show excludedportrange protocol=tcp | ForEach-Object {
    if ($_ -match '^\s*(\d+)\s+(\d+)\s*\*?\s*$') {
        $first = [Math]::Max($start,[int]$Matches[1])
        $last = [Math]::Min($end,[int]$Matches[2])
        if ($first -le $last) { @{first=$first;last=$last} }
    }
})
if ($LASTEXITCODE) { throw 'Cannot read port exclusions' }
$file = [IO.File]::Open($ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($TracePath),
                       [IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::Read)
$stream = [IO.StreamWriter]::new($file)
$stream.AutoFlush = $true
$writer = [IO.TextWriter]::Synchronized($stream)
$stop = [Threading.ManualResetEventSlim]::new()
$ready = [Threading.ManualResetEventSlim]::new()
function Write-LoopbackEvent([hashtable]$row) {
    $row.utc = [datetime]::UtcNow.ToString('o')
    $writer.WriteLine(($row | ConvertTo-Json -Compress -Depth 5))
}
$status = $null
try {
    Write-LoopbackEvent @{event='start';first=$start;last=$end;excluded=$excluded;intervalMs=$IntervalMs}
    $job = Start-ThreadJob -ArgumentList $writer,$stop,$ready,$target,$start,$end,$excluded,$IntervalMs -ScriptBlock {
        param($writer,$stop,$ready,$target,$start,$end,$excluded,$delay)
        $ErrorActionPreference = 'Stop'
        $pool = [Collections.Generic.HashSet[int]]::new([int[]]($start..$end))
        foreach ($r in $excluded) { $pool.ExceptWith([int[]]($r.first..$r.last)) }
        do {
            $row = @{event='sample';utc=[datetime]::UtcNow.ToString('o');pool=$pool.Count}
            $used = [Collections.Generic.HashSet[int]]::new()
            $states = @{}
            $loop = @{}
            $processes = @{}
            foreach ($proc in Get-Process -Name 'syntra-server','upload_transport_regressions-*','api_tests-*' -ErrorAction SilentlyContinue) {
                if ($proc.Path -and $proc.Path.StartsWith($target+'\',[StringComparison]::OrdinalIgnoreCase)) {
                    $processes[[string]$proc.Id] = @{
                        name=$proc.ProcessName;created=$proc.StartTime.ToUniversalTime().ToString('o')
                        listeners=@();sockets=0
                    }
                }
            }
            # Only count linkers descended from this foreground run. Another
            # workspace building on the same machine is not evidence of overlap.
            $row.linkers = @(
                foreach ($link in Get-Process -Name 'link','rust-lld','lld-link' -ErrorAction SilentlyContinue) {
                    $seen = [datetime]::UtcNow
                    $ancestor = $link.Parent
                    while ($ancestor -and $ancestor.Id -ne $PID) { $ancestor = $ancestor.Parent }
                    if ($ancestor -and $link.StartTime -and !$link.HasExited) {
                        @{pid=$link.Id;created=$link.StartTime.ToUniversalTime().ToString('o');seen=$seen.ToString('o')}
                    }
                }
            )
            foreach ($conn in Get-NetTCPConnection) {
                # A dual-stack listener can also reserve an IPv4 port.
                if ($conn.LocalAddress.Contains(':') -and $conn.LocalAddress -ne '::') { continue }
                $state = [string]$conn.State
                $states[$state]++
                if ($conn.LocalAddress.StartsWith('127.')) { $loop[$state]++ }
                $port = [int]$conn.LocalPort
                if ($pool.Contains($port)) { $null = $used.Add($port) }
                $owner = $processes[[string]$conn.OwningProcess]
                if ($owner) {
                    $owner.sockets++
                    if ($state -eq 'Listen') { $owner.listeners += $port }
                }
            }
            $row.tableEnd = [datetime]::UtcNow.ToString('o')
            $row.states = $states
            $row.loopback = $loop
            $row.instances = $processes
            $row.observed = $used.Count
            $row.unobserved = $pool.Count - $used.Count
            # Probe once without connecting. This does not count free ports.
            $socket = $null
            try {
                $socket = [Net.Sockets.Socket]::new('InterNetwork','Stream','Tcp')
                $socket.Bind([Net.IPEndPoint]::new([Net.IPAddress]::Loopback,0))
                $row.bind = @{port=$socket.LocalEndPoint.Port;error=0}
            } catch [Net.Sockets.SocketException] {
                $row.bind = @{error=$_.Exception.NativeErrorCode}
            } finally {
                if ($socket) { $socket.Dispose() }
            }
            $row.probeEnd = [datetime]::UtcNow.ToString('o')
            $os = Get-CimInstance Win32_OperatingSystem -Property FreePhysicalMemory,FreeVirtualMemory
            $row.freePhysicalKiB = $os.FreePhysicalMemory
            $row.freeVirtualKiB = $os.FreeVirtualMemory
            $writer.WriteLine(($row | ConvertTo-Json -Depth 6 -Compress))
            $ready.Set()
        } until ($stop.Wait($delay))
    }
    while (!$ready.Wait(100)) {
        if ($job.State -in 'Completed','Stopped','Failed') { Receive-Job $job; throw 'No TCP sample' }
    }
    Write-LoopbackEvent @{event='run'}
    $status = 1
    & $Run 2>&1 | ForEach-Object {
        $line = [string]$_
        if ($line -match '^\s*Running (tests[\\/][\w.-]+\.rs) ') {
            Write-LoopbackEvent @{event='suite';target=$Matches[1]}
        } elseif ($line -match '^test ([\w:]+) \.\.\. FAILED$') {
            Write-LoopbackEvent @{event='failure';test=$Matches[1]}
        } elseif ($line -match 'reqwest::Error') {
            $phase = switch -Regex ($line) {
                'tcp bind local error' { 'bind'; break }
                'code: 10061\b' { 'refused'; break }
                'TimedOut|timed out' { 'timeout'; break }
                default { 'other' }
            }
            $code = if ($line -match 'code: (\d+)') { [int]$Matches[1] }
            $event = @{event='transport';phase=$phase;code=$code}
            if ($line -match 'request=(register|login|health) pid=(\d+) start_ms=(\d+) error_ms=(\d+) reqwest::Error') {
                $event.action = $Matches[1]
                $event.processId = [int]$Matches[2]
                $event.requestStart = [DateTimeOffset]::FromUnixTimeMilliseconds([long]$Matches[3]).UtcDateTime.ToString('o')
                $event.requestFailed = [DateTimeOffset]::FromUnixTimeMilliseconds([long]$Matches[4]).UtcDateTime.ToString('o')
            }
            Write-LoopbackEvent $event
        }
        $_
    }
    $status = $LASTEXITCODE
} finally {
    $stop.Set()
    try {
        if ($job) {
            $null = Wait-Job $job
            Receive-Job $job
        }
    } finally {
        # A terminating error in the foreground run still closes its trace.
        if ($null -ne $status) { Write-LoopbackEvent @{event='exit';code=$status} }
        $writer.Dispose()
        $ready.Dispose()
        $stop.Dispose()
        if ($job) { Remove-Job $job }
    }
}
exit $status
