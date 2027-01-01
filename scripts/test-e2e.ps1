param([string]$Project = '', [string]$Grep = '', [switch]$SkipBuild, [switch]$Release, [ValidateRange(1, 100)][int]$RepeatEach = 1, [string]$PdfBrowser = '', [switch]$PdfStall, [switch]$PdfSaveTrace, [switch]$DatabaseTrace, [switch]$FirefoxCompilerTrace,
      [ValidateRange(1, 2)][int]$Workers = 1, [string]$ReportCopy = '', [Nullable[int]]$Seed = $null,
      [string]$PlaywrightDirectory = (Join-Path $PSScriptRoot "../e2e"))
$ErrorActionPreference = 'Stop'
if ($PdfSaveTrace -and ($PdfStall -or $null -ne $Seed)) {
    throw 'PDF save tracing requires one Playwright report with save or restore requests'
}
$PlaywrightDirectory = (Resolve-Path -LiteralPath $PlaywrightDirectory).Path
if ($ReportCopy) {
    $ReportCopy = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($ReportCopy)
    $batch = Split-Path -Leaf (Split-Path -Parent $ReportCopy)
    [System.IO.Directory]::CreateDirectory([System.IO.Path]::GetDirectoryName($ReportCopy)) | Out-Null
} else { $batch = 'e2e' }
$calcTiming = $batch -match '^calc-ui-[a-f0-9]{32}$'
if ($calcTiming -and ($DatabaseTrace -or $PdfSaveTrace)) {
    throw 'Calc timing requires summary-only request logging'
}
. "$PSScriptRoot/workspace.ps1"
Push-Location (Split-Path -Parent $PSScriptRoot)
$server = $null
$savedTestEnvironment = @{}
foreach ($name in @('API_URL', 'E2E_EXTERNAL_SERVER', 'SYNTRA_E2E_ARTIFACTS', 'SYNTRA_E2E_PROFILE', 'SYNTRA_BENCHMARK', 'SYNTRA_CALC_HOST', 'SYNTRA_E2E_PDF_STALL', 'SYNTRA_DATABASE_TRACE', 'SYNTRA_FIREFOX_COMPILER_TRACE')) {
    $savedTestEnvironment[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
try {
    if ($FirefoxCompilerTrace -and $Project -ne 'firefox-smoke') {
        throw 'FirefoxCompilerTrace requires -Project firefox-smoke'
    }
    $env:SYNTRA_FIREFOX_COMPILER_TRACE = if ($FirefoxCompilerTrace) { '1' } else { $null }
    $env:SYNTRA_E2E_PDF_STALL = $null
    if ($PdfStall) {
        if ($Project -or $Grep -or $PdfBrowser -or $RepeatEach -ne 1 -or $null -ne $Seed) {
            throw 'PdfStall runs an isolated deadline test with its own browser fixture'
        }
        $Project = 'api-tests'
        $Grep = 'PDF document deadline'
    }
    $metadata = Get-SyntraWorkspaceMetadata
    $extension = if ($IsWindows) { '.exe' } else { '' }
    $env:SYNTRA_E2E_PROFILE = if ($Release) { 'release' } else { 'debug' }
    $web = Get-SyntraWebDirectory $metadata.target_directory -Release:$Release
    if (-not $SkipBuild) {
        $messages = & cargo build --locked -p syntra-server --profile $(if ($Release) { 'release' } else { 'dev' }) --message-format=json-render-diagnostics
        if ($LASTEXITCODE -ne 0) { throw 'server compilation failed' }
        $artifact = $messages | ForEach-Object { $_ | ConvertFrom-Json } |
            Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'syntra-server' -and $_.executable } |
            Select-Object -Last 1
        if (-not $artifact) { throw 'Cargo did not report the server executable' }
        $binary = $artifact.executable
        & "$PSScriptRoot/build-frontend.ps1" -Release:$Release -OutputDirectory $web
    }
    else {
        $binary = Join-Path $metadata.target_directory "$env:SYNTRA_E2E_PROFILE/syntra-server$extension"
    }
    if (-not (Test-Path -LiteralPath $binary)) { throw "Missing server: $binary" }
    if ($Project -ne 'api-tests' -and -not (Test-Path -LiteralPath (Join-Path $web 'assets/syntra_frontend_bg.wasm'))) { throw 'Build browser assets before E2E' }
    $instance = Join-Path $metadata.target_directory ("e2e-instance-" + [guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory -Path $instance | Out-Null
    $instanceBinary = Join-Path $instance "syntra-server$extension"
    Copy-Item -LiteralPath $binary -Destination $instanceBinary
    $env:SYNTRA_BENCHMARK = if ($Project -ne 'api-tests') {
        $sources = @{}
        foreach ($file in (Get-Content -LiteralPath "$PSScriptRoot/calc-sources.json" -Raw | ConvertFrom-Json)) {
            $sources[$file] = (Get-FileHash -LiteralPath (Join-Path $PlaywrightDirectory $file) -Algorithm SHA256).Hash
        }
        @{
            calcSources = $sources
            batch = $batch
            server = (Get-FileHash -LiteralPath $instanceBinary -Algorithm SHA256).Hash
            bootstrap = (Get-FileHash -LiteralPath (Join-Path $web 'bootstrap.js') -Algorithm SHA256).Hash
            glue = (Get-FileHash -LiteralPath (Join-Path $web 'assets/syntra_frontend.js') -Algorithm SHA256).Hash
            wasm = (Get-FileHash -LiteralPath (Join-Path $web 'assets/syntra_frontend_bg.wasm') -Algorithm SHA256).Hash
            commit = $env:GITHUB_SHA
            runId = $env:GITHUB_RUN_ID
        } | ConvertTo-Json -Compress
    }
    Copy-Item -LiteralPath config -Destination $instance -Recurse
    @'
[rate_limit]
enabled = false
[ai]
enabled = false
[storage]
base_path = "data/files"
'@ | Set-Content -LiteralPath (Join-Path $instance 'config/development.toml') -Encoding utf8
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $listener.Start()
    $port = $listener.LocalEndpoint.Port
    $listener.Stop()
    $options = @{
        FilePath = $instanceBinary
        WorkingDirectory = $instance
        PassThru = $true
        RedirectStandardOutput = (Join-Path $instance 'server.stdout.log')
        RedirectStandardError = (Join-Path $instance 'server.stderr.log')
        Environment = @{
            SYNTRA_ENV = 'development'
            SYNTRA_SERVER_HOST = '127.0.0.1'
            SYNTRA_SERVER_PORT = [string]$port
            SYNTRA_STATIC_DIR = $web
            RUST_LOG = 'warn'
        }
    }
    # Keep compiler and temp settings inherited, but isolate application
    # configuration so a caller's production DB/provider cannot enter tests.
    foreach ($item in Get-ChildItem Env: | Where-Object { $_.Name -like 'SYNTRA_*' -or $_.Name -like ('CON' + 'TRIX_*') }) {
        if (-not $options.Environment.ContainsKey($item.Name)) { $options.Environment[$item.Name] = $null }
    }
    if ($PdfStall) {
        $PdfBrowser = Join-Path $instance "pdf-stall$extension"
        & rustc --edition 2024 "$PSScriptRoot/pdf-stall.rs" -o $PdfBrowser
        if ($LASTEXITCODE) { throw 'Could not build PDF deadline fixture' }
        $env:SYNTRA_E2E_PDF_STALL = $instance
    }
    if ($PdfBrowser) {
        $options.Environment.RUST_LOG = "warn,syntra_server::services::pdf_renderer=debug"
        $options.Environment.SYNTRA_PDF_BROWSER = (Get-Command $PdfBrowser -CommandType Application -ErrorAction Stop | Select-Object -First 1).Source
    }
    if ($PdfSaveTrace) {
        $options.Environment.RUST_LOG += ',syntra_server::handlers::pdf=debug'
    }
    $env:SYNTRA_DATABASE_TRACE = if ($DatabaseTrace) { '1' } else { $null }
    if ($DatabaseTrace -or $PdfSaveTrace -or $calcTiming) {
        $requests = 'syntra_server::middleware::request_observability'
        $options.Environment.RUST_LOG += ",$requests=trace"
        # Per-write records are emitted before the completion timestamp and delay the response.
        if (!$DatabaseTrace) { $options.Environment.RUST_LOG += ",${requests}::write_trace=off" }
    }
    $options.Environment.SYNTRA_DATABASE_URL = 'sqlite://data/syntra.db'
    if ($IsWindows) { $options.WindowStyle = 'Hidden' }
    $server = Start-Process @options
    $env:API_URL = "http://127.0.0.1:$port"
    $env:E2E_EXTERNAL_SERVER = '1'
    $env:SYNTRA_E2E_ARTIFACTS = Join-Path $instance 'playwright'
    $ready = $false
    for ($attempt = 0; $attempt -lt 60; $attempt++) {
        if ($server.HasExited) { throw "E2E server exited. Inspect $instance/server.stderr.log" }
        try {
            $response = Invoke-WebRequest "$env:API_URL/api/v1/ready" -TimeoutSec 1 -SkipHttpErrorCheck
            if ([int]$response.StatusCode -eq 200) { $ready = $true; break }
        }
        catch {}
        Start-Sleep -Milliseconds 500
    }
    if (-not $ready) { throw "E2E server was not ready. Inspect $instance" }
    $playwrightCli = Join-Path $PlaywrightDirectory 'node_modules/@playwright/test/cli.js'
    if (-not (Test-Path -LiteralPath $playwrightCli)) { throw 'Install E2E dependencies with npm ci in e2e/ first' }
    $env:SYNTRA_CALC_HOST = if ($calcTiming) {
        $before = Get-SyntraCompilerTimes
        $samples = & node "$PSScriptRoot/calc-host.mjs"
        if ($LASTEXITCODE) { throw 'Could not sample Calc host before Playwright' }
        @{
            instance = Split-Path -Leaf $instance
            before = $before
            after = Get-SyntraCompilerTimes
            samples = ($samples | ConvertFrom-Json)
        } | ConvertTo-Json -Compress -Depth 4
    }
    $arguments = @($playwrightCli, 'test')
    if ($Project) { $arguments += @('--project', $Project) }
    if ($RepeatEach -gt 1) {
        if ($null -ne $Seed) { throw 'RepeatEach requires an unseeded run' }
        $arguments += "--repeat-each=$RepeatEach"
    }
    if ($null -eq $Seed -and ($RepeatEach -gt 1 -or $PSBoundParameters.ContainsKey('Workers'))) {
        $arguments += "--workers=$Workers"
    }
    if ($Grep) { $arguments += @('--grep', $Grep) }
    Write-Host "Isolated E2E instance: $instance"
    Write-Host "API: $env:API_URL"
    Push-Location -LiteralPath $PlaywrightDirectory
    try {
        if ($null -eq $Seed) {
            & node @arguments
            $testExitCode = $LASTEXITCODE
            # A failed cold start may be the only run with a useful trace.
            # Preserve the original exit code if Playwright never wrote JSON.
            $firstRun = Join-Path $env:SYNTRA_E2E_ARTIFACTS 'first-run.json'
            if ($ReportCopy -and ($testExitCode -eq 0 -or (Test-Path -LiteralPath $firstRun -PathType Leaf))) {
                Copy-Item -LiteralPath $firstRun -Destination $ReportCopy
                if ($calcTiming -and $testExitCode -eq 0) {
                    $compilers = Get-SyntraCompilerTimes
                    $endSample = & node "$PSScriptRoot/calc-host.mjs" --once
                    if ($LASTEXITCODE) { throw 'Could not sample Calc host after Playwright' }
                    @{
                        instance = Split-Path -Leaf $instance
                        sample = ($endSample | ConvertFrom-Json)
                        compilers = $compilers
                    } | ConvertTo-Json -Compress -Depth 4 |
                        Set-Content -LiteralPath ([IO.Path]::ChangeExtension($ReportCopy, 'host.json')) -Encoding utf8NoBOM
                }
            }
            if ($PdfSaveTrace -and $testExitCode -eq 0) {
                $timing = & python -B "$PSScriptRoot/inspect-pdf-save.py" "$instance/server.stdout.log" --report $firstRun
                if ($LASTEXITCODE) { throw "PDF save evidence failed verification in $instance" }
                $timing | Set-Content -LiteralPath "$instance/pdf-save.json" -Encoding utf8NoBOM
            }
        } else {
            # --test-list filters tests but does not control scheduling. Run one
            # selection at a time against the same isolated server and database.
            $listing = & node @arguments --list --reporter=list
            if ($LASTEXITCODE) { throw 'Playwright discovery failed' }
            $lines = @($listing | ForEach-Object { ($_ -replace '\x1b\[[0-9;]*m','').Trim() })
            $cases = @($lines | Where-Object { $_ -match '^\[[^\]]+\] ' })
            if ($lines[-1] -notmatch '^Total: (\d+) tests? ' -or [int]$Matches[1] -ne $cases.Count -or !$cases.Count) {
                throw 'Incomplete Playwright test list'
            }
            $random = [System.Random]::new($Seed)
            for ($i = $cases.Count - 1; $i -gt 0; --$i) {
                $j = $random.Next($i + 1)
                $cases[$i], $cases[$j] = $cases[$j], $cases[$i]
            }
            $root = $env:SYNTRA_E2E_ARTIFACTS
            New-Item -ItemType Directory -Path $root -Force | Out-Null
            $plan = Join-Path $root "order-$Seed.txt"
            $cases | Set-Content -LiteralPath $plan -Encoding utf8NoBOM
            Write-Host "Seed $Seed, order saved to $plan"
            $testExitCode = 0
            for ($i = 0; $i -lt $cases.Count; ++$i) {
                $env:SYNTRA_E2E_ARTIFACTS = Join-Path $root ('case-{0:D4}' -f ($i+1))
                $selection = Join-Path $root 'selection.txt'
                $cases[$i] | Set-Content -LiteralPath $selection -Encoding utf8NoBOM
                & node @arguments --test-list $selection --workers=1
                if ($LASTEXITCODE) { $testExitCode = 1 }
            }
        }
    }
    finally { Pop-Location }
}
finally {
    # Only stop the process object created by this invocation; never search for
    # or kill another user's server on a fixed port.
    if ($server -and -not $server.HasExited) { Stop-Process -InputObject $server -Force }
    foreach ($name in $savedTestEnvironment.Keys) {
        [Environment]::SetEnvironmentVariable($name, $savedTestEnvironment[$name], 'Process')
    }
    Pop-Location
}
exit $testExitCode
