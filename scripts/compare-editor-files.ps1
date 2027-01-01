param(
    [ValidateSet('Make', 'Compare', 'SelfTest', 'All')]
    [string]$Stage = 'Compare',
    [ValidateSet('Small', 'Large')]
    [string]$Set = 'Small',
    [string]$OutDir = 'G:\home\miv-check-1460\compare',
    # Comma-separated sample names; empty makes the whole set.
    [string]$Only = '',
    [switch]$AllowPhotoshop
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$setName = $Set.ToLowerInvariant()

function New-SourceImages([string]$Destination) {
    Add-Type -AssemblyName System.Drawing
    Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @'
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

public static class EditorComparisonSources {
    public static void Write(string path, bool transparent) {
        const int w = 601, h = 400;
        int[,] colors = { {255,0,0}, {0,255,0}, {0,0,255}, {0,255,255},
                          {255,0,255}, {255,255,0}, {240,128,32}, {32,32,32} };
        using (Bitmap bitmap = new Bitmap(w, h, PixelFormat.Format32bppArgb)) {
            BitmapData data = bitmap.LockBits(new Rectangle(0, 0, w, h),
                ImageLockMode.WriteOnly, PixelFormat.Format32bppArgb);
            try {
                byte[] row = new byte[w * 4];
                for (int y = 0; y < h; ++y) {
                    for (int x = 0; x < w; ++x) {
                        int v = x * 255 / (w - 1), r = 0, g = 0, b = 0, a = 255;
                        if (transparent) {
                            int band = (y / 32) % 8;
                            r = colors[band, 0]; g = colors[band, 1]; b = colors[band, 2];
                            a = x % 256;
                            if (y >= 256) {
                                double distance = Math.Sqrt((x - 300.0)*(x - 300.0) + (y - 327.0)*(y - 327.0));
                                a = (int)Math.Round(192 * Math.Max(0, Math.Min(1, (68 - distance) / 24)));
                                r = 45; g = 170; b = 230;
                            }
                        } else if (y < 120) {
                            int band = y / 30;
                            r = band == 0 || band == 3 ? v : 0;
                            g = band == 1 || band == 3 ? v : 0;
                            b = band == 2 || band == 3 ? v : 0;
                        } else if (y < 200) {
                            int band = x * 8 / w;
                            r = colors[band, 0]; g = colors[band, 1]; b = colors[band, 2];
                        } else if (y < 300) {
                            v = y < 250 ? ((x % 17 == 0 || y % 17 == 0) ? 255 : 0) : ((x + y) % 2) * 255;
                            r = g = b = v;
                        } else {
                            r = g = b = x * 33 / w;
                        }
                        int i = x * 4;
                        row[i] = (byte)b; row[i+1] = (byte)g; row[i+2] = (byte)r; row[i+3] = (byte)a;
                    }
                    Marshal.Copy(row, 0, IntPtr.Add(data.Scan0, y * data.Stride), row.Length);
                }
            } finally { bitmap.UnlockBits(data); }
            bitmap.Save(path, ImageFormat.Png);
        }
    }
}
'@
    [EditorComparisonSources]::Write((Join-Path $Destination 'base.png'), $false)
    [EditorComparisonSources]::Write((Join-Path $Destination 'alpha.png'), $true)
    foreach ($name in 'base.png', 'alpha.png') {
        Copy-Item -LiteralPath (Join-Path $Destination $name) -Destination (Join-Path $Destination "layer-$name") -Force
    }
}

function Get-PhotoshopProcesses {
    @(Get-Process -Name Photoshop -ErrorAction SilentlyContinue)
}

function Invoke-Make {
    if (-not $AllowPhotoshop) {
        Write-Host 'Make requires -AllowPhotoshop. Photoshop has not been started.'
        return 4
    }
    if (@(Get-PhotoshopProcesses).Count -ne 0) {
        Write-Host 'Close all Photoshop processes before Make.'
        return 3
    }
    $progId = 'Photoshop.Application.190'
    $clsidKey = Get-Item -LiteralPath "Registry::HKEY_CLASSES_ROOT\$progId\CLSID" -ErrorAction SilentlyContinue
    if ($null -eq $clsidKey) { Write-Host 'Photoshop 2025 ProgID not registered.'; return 4 }
    $clsid = $clsidKey.GetValue('')
    $serverKey = Get-Item -LiteralPath "Registry::HKEY_CLASSES_ROOT\CLSID\$clsid\LocalServer32" -ErrorAction SilentlyContinue
    if ($null -eq $serverKey) { Write-Host 'Photoshop 2025 LocalServer32 not registered.'; return 4 }
    $server = [Environment]::ExpandEnvironmentVariables([string]$serverKey.GetValue(''))
    if ($server -match '^\s*"([^"]+\.exe)"(?:\s+.*)?$' -or $server -match '^\s*(.+?\.exe)(?:\s+.*)?$') {
        $exe = [IO.Path]::GetFullPath($Matches[1])
    } else { Write-Host "Unexpected LocalServer32: $server"; return 4 }
    if (-not $exe.EndsWith('\Adobe Photoshop 2025\Photoshop.exe', [StringComparison]::OrdinalIgnoreCase) -or
        -not (Test-Path -LiteralPath $exe -PathType Leaf)) {
        Write-Host "LocalServer32 does not point to Photoshop 2025: $exe"
        return 4
    }
    $root = 'G:\home\miv-check-1460\'
    $full = [IO.Path]::GetFullPath($OutDir).TrimEnd('\')
    if (-not $full.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)) {
        Write-Host "Make output must be below $root"
        return 4
    }
    $destination = Join-Path $full $setName
    # Reject existing reparse points along the destination path.
    $ancestor = $destination
    while ($ancestor) {
        if (Test-Path -LiteralPath $ancestor) {
            if ((Get-Item -LiteralPath $ancestor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
                Write-Host "Reparse point in output path: $ancestor"
                return 4
            }
        }
        $parent = Split-Path -Parent $ancestor
        if ($parent -eq $ancestor) { break }
        $ancestor = $parent
    }
    if ($Set -eq 'Large') {
        $os = Get-CimInstance -ClassName Win32_OperatingSystem
        if ($os.FreePhysicalMemory -lt (16GB / 1KB) -or $os.FreeVirtualMemory -lt (60GB / 1KB)) {
            Write-Host 'Large requires 16 GiB free physical memory and 60 GiB free virtual memory.'
            return 5
        }
    }
    New-Item -ItemType Directory -Path $destination -Force | Out-Null
    New-SourceImages $destination
    $log = Join-Path $destination 'make-log.tsv'
    $results = Join-Path $destination 'make-result.tsv'
    "event`tseconds`tdetail" | Set-Content -LiteralPath $log -Encoding ASCII
    # The JSX owns the result file; remove stale results before starting.
    if (Test-Path -LiteralPath $results) { Remove-Item -LiteralPath $results }
    $before = @(Get-PhotoshopProcesses)
    if ($before.Count -ne 0) { Write-Host 'Photoshop started during preparation.'; return 3 }
    $app = $null
    $owned = $null
    $code = 0
    try {
        $timer = [Diagnostics.Stopwatch]::StartNew()
        $app = New-Object -ComObject Photoshop.Application.190
        $after = @(Get-PhotoshopProcesses | Where-Object { $_.Id -notin $before.Id })
        if ($after.Count -ne 1 -or $after[0].Path -ne $exe) {
            $observed = ($after | ForEach-Object { "PID=$($_.Id) $($_.Path)" }) -join '; '
            throw "Cannot identify the Photoshop 2025 process started by this run. Observed: $observed"
        }
        $owned = $after[0]
        $seconds = $timer.Elapsed.TotalSeconds.ToString('F3', [Globalization.CultureInfo]::InvariantCulture)
        "startup`t$seconds`tPID=$($owned.Id) $($owned.Path)" | Add-Content -LiteralPath $log -Encoding ASCII
        Write-Host "Started Photoshop PID $($owned.Id): $($owned.Path)"
        $jsx = Join-Path $PSScriptRoot 'compare-editor-files.jsx'
        # Photoshop rejects the argument array PowerShell passes over COM, so the
        # arguments travel inside the script text. The default mode never shows the debugger.
        $quote = { param($value) "'" + $value.Replace('\', '/').Replace("'", "\'") + "'" }
        $code_text = 'var compareArguments = [' + (& $quote $destination) + ', ' + (& $quote $setName) + ', ' + (& $quote $Only) +
            ']; $.evalFile(new File(' + (& $quote $jsx) + '));'
        $reply = $app.DoJavaScript($code_text)
        Write-Host $reply
        if ($reply -ne 'ok') { $code = 1 }
    } catch {
        Write-Host $_.Exception.Message
        $code = 1
    } finally {
        if ($null -ne $app) {
            try {
                if ($null -ne $owned -and -not $owned.HasExited) {
                    # A document may have been opened by someone else during startup.
                    if ($app.Documents.Count -eq 0) { [void]$app.Quit() }
                    else {
                        Write-Host "Photoshop PID $($owned.Id) has open documents; leaving it running."
                        $code = 1
                    }
                }
            } catch { Write-Host "Quit failed: $($_.Exception.Message)"; $code = 1 }
            finally { [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($app) }
        }
        if ($null -ne $owned -and -not $owned.WaitForExit(60000)) {
            Write-Host "Photoshop PID $($owned.Id) is still running after 60 seconds."
            $code = 1
        }
        if (Test-Path -LiteralPath $results) {
            Get-Content -LiteralPath $results -Encoding UTF8 | ForEach-Object {
                $fields = $_ -split "`t", 4
                if ($fields.Count -eq 4) {
                    $seconds = ([double]$fields[3] / 1000).ToString('F3', [Globalization.CultureInfo]::InvariantCulture)
                    "$($fields[0])`t$seconds`t$($fields[1]) $($fields[2])" | Add-Content -LiteralPath $log -Encoding UTF8
                }
            }
        }
    }
    return $code
}

Push-Location $repo
try {
    if ($Stage -eq 'Make' -or $Stage -eq 'All') {
        $code = Invoke-Make | Select-Object -Last 1
        if ($code -ne 0 -or $Stage -eq 'Make') { exit $code }
    }
    if ($Stage -eq 'SelfTest') {
        & cargo run --profile dev-runtime --features dev-tools --bin compare_editor_files -- selftest (Join-Path $OutDir 'selftest')
    } else {
        $destination = Join-Path $OutDir $setName
        & cargo run --profile dev-runtime --features dev-tools --bin compare_editor_files -- compare $destination --set $setName --report (Join-Path $destination 'report.md')
    }
    exit $LASTEXITCODE
} finally { Pop-Location }
