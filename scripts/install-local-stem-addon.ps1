# Install verified stem release assets into an explicitly selected profile.
# Close mImageViewer before running. Never replaces an existing add-on tree.
param(
    [Parameter(Mandatory = $true)][ValidateSet('vocal', 'four')][string]$Kind,
    [string]$Source,
    [Parameter(Mandatory = $true)][string]$DataDir
)
$ErrorActionPreference = 'Stop'

function Assert-NoReparsePoint([string]$Path) {
    $candidate = [System.IO.Path]::GetFullPath($Path)
    while ($candidate) {
        if (Test-Path -LiteralPath $candidate) {
            $item = Get-Item -LiteralPath $candidate -Force
            if ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) {
                throw "Reparse point is not allowed: $candidate"
            }
        }
        $candidate = [System.IO.Path]::GetDirectoryName($candidate)
    }
}

$Kind = $Kind.ToLowerInvariant()
if (-not $Source) {
    $Source = Join-Path $PSScriptRoot "..\target\stem-$Kind-addon"
}
$sourcePath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Source)
$dataPath = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($DataDir)
$addonRoot = Join-Path $dataPath "addons\stem-$Kind"
Assert-NoReparsePoint $sourcePath
Assert-NoReparsePoint $addonRoot
if (Test-Path -LiteralPath $addonRoot) { throw "Add-on directory already exists: $addonRoot" }
$builder = Join-Path $PSScriptRoot '..\tools\stem_model\build_stem_addon.py'
$validatedJson = & python $builder --verify-assets $sourcePath
if ($LASTEXITCODE -ne 0) { throw 'Stem assets failed validation' }
$index = ($validatedJson -join "`n") | ConvertFrom-Json
if ($index.model_id -cne "stem-$Kind-v1") { throw "The assets do not match -Kind $Kind" }
$pack = Join-Path $addonRoot ("packs\" + [string]$index.model_id)
Assert-NoReparsePoint $pack
New-Item -ItemType Directory -Path $pack -Force | Out-Null
foreach ($file in $index.files) {
    $src = Join-Path $sourcePath $file.name
    Assert-NoReparsePoint $src
    $dst = Join-Path $pack $file.name
    Copy-Item -LiteralPath $src -Destination $dst
    if ((Get-Item -LiteralPath $dst).Length -ne [int64]$file.bytes) {
        throw "Size mismatch: $($file.name)"
    }
    if ((Get-FileHash -LiteralPath $dst -Algorithm SHA256).Hash -ne [string]$file.sha256) {
        throw "SHA-256 mismatch: $($file.name)"
    }
}
$utf8 = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText((Join-Path $pack "stem-$Kind-model-index.json"), ($validatedJson -join "`n") + "`n", $utf8)
[System.IO.File]::WriteAllText((Join-Path $pack 'INSTALL_OK'), "1`n", $utf8)
$pointer = @{ schema = 1; model_id = [string]$index.model_id } | ConvertTo-Json -Compress
[System.IO.File]::WriteAllText((Join-Path $addonRoot 'active.json'), $pointer, $utf8)
Write-Host "Installed stem $Kind add-on to $addonRoot"
