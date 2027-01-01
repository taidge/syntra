# Independent Windows reference for the 8x8 DrawingML pattern tests.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$bitmap = [Drawing.Bitmap]::new(32,32)
$canvas = [Drawing.Graphics]::FromImage($bitmap)
$measured = @{}
try {
    foreach ($name in [Enum]::GetNames([Drawing.Drawing2D.HatchStyle])) {
        if ($name -in 'Min','Max') { continue }
        $style = [Drawing.Drawing2D.HatchStyle]$name
        $brush = [Drawing.Drawing2D.HatchBrush]::new($style,[Drawing.Color]::Black,[Drawing.Color]::White)
        try { $canvas.FillRectangle($brush,0,0,32,32) }
        finally { $brush.Dispose() }
        $bits = ''
        for ($y=0; $y -lt 32; $y++) {
            for ($x=0; $x -lt 32; $x++) {
                $v = $bitmap.GetPixel($x,$y).R
                if ($v -ne $bitmap.GetPixel($x%8,$y%8).R) { throw "Unexpected tile period for $name" }
                if ($x -lt 8 -and $y -lt 8) { $bits += if ($v -lt 128) { '1' } else { '0' } }
            }
        }
        $measured[$name] = [Convert]::ToUInt64($bits,2).ToString('X16')
    }
} finally {
    $canvas.Dispose()
    $bitmap.Dispose()
}
$measured | ConvertTo-Json | python -B "$PSScriptRoot/../../crates/export/tests/background_cases.py" patterns --hatches
if ($LASTEXITCODE) { throw 'DrawingML hatch reference mismatch' }
