# Upload the promo videos shown on the mikage.to product page to Cloudflare R2 and verify them.
#
# Videos are served from https://dl.mikage.jp/mimageviewer/promo/<name>.mp4 so the
# site's AWS host does not pay for video transfer. Objects are never overwritten:
# a remade video gets a new file name (for example 26_fusen_board-2.mp4) and the
# page is updated to point at it. An object that already exists with the same
# bytes is skipped; one with different bytes stops the script.
#
# After uploading, every public URL is checked: 200, no redirect, video/mp4,
# same size, and the SHA-256 of the served bytes.
#
# Prerequisite: AWS CLI profile "r2-mikage" (see docs/release-checklist.md, Phase 5 step 19).
#
# Usage:
#   .\scripts\upload-promo-videos.ps1                      # upload new files in the default folder, verify all
#   .\scripts\upload-promo-videos.ps1 -Dir G:\path\to\web
#   .\scripts\upload-promo-videos.ps1 -VerifyOnly          # only check the public URLs

[CmdletBinding()]
param(
    [string] $Dir = 'G:\home\mimageviewer-promo\video\web',
    [switch] $VerifyOnly
)

$ErrorActionPreference = 'Stop'
$profileName = 'r2-mikage'
$bucket = 'mikage-dl'
$prefix = 'mimageviewer/promo'
$cacheControl = 'public, max-age=31536000, immutable'

function Invoke-Native {
    param([scriptblock] $Block)
    $saved = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try { & $Block } finally { $ErrorActionPreference = $saved }
}

function Get-ServedHash([string] $url) {
    $tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("promo-upload-" + [guid]::NewGuid().ToString('N') + '.mp4')
    try {
        Invoke-Native { & curl.exe -sf -o $tmp $url }
        if ($LASTEXITCODE -ne 0) { return $null }
        return (Get-FileHash -LiteralPath $tmp -Algorithm SHA256).Hash.ToLowerInvariant()
    }
    finally {
        if (Test-Path -LiteralPath $tmp) { Remove-Item -LiteralPath $tmp -Force }
    }
}

if (-not (Test-Path -LiteralPath $Dir -PathType Container)) { throw "[promo-upload] folder not found: $Dir" }
$files = @(Get-ChildItem -LiteralPath $Dir -Filter '*.mp4' -File | Sort-Object Name)
if ($files.Count -eq 0) { throw "[promo-upload] no .mp4 files in $Dir" }
foreach ($f in $files) {
    if ($f.Name -notmatch '^[0-9]{2}_[a-z0-9_]+(-[0-9]+)?\.mp4$') {
        throw "[promo-upload] unexpected file name (use NN_name.mp4 or NN_name-2.mp4): $($f.Name)"
    }
}

$failed = 0
foreach ($f in $files) {
    $key = "$prefix/$($f.Name)"
    $url = "https://dl.mikage.jp/$key"
    $localHash = (Get-FileHash -LiteralPath $f.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
    Write-Host "[promo-upload] $($f.Name) ($($f.Length) bytes)"

    if (-not $VerifyOnly) {
        Invoke-Native { & aws s3api head-object --profile $profileName --bucket $bucket --key $key 2>$null | Out-Null }
        if ($LASTEXITCODE -eq 0) {
            $served = Get-ServedHash $url
            if ($served -ne $localHash) {
                throw "[promo-upload] $key already exists with different bytes. Give the remade video a new name (for example -2) instead of overwriting."
            }
            Write-Host '  already uploaded (same bytes), skipped'
        }
        else {
            Invoke-Native { & aws s3 cp $f.FullName "s3://$bucket/$key" --profile $profileName --content-type video/mp4 --cache-control $cacheControl --only-show-errors }
            if ($LASTEXITCODE -ne 0) { throw "[promo-upload] upload failed for $key (exit $LASTEXITCODE)" }
            Write-Host '  uploaded'
        }
    }

    $headLines = Invoke-Native { & curl.exe -sI $url }
    $status = ($headLines | Select-Object -First 1)
    if ($status) { $status = $status.Trim() }
    $location = $headLines | Where-Object { $_ -match '^(?i)location:' }
    $typeLine = $headLines | Where-Object { $_ -match '^(?i)content-type:' } | Select-Object -First 1
    $lengthLine = $headLines | Where-Object { $_ -match '^(?i)content-length:' } | Select-Object -First 1
    $remoteLength = if ($lengthLine) { [int64](($lengthLine -split ':', 2)[1].Trim()) } else { -1 }
    $problems = @()
    if ($status -notmatch '^HTTP/\S+ 200') { $problems += "status $status" }
    if ($location) { $problems += 'redirect' }
    if (-not $typeLine -or $typeLine -notmatch 'video/mp4') { $problems += "content-type '$typeLine'" }
    if ($remoteLength -ne $f.Length) { $problems += "size $remoteLength" }
    if ($problems.Count -eq 0) {
        $served = Get-ServedHash $url
        if ($served -ne $localHash) { $problems += 'sha256 mismatch' }
    }
    if ($problems.Count -gt 0) {
        Write-Host "  NG: $($problems -join ', ')"
        $failed++
    }
    else {
        Write-Host "  OK: $url"
    }
}

if ($failed -gt 0) { throw "[promo-upload] $failed file(s) failed the public URL check" }
Write-Host "[promo-upload] all $($files.Count) file(s) OK"
