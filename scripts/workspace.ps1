# Shared read-only discovery. Never redirect Cargo or temporary directories.
function Get-SyntraCompilerTimes {
    $times = @{}
    foreach ($process in Get-Process -Name rustc,clippy-driver -ErrorAction SilentlyContinue) {
        # A PID can be reused between samples.
        $start = $process.StartTime
        $cpu = $process.CPU
        if ($null -ne $start -and $null -ne $cpu) {
            $times["$($process.Id)@$($start.ToUniversalTime().Ticks)"] = $cpu
        }
    }
    return $times
}

function Get-SyntraWebDirectory {
    param([string]$TargetDirectory, [switch]$Release)
    Join-Path $TargetDirectory $(if ($Release) { 'syntra-web-release' } else { 'syntra-web' })
}

function Get-SyntraWorkspaceMetadata {
    foreach ($path in @($env:CARGO_HOME, $env:CARGO_TARGET_DIR, $env:TEMP, $env:TMP, $env:TMPDIR)) {
        if ($path -and ($path.Replace('\', '/') -match '(?i)^(D:/BuildCache|/mnt/d/BuildCache)(/|$)|(^|/)\.codex/build-targets(/|$)')) {
            throw 'A prohibited legacy build/cache path is configured. Remove that setting before building.'
        }
    }
    $metadataText = & cargo metadata --no-deps --format-version 1
    if ($LASTEXITCODE -ne 0) { throw 'cargo metadata failed' }
    $metadata = $metadataText | ConvertFrom-Json
    if ($metadata.target_directory.Replace('\', '/') -match '(?i)^(D:/BuildCache|/mnt/d/BuildCache)(/|$)|(^|/)\.codex/build-targets(/|$)') {
        throw 'Cargo metadata reports a prohibited legacy build/cache path. Remove that configuration before building.'
    }
    return $metadata
}
