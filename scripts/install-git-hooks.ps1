# Install the reviewed template. Shared worktree hooks change immediately.
[CmdletBinding()]
param(
    # Empty means the parent of this script's directory. PowerShell 5.1 leaves
    # $PSScriptRoot empty inside param() defaults, so resolve it in the body.
    [string] $RepoRoot = '',
    [switch] $DryRun
)
$ErrorActionPreference = 'Stop'
if (-not $RepoRoot) { $RepoRoot = Split-Path -Parent $PSScriptRoot }

$repo = (Resolve-Path -LiteralPath $RepoRoot).Path
$source = Join-Path $PSScriptRoot 'git-hooks/pre-push'
$bytes = [IO.File]::ReadAllBytes($source)
$hooksPath = & git -C $repo rev-parse --git-path hooks
if ($LASTEXITCODE -ne 0 -or -not $hooksPath) {
    throw "Cannot resolve Git hooks directory for $repo."
}
$hooksPath = [string] $hooksPath
if (-not [IO.Path]::IsPathRooted($hooksPath)) {
    $hooksPath = Join-Path $repo $hooksPath
}
$hooksPath = [IO.Path]::GetFullPath($hooksPath)
$destination = Join-Path $hooksPath 'pre-push'
Write-Host "[install-git-hooks] Destination: $destination"

if ([IO.File]::Exists($destination)) {
    $existing = [IO.File]::ReadAllBytes($destination)
    if ([Convert]::ToBase64String($existing) -ceq [Convert]::ToBase64String($bytes)) {
        Write-Host '[install-git-hooks] already up to date'
        return
    }
    $backup = $destination + '.bak-' + (Get-Date -Format 'yyyyMMdd-HHmmss')
    if ($DryRun) {
        Write-Host "[install-git-hooks] Would rename $destination to $backup"
    } else {
        # File.Move refuses to overwrite an existing backup (including a same-second collision).
        [IO.File]::Move($destination, $backup)
        Write-Host "[install-git-hooks] Backed up to $backup"
    }
}
if ($DryRun) {
    Write-Host "[install-git-hooks] Would install $source to $destination"
    return
}
[void] [IO.Directory]::CreateDirectory($hooksPath)
[IO.File]::WriteAllBytes($destination, $bytes)
Write-Host '[install-git-hooks] Installed pre-push'
