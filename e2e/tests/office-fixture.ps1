# Check the registered executable before COM activation. A Microsoft ProgID
# alone is insufficient, especially on desktops where WPS owns the 32-bit view.
function Get-OfficeServer([string]$name) {
    $views = if ([Environment]::Is64BitProcess) { 'Registry64','Registry32' } else { 'Registry32','Registry64' }
    foreach ($view in $views) {
        $root = [Microsoft.Win32.RegistryKey]::OpenBaseKey('ClassesRoot', $view)
        $class = $server = $null
        try {
            $class = $root.OpenSubKey("$name.Application\CLSID")
            if (!$class) { continue }
            $server = $root.OpenSubKey("CLSID\$($class.GetValue(''))\LocalServer32")
            if (!$server) { continue }
            $command = [Environment]::ExpandEnvironmentVariables([string]$server.GetValue(''))
            if ($command -notmatch '^\s*"?([^"]+?\.exe)"?(?:\s|$)') { throw "Invalid $name COM server" }
            $exe = Get-Item -LiteralPath $Matches[1] -ErrorAction Stop
            $expected = @{PowerPoint='POWERPNT'; Word='WINWORD'; Excel='EXCEL'}[$name]
            $alternative = @{PowerPoint='wpp'; Word='wps'; Excel='et'}[$name]
            $provider = if ($exe.BaseName -eq $expected) { 'Microsoft Office' }
                        elseif ($exe.BaseName -eq $alternative) { 'WPS' }
                        else { 'Unknown' }
            return [ordered]@{provider=$provider; view=$view; executable=$exe.Name; version=$exe.VersionInfo.FileVersion}
        } finally {
            if ($server) { $server.Dispose() }
            if ($class) { $class.Dispose() }
            $root.Dispose()
        }
    }
    throw "No COM server registered for $name"
}

function New-OfficeApplication([string]$name) {
    return ,(New-Object -ComObject "$name.Application")
}

function Test-OfficeFixture([string]$name, [string]$file, [scriptblock]$check, [switch]$EditChart,
                            [ValidateSet('Auto','AutoBom','General','Text')][string]$CsvMode) {
    if ($file -notlike $FixturePattern) { return }
    $wps = $WpsPivots -or $WpsPatterns
    if ($WpsPivots -and $file -notin 'report-pivots.xlsx','report-pivots-edited.xlsx') { return }
    if ($WpsPatterns -and $file -notin 'patterns.pptx','patterns-edited.pptx') { return }
    $app = $doc = $null
    $owned = $false
    $source = Join-Path $Folder $file
    $path = Join-Path $Folder ("test-" + [guid]::NewGuid().ToString() + "-" + $file)
    $record = [ordered]@{
        application = $name
        expectedProvider = if ($wps) { 'WPS' } else { 'Microsoft Office' }
        file = $file
        os = [Environment]::OSVersion.VersionString
        started = [DateTime]::UtcNow.ToString("o")
        stage = 'input'
        result = 'failed'
    }
    try {
        $record.source_sha256 = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($producers -and $producers.$file) {
            $record.test = $producers.$file.test
            if ($record.source_sha256 -ne $producers.$file.sha256) { throw "Stale Rust output for $file" }
        }
        if ($CsvMode) {
            if ($file -ne 'fields.csv' -or $name -ne 'Excel') { throw 'Expected the Excel CSV fixture' }
            $record.mode = $CsvMode
            if ($CsvMode -in 'Text','General') { $path = [IO.Path]::ChangeExtension($path, 'txt') }
        }
        $record.stage = 'registration'
        $record.server = Get-OfficeServer $name
        if ($record.server.provider -ne $record.expectedProvider) {
            throw "$name requires $($record.expectedProvider), found $($record.server.provider)"
        }
        if ($EditChart) {
            $record.chartServer = Get-OfficeServer Excel
            if ($record.chartServer.provider -ne 'Microsoft Office') { throw 'Chart editing requires Microsoft Excel.' }
        }
        $record.stage = 'isolation'
        $processName = [IO.Path]::GetFileNameWithoutExtension($record.server.executable)
        if (Get-Process -Name $processName -ErrorAction SilentlyContinue) { throw "$name already running. Use an isolated test desktop." }
        if ($EditChart -and (Get-Process -Name EXCEL -ErrorAction SilentlyContinue)) {
            throw "Chart editing needs an isolated desktop with Excel closed."
        }
        $record.stage = 'copy'
        if ($CsvMode) { New-CsvInput $source $path $CsvMode }
        else { Copy-Item -LiteralPath $source -Destination $path }
        $record.input_sha256 = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($CsvMode -ne 'AutoBom' -and $record.input_sha256 -ne $record.source_sha256) { throw "Input changed before opening $file" }

        $record.stage = 'activation'
        $app = New-OfficeApplication $name
        $collection = @{ PowerPoint = "Presentations"; Word = "Documents"; Excel = "Workbooks" }[$name]
        if ($app.$collection.Count -ne 0) { throw "$name already has open documents." }
        $record.version = [string]$app.Version
        $record.provider = if ($app.Path -match 'Kingsoft|WPS') { 'WPS' } elseif ($app.Path -match 'Microsoft Office') { 'Microsoft Office' } else { 'Unknown' }
        if ($record.provider -ne $record.expectedProvider) { throw "$name provider changed during activation" }
        $owned = $true
        $app.AutomationSecurity = 3
        Write-Output "Opening $file via $($record.provider) $($record.version)"
        $record.stage = 'open'
        switch ($name) {
            "PowerPoint" {
                $app.DisplayAlerts = 1
                if ($EditChart) {
                    $doc = $app.Presentations.Open($path, 0, 0, -1)
                } else {
                    $doc = $app.Presentations.Open($path, -1, 0, 0)
                }
            }
            "Excel" {
                $app.DisplayAlerts = $false
                if ($CsvMode) { $doc = Open-CsvInput $app.Workbooks $path $CsvMode }
                else { $doc = $app.Workbooks.Open($path, 0, $true) }
            }
            "Word" {
                $app.DisplayAlerts = 0
                $doc = $app.Documents.Open($path, $false, $true, $false)
            }
        }
        $record.stage = 'verify'
        & $check $doc
        $record.stage = 'cleanup'
    } catch {
        $record.error = $_.Exception.Message
        $record.failure = @{
            script = [IO.Path]::GetFileName($_.InvocationInfo.ScriptName)
            line = $_.InvocationInfo.ScriptLineNumber
            errorId = $_.FullyQualifiedErrorId
        }
        if ($record.stage -in 'registration','isolation') { $record.result = 'blocked' }
        throw
    } finally {
        # A cleanup exception must not erase the first failure or turn a
        # partially closed run into a successful observation.
        $cleanup = @()
        if ($doc) {
            try {
                if ($name -eq "PowerPoint") { $doc.Close() } else { $doc.Close(0) }
            } catch { $cleanup += $_.Exception.Message }
        }
        if ($owned -and !$wps) {
            try { if ($app.$collection.Count -eq 0) { $app.Quit() } }
            catch { $cleanup += $_.Exception.Message }
        }
        foreach ($object in $doc,$app) {
            if ($object -and [Runtime.InteropServices.Marshal]::IsComObject($object)) {
                try { [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($object) }
                catch { $cleanup += $_.Exception.Message }
            }
        }
        if ($app) {
            [GC]::Collect()
            [GC]::WaitForPendingFinalizers()
        }
        try { if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path } }
        catch { $cleanup += $_.Exception.Message }
        if ($cleanup) { $record.cleanupErrors = $cleanup }
        if (!$record.error -and !$cleanup) {
            $record.result = 'passed'
            $record.stage = 'complete'
            $script:tested++
        }
        $record.finished = [DateTime]::UtcNow.ToString('o')
        $record | ConvertTo-Json -Compress -Depth 8 | Add-Content -LiteralPath $nativeReport -Encoding UTF8
        if (!$record.error -and $cleanup) { throw ($cleanup -join ', ') }
    }
}
