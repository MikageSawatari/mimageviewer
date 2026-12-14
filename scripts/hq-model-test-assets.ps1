# Offline test assets only. This helper never builds or starts an executable.
$script:HqTestPreparationTool = Join-Path $PSScriptRoot '..\tools\hq_model\prepare_test_models.py'

# Call before the first write/delete/start, for every output root a runner will use.
# APPDATA rejection is lexical and happens before touching the path's filesystem.
function Assert-MivTestOutputPath {
    param(
        [Parameter(Mandatory=$true)][string]$Path,
        [Parameter(Mandatory=$true)][string]$BasePath,
        [switch]$Recurse
    )
    $full = if ([IO.Path]::IsPathRooted($Path)) {
        [IO.Path]::GetFullPath($Path)
    } else { [IO.Path]::GetFullPath((Join-Path $BasePath $Path)) }
    if ($full.TrimEnd('\','/').Equals([IO.Path]::GetPathRoot($full).TrimEnd('\','/'), [StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing a drive/share root as test output: $full"
    }
    if ($env:APPDATA) {
        $profile = [IO.Path]::GetFullPath($env:APPDATA).TrimEnd('\','/')
        if ($full.TrimEnd('\','/').Equals($profile, [StringComparison]::OrdinalIgnoreCase) -or
            $full.StartsWith(($profile + '\'), [StringComparison]::OrdinalIgnoreCase)) {
            throw "Refusing test output under APPDATA: $full"
        }
    }
    $cursor = $full
    while ($cursor) {
        if ((Test-Path -LiteralPath $cursor) -and
            ((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Refusing test output reparse point: $cursor"
        }
        $parent = Split-Path -Parent $cursor
        if (-not $parent -or $parent -eq $cursor) { break }
        $cursor = $parent
    }
    if ($Recurse -and (Test-Path -LiteralPath $full)) {
        $pending = New-Object Collections.Stack
        $pending.Push((Get-Item -LiteralPath $full -Force))
        while ($pending.Count -gt 0) {
            $item = $pending.Pop()
            if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
                throw "Refusing test output reparse point: $($item.FullName)"
            }
            if ($item.PSIsContainer) {
                foreach ($child in (Get-ChildItem -LiteralPath $item.FullName -Force)) { $pending.Push($child) }
            }
        }
    }
    return $full
}

function Assert-HqTestModels {
    param([Parameter(Mandatory=$true)][string]$Source)
    & python -B $script:HqTestPreparationTool --source $Source --check-only
    if ($LASTEXITCODE -ne 0) { throw "HQ test models missing or invalid: $Source. Restore vendor/models or a trusted kit copy before starting the scenario." }
}

function Copy-HqTestModels {
    param(
        [Parameter(Mandatory=$true)][string]$Source,
        [Parameter(Mandatory=$true)][string]$Destination,
        [Parameter(Mandatory=$true)][string]$DisposableRoot
    )
    & python -B $script:HqTestPreparationTool --source $Source --destination $Destination --disposable-root $DisposableRoot
    if ($LASTEXITCODE -ne 0) { throw 'Could not prepare the complete HQ model test set; no scenario was started.' }
}
