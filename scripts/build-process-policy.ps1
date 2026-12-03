# Shared process selection and output-path policy for build scripts. Dot-sourcing has no side effects.
# Launcher/MCP processes can be long-lived children of an AI client. Only an
# exact executable that this build writes may be stopped or block that build.

function Assert-MivReleaseOutputContract {
    param([string[]] $CargoArgs = @())
    for ($index = 0; $index -lt $CargoArgs.Count; $index++) {
        $argument = $CargoArgs[$index]
        if ($argument -cin @('--all-features', '--no-default-features', '--locked', '--frozen', '--offline', '-v', '--verbose')) {
            continue
        }
        if ($argument -cmatch '^--features=.+$') { continue }
        if ($argument -ceq '--features' -or $argument -ceq '-j' -or $argument -ceq '--jobs') {
            $index++
            if ($index -lt $CargoArgs.Count -and $CargoArgs[$index] -and -not $CargoArgs[$index].StartsWith('-')) {
                if ($argument -ceq '--features' -or $CargoArgs[$index] -cmatch '^[1-9][0-9]*$') { continue }
            }
        }
        throw "[build-release] release outputs are fixed at <repo>\target\release; additional Cargo argument is not allowed (or its value is missing): $argument"
    }
}

function Assert-MivCargoArtifact {
    param(
        [AllowEmptyCollection()][string[]] $Messages,
        [Parameter(Mandatory = $true)][string] $ExpectedExecutable
    )
    $expected = [IO.Path]::GetFullPath($ExpectedExecutable)
    $found = $false
    foreach ($line in $Messages) {
        try { $message = $line | ConvertFrom-Json -ErrorAction Stop }
        catch { throw '[build-release] Cargo did not emit the required JSON artifact stream' }
        if ($message.reason -eq 'compiler-artifact' -and $message.executable) {
            $actual = [IO.Path]::GetFullPath([string] $message.executable)
            if (-not $actual.Equals($expected, [StringComparison]::OrdinalIgnoreCase)) {
                throw "[build-release] Cargo executable output mismatch: $actual (expected $expected)"
            }
            $found = $true
        }
    }
    if (-not $found) { throw "[build-release] Cargo did not report the expected executable: $expected" }
}

function Test-MivExactBuildProcess {
    param(
        [Parameter(Mandatory = $true)] $Process,
        [Parameter(Mandatory = $true)][string[]] $OutputPaths
    )
    $imagePath = $null
    try { $imagePath = $Process.Path } catch { return $false }
    if (-not $imagePath) { return $false }
    try { $imagePath = [IO.Path]::GetFullPath($imagePath) } catch { return $false }
    foreach ($outputPath in $OutputPaths) {
        if ($imagePath.Equals([IO.Path]::GetFullPath($outputPath), [StringComparison]::OrdinalIgnoreCase)) {
            return $true
        }
    }
    return $false
}

# Keep the exact stop/block names here only. Never match Cargo harness prefixes.
function Get-MivBuildProcessNames {
    return @(
        'mimageviewer',
        'mimageviewer-mcp',
        'mimageviewer-browser-host',
        'mimageviewer-core',
        'mimageviewer-remote',
        'mimageviewer-epub-pdf',
        'mimageviewer-vst3-host',
        'mimageviewer-susie32'
    )
}

function Get-MivWorkspaceVersion {
    param([Parameter(Mandatory = $true)][string] $RepoRoot)
    foreach ($line in (Get-Content -LiteralPath (Join-Path $RepoRoot 'Cargo.toml') -Encoding UTF8 -ErrorAction Stop)) {
        if ($line -match '^version\s*=\s*"([^"]+)"') { return $Matches[1] }
    }
    throw '[build-process-policy] could not parse version from Cargo.toml'
}

function Get-MivProcessSnapshot {
    # One complete snapshot is needed for parent identity. Failure must propagate.
    Get-CimInstance -ClassName Win32_Process -ErrorAction Stop | ForEach-Object {
        [pscustomobject]@{
            Name = ([string] $_.Name) -replace '(?i)\.exe$', ''
            ProcessId = $_.ProcessId
            ParentProcessId = $_.ParentProcessId
            CreationDate = $_.CreationDate
            ExecutablePath = $_.ExecutablePath
        }
    }
}

function Select-MivBuildProcesses {
    param(
        [AllowEmptyCollection()][object[]] $Snapshot = @(),
        [Parameter(Mandatory = $true)][string] $RepoRoot,
        [AllowEmptyCollection()][string[]] $OutputPaths = @(),
        [string] $RuntimeDir,
        [string] $AppDataRoot
    )
    $comparison = [StringComparison]::OrdinalIgnoreCase
    $repoPrefix = [IO.Path]::GetFullPath($RepoRoot).TrimEnd('\') + '\'
    $runtime = if ($RuntimeDir) { [IO.Path]::GetFullPath($RuntimeDir).TrimEnd('\') } else { $null }
    $appPrefix = if ($AppDataRoot) { [IO.Path]::GetFullPath($AppDataRoot).TrimEnd('\') + '\' } else { $null }
    $outputs = @($OutputPaths | ForEach-Object { [IO.Path]::GetFullPath($_) })
    $names = @(Get-MivBuildProcessNames)
    $byId = @{}
    foreach ($row in $Snapshot) { $byId[[string] $row.ProcessId] = $row }
    $baseTargets = @{}
    $decisions = @{}
    $paths = @{}
    # Resolve rules 1-5 for every row before considering parent ownership (rule 6).
    foreach ($row in $Snapshot) {
        $key = [string] $row.ProcessId
        if ($row.Name -notin $names -and $row.Name -ne 'mimageviewer-musicvideo') { continue }
        $path = $null
        if ($row.ExecutablePath) {
            try { $path = [IO.Path]::GetFullPath($row.ExecutablePath) } catch { $path = $null }
        }
        $paths[$key] = $path
        if ($row.Name -eq 'mimageviewer-musicvideo') { continue }
        if ($row.Name -in @('mimageviewer', 'mimageviewer-mcp', 'mimageviewer-browser-host')) {
            foreach ($output in $outputs) {
                if ($path -and $path.Equals($output, $comparison)) {
                    $decisions[$key] = @('Target', 'Exact build output')
                    break
                }
            }
            continue
        }
        if (-not $path) {
            $decisions[$key] = @('Undecidable', 'Executable path unavailable')
        } elseif ($path.StartsWith($repoPrefix, $comparison)) {
            $decisions[$key] = @('Target', 'Under repository root')
            $baseTargets[$key] = $true
        } elseif ($runtime -and $row.Name -in @('mimageviewer-core', 'mimageviewer-remote', 'mimageviewer-epub-pdf') -and
            [IO.Path]::GetDirectoryName($path).Equals($runtime, $comparison)) {
            $decisions[$key] = @('Target', 'Workspace version runtime')
            $baseTargets[$key] = $true
        }
    }
    $target = @()
    $undecidable = @()
    $leftRunning = @()
    foreach ($row in ($Snapshot | Sort-Object ProcessId)) {
        $key = [string] $row.ProcessId
        if (-not $paths.ContainsKey($key)) { continue }
        $path = $paths[$key]
        $underAppData = $appPrefix -and $path -and $path.StartsWith($appPrefix, $comparison)
        if (-not $decisions.ContainsKey($key) -and $underAppData -and
            $row.Name -in @('mimageviewer-vst3-host', 'mimageviewer-susie32')) {
            $parent = $byId[[string] $row.ParentProcessId]
            if ($null -eq $row.CreationDate) {
                $decisions[$key] = @('Undecidable', 'Child creation time unavailable')
            } elseif ($null -eq $parent) {
                $decisions[$key] = @('Target', 'Parent absent from snapshot')
            } elseif ($null -eq $parent.CreationDate) {
                $decisions[$key] = @('Undecidable', 'Parent creation time unavailable')
            } elseif ($parent.CreationDate -gt $row.CreationDate) {
                $decisions[$key] = @('Target', 'Parent PID reused after child creation')
            } elseif ($baseTargets.ContainsKey([string] $parent.ProcessId)) {
                $decisions[$key] = @('Target', 'Live parent is a repository/runtime target')
            } else {
                $decisions[$key] = @('LeftRunning', 'Live parent is not a repository/runtime target')
            }
        }
        if (-not $decisions.ContainsKey($key) -and $underAppData) {
            $decisions[$key] = @('LeftRunning', 'APPDATA process outside build targets')
        }
        if (-not $decisions.ContainsKey($key)) { continue }
        $decision = $decisions[$key]
        $entry = [pscustomobject]@{
            Name = $row.Name
            ProcessId = $row.ProcessId
            ParentProcessId = $row.ParentProcessId
            CreationDate = $row.CreationDate
            ExecutablePath = $path
            Reason = $decision[1]
        }
        switch ($decision[0]) {
            'Target' { $target += $entry }
            'Undecidable' { $undecidable += $entry }
            'LeftRunning' { $leftRunning += $entry }
        }
    }
    return [pscustomobject]@{ Target = $target; Undecidable = $undecidable; LeftRunning = $leftRunning }
}
