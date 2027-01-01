param(
    [switch]$Release,
    [string]$OutputDirectory = '',
    [string]$Bindgen = 'wasm-bindgen'
)
$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/workspace.ps1"
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $metadata = Get-SyntraWorkspaceMetadata
    if (-not $OutputDirectory) {
        $OutputDirectory = Get-SyntraWebDirectory $metadata.target_directory -Release:$Release
    }
    $OutputDirectory = [IO.Path]::GetFullPath($OutputDirectory)
    if ($OutputDirectory.Replace('\', '/') -match '(?i)^(D:/BuildCache|/mnt/d/BuildCache)(/|$)|(^|/)\.codex/build-targets(/|$)') {
        throw 'OutputDirectory must not use a prohibited legacy build/cache path.'
    }
    $lock = Get-Content -Raw Cargo.lock
    $version = [regex]::Match($lock, 'name = "wasm-bindgen"\r?\nversion = "([^"]+)"').Groups[1].Value
    $installedVersion = & $Bindgen --version
    if ($LASTEXITCODE -ne 0 -or ([string]$installedVersion).Trim() -ne "wasm-bindgen $version") {
        throw "Requires wasm-bindgen-cli $version on PATH or supplied with -Bindgen."
    }
    $arguments = @('build', '--locked', '-p', 'syntra-frontend', '--lib', '--target', 'wasm32-unknown-unknown')
    if ($Release) { $arguments += '--release' }
    & cargo @arguments
    if ($LASTEXITCODE -ne 0) { throw 'frontend compilation failed' }
    $profile = if ($Release) { 'release' } else { 'debug' }
    $wasm = Join-Path $metadata.target_directory "wasm32-unknown-unknown/$profile/syntra_frontend.wasm"
    $assets = Join-Path $OutputDirectory 'assets'
    New-Item -ItemType Directory -Force -Path $assets | Out-Null
    & $Bindgen $wasm --target web --out-dir $assets --out-name syntra_frontend
    if ($LASTEXITCODE -ne 0) { throw 'wasm-bindgen failed' }
    & cargo build --locked --release -p syntra-pdf-core --lib --target wasm32-unknown-unknown
    if ($LASTEXITCODE -ne 0) { throw 'PDF worker build failed' }
    & $Bindgen (Join-Path $metadata.target_directory 'wasm32-unknown-unknown/release/syntra_pdf_core.wasm') --target web --out-dir $assets
    if ($LASTEXITCODE -ne 0) { throw 'PDF worker binding generation failed' }
    $resolved = & cargo metadata --locked --format-version 1 --filter-platform wasm32-unknown-unknown
    if ($LASTEXITCODE -ne 0) { throw 'Could not locate the Sapid stylesheet from Cargo metadata.' }
    $sapid = ($resolved | ConvertFrom-Json).packages | Where-Object name -eq 'sapid'
    $sapidCss = Join-Path (Split-Path -Parent $sapid.manifest_path) 'styles/sapid.css'
    Copy-Item -LiteralPath $sapidCss -Destination (Join-Path $assets 'sapid.css')
    $npmExecutable = if ($IsWindows) {
        (Get-Command npm.cmd -CommandType Application -ErrorAction Stop).Source
    } else {
        (Get-Command npm -CommandType Application -ErrorAction Stop).Source
    }
    & $npmExecutable ci --prefix crates/frontend --ignore-scripts --no-audit --no-fund
    if ($LASTEXITCODE -ne 0) { throw 'PDF browser dependency installation failed' }
    & node crates/frontend/build-pdf-assets.mjs $assets
    if ($LASTEXITCODE -ne 0) { throw 'PDF browser asset packaging failed' }
    & node crates/frontend/build-web.mjs $assets
    if ($LASTEXITCODE -ne 0) { throw 'Web asset assembly failed' }
    Write-Host "Browser assets: $OutputDirectory"
}
finally { Pop-Location }
