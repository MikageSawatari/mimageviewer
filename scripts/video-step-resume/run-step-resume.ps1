[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$CoreExe,
    [Parameter(Mandatory=$true)][string]$VideoDir,
    [Parameter(Mandatory=$true)][string]$OutputDir,
    [Parameter(Mandatory=$true)][ValidateSet('effects-off','effects-on')][string]$SettingsName,
    [string]$TemplateDataDir,
    [ValidateRange(60,3600)][int]$TimeoutSeconds = 900,
    [string]$Python = 'python'
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if (-not $env:APPDATA) { throw 'APPDATA is not set.' }
$realProfile = [IO.Path]::GetFullPath((Join-Path $env:APPDATA 'mimageviewer')).TrimEnd('\')

function Test-IsUnder([string]$Path, [string]$Root) {
    return ($Path.Equals($Root, [StringComparison]::OrdinalIgnoreCase) -or
        $Path.StartsWith($Root.TrimEnd('\') + '\', [StringComparison]::OrdinalIgnoreCase))
}

function Assert-SafePath([string]$Path) {
    $full = [IO.Path]::GetFullPath($Path)
    if ($full.Length -gt [IO.Path]::GetPathRoot($full).Length) { $full = $full.TrimEnd('\') }
    if (Test-IsUnder $full $realProfile) { throw "Real mimageviewer profile is forbidden: $full" }
    # Reject aliases that can obscure the real profile or traverse a junction.
    if ($full -match '~[0-9]') { throw "Use long paths: $full" }
    $current = $full
    while ($current) {
        if (Test-Path -LiteralPath $current) {
            $item = Get-Item -LiteralPath $current -Force
            if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
                throw "Reparse point is forbidden: $current"
            }
        }
        $parent = Split-Path -Parent $current
        if (-not $parent -or $parent -eq $current) { break }
        $current = $parent
    }
    return $full
}

function Copy-Template([string]$Source, [string]$Destination, [bool]$IsRoot) {
    foreach ($entry in Get-ChildItem -LiteralPath $Source -Force) {
        if (($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0) {
            throw "Template contains a reparse point: $($entry.FullName)"
        }
        if ($IsRoot -and $entry.Name -eq 'logs') { continue }
        $target = Join-Path $Destination $entry.Name
        if ($entry.PSIsContainer) {
            New-Item -ItemType Directory -Path $target | Out-Null
            Copy-Template $entry.FullName $target $false
        } else {
            Copy-Item -LiteralPath $entry.FullName -Destination $target
        }
    }
}

function Write-Json([string]$Path, $Value) {
    [IO.File]::WriteAllText($Path, (ConvertTo-Json -InputObject $Value -Depth 12),
        (New-Object System.Text.UTF8Encoding($false)))
}

function Quote-Argument([string]$Value) {
    # The arguments here are files and directories, with no trailing separator.
    if ($Value.Contains('"') -or $Value.EndsWith('\')) { throw "Invalid argument: $Value" }
    return '"' + $Value + '"'
}

$core = Assert-SafePath $CoreExe
$videos = Assert-SafePath $VideoDir
$output = Assert-SafePath $OutputDir
if (-not (Test-Path -LiteralPath $core -PathType Leaf)) { throw "Missing core exe: $core" }
if (-not (Test-Path -LiteralPath $videos -PathType Container)) { throw "Missing video directory: $videos" }
if (Get-Process -Name 'mimageviewer','mimageviewer-core' -ErrorAction SilentlyContinue) {
    throw 'Close all existing mImageViewer instances before running this measurement.'
}
$template = $null
if ($TemplateDataDir) {
    $template = Assert-SafePath $TemplateDataDir
    if (Test-IsUnder $realProfile $template) { throw 'Template cannot contain the real profile.' }
    if (Test-IsUnder $output $template) { throw 'Output cannot be within the template.' }
    if (-not (Test-Path -LiteralPath $template -PathType Container)) { throw "Missing template: $template" }
    if (-not (Test-Path -LiteralPath (Join-Path $template 'settings.db') -PathType Leaf)) {
        throw 'Template must contain settings.db from a closed disposable profile.'
    }
}
if ($SettingsName -eq 'effects-on' -and -not $template) {
    throw 'effects-on requires a disposable template with a configured latency-producing VST3 plugin.'
}
$pythonExe = (Get-Command $Python -CommandType Application | Select-Object -First 1).Source
& $pythonExe --version
if ($LASTEXITCODE -ne 0) { throw "Python --version returned $LASTEXITCODE" }
$scenario = Join-Path $PSScriptRoot 'step-resume.rhai'
$analyzer = Join-Path $PSScriptRoot 'analyze_step_resume.py'
$clips = @(Get-ChildItem -LiteralPath $videos -File | Where-Object {
    $_.Name -match '^\d+p_(h264|hevc)_\d+fps_gop\d+_(aac|silent)\.mp4$'
} | Sort-Object Name)
if ($clips.Count -eq 0) { throw "No generated test clips in $videos" }

# Each invocation creates a new output directory and each clip gets a new profile.
$runRoot = Join-Path $output ($SettingsName + '-' + [DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss') + '-' + [Guid]::NewGuid().ToString('N'))
$runRoot = Assert-SafePath $runRoot
$evidenceRunRoot = Assert-SafePath (Join-Path (Split-Path -Parent $core) ('target\ui-smoke\runs\' + (Split-Path -Leaf $runRoot)))
if ((Test-IsUnder $runRoot $evidenceRunRoot) -or (Test-IsUnder $evidenceRunRoot $runRoot)) {
    throw 'Output and evidence run directories must not overlap.'
}
if ($template -and (Test-IsUnder $evidenceRunRoot $template)) { throw 'Evidence cannot be within the template.' }
New-Item -ItemType Directory -Path $runRoot -Force | Out-Null
$settings = [ordered]@{
    detached_viewer_enabled = $true
    detached_viewer_open_images_in_window = $false
    video_in_window_mode = $false
    video_autoplay_mode = 'Always'
    video_autoplay = $true
    video_grid_open_starts_from_beginning = $true
    # Inaudible (about -98 dBFS with the generated tone) but not zero: the output callback only
    # multiplies by the volume, and its first-output record needs a non-zero sample.
    video_volume = 0.0001
    video_playback_speed = 1.0
    video_loop_mode = 'Off'
    video_loop = $false
    video_seek_small_secs = 5
    video_seek_medium_secs = 1
    video_seek_large_secs = 10
    video_frame_jump_medium_frames = 10
    audio_normalize_enabled = $false
    vst3_enabled = ($SettingsName -eq 'effects-on')
    effetune_auto_open_on_video = $false
}
$settingsPath = Join-Path $runRoot 'settings-override.json'
Write-Json $settingsPath $settings
$scenarioText = [IO.File]::ReadAllText($scenario)
if ($SettingsName -eq 'effects-off') {
    if (-not $scenarioText.Contains('let effects_off = false;')) { throw 'Missing FX setting in Rhai scenario.' }
    $scenarioText = $scenarioText.Replace('let effects_off = false;', 'let effects_off = true;')
}
$scenario = Join-Path $runRoot 'step-resume.rhai'
[IO.File]::WriteAllText($scenario, $scenarioText, (New-Object System.Text.UTF8Encoding($false)))

$oldTrace = [Environment]::GetEnvironmentVariable('MIV_NATIVE_VIDEO_PRESENT_TRACE', 'Process')
$env:MIV_NATIVE_VIDEO_PRESENT_TRACE = '1'
try {
    foreach ($clip in $clips) {
        $clipPath = Assert-SafePath $clip.FullName
        $fps = [int]([regex]::Match($clip.Name, '_(\d+)fps_').Groups[1].Value)
        $clipRoot = Join-Path $runRoot $clip.BaseName
        $dataDir = Assert-SafePath (Join-Path $clipRoot 'data')
        $fixtureDir = Assert-SafePath (Join-Path $clipRoot 'fixture')
        $evidenceDir = Assert-SafePath (Join-Path $evidenceRunRoot $clip.BaseName)
        if (Test-Path -LiteralPath $dataDir) { throw "Data dir already exists: $dataDir" }
        New-Item -ItemType Directory -Path $dataDir,$fixtureDir,$evidenceDir | Out-Null
        $meta = [ordered]@{
            video = $clip.Name
            fps = $fps
            condition = $SettingsName
            result = 'not_started'
            exit_code = $null
            detail = ''
        }
        $metaPath = Join-Path $clipRoot 'run.json'
        Write-Json $metaPath $meta
        $process = $null
        try {
            if ($template) { Copy-Template $template $dataDir $true }
            Copy-Item -LiteralPath $clipPath -Destination $fixtureDir
            $logDir = Join-Path $dataDir 'logs'
            New-Item -ItemType Directory -Path $logDir | Out-Null
            $perfPath = Join-Path $logDir 'perf_events.jsonl'
            # The explicit perf path disables log rotation for the long scenario.
            $arguments = @(
                '--perf-log', '--perf-log-path', (Quote-Argument $perfPath),
                '--data-dir', (Quote-Argument (Assert-SafePath $dataDir)),
                '--test-script', (Quote-Argument $scenario),
                '--test-evidence-dir', (Quote-Argument $evidenceDir),
                '--settings-override', (Quote-Argument $settingsPath),
                (Quote-Argument $fixtureDir)
            )
            Write-Host "Running $($clip.Name) ($SettingsName)"
            $process = Start-Process -FilePath $core -ArgumentList $arguments -WorkingDirectory (Split-Path -Parent $core) -PassThru
            $meta.result = 'running'
            Write-Json $metaPath $meta
            if ($process.WaitForExit($TimeoutSeconds * 1000)) {
                $meta.exit_code = $process.ExitCode
                if ($process.ExitCode -eq 0) { $meta.result = 'completed' }
                else { $meta.result = 'failed'; $meta.detail = "Exit code $($process.ExitCode)" }
            } else {
                $meta.result = 'timeout'
                $meta.detail = "Timed out after $TimeoutSeconds seconds"
            }
        } catch {
            $meta.result = 'failed'
            $meta.detail = $_.Exception.Message
            Write-Warning $meta.detail
        } finally {
            if ($null -ne $process) {
                try {
                    # The retained process handle belongs only to the process we started.
                    if (-not $process.HasExited) {
                        $process.Kill()
                        if (-not $process.WaitForExit(10000)) {
                            $meta.result = 'failed'
                            $meta.detail += ' Started process did not exit within 10s of Kill.'
                        }
                    }
                } finally {
                    $process.Dispose()
                }
            }
            $logDir = Join-Path $dataDir 'logs'
            try {
                if (Test-Path -LiteralPath $logDir -PathType Container) {
                    [void](Assert-SafePath $logDir)
                    foreach ($name in @('perf_events.jsonl','mimageviewer.log')) {
                        $source = if ($name -eq 'mimageviewer.log') { Join-Path $logDir "v2\$name" } else { Join-Path $logDir $name }
                        if (Test-Path -LiteralPath $source -PathType Leaf) {
                            Copy-Item -LiteralPath (Assert-SafePath $source) -Destination (Join-Path $clipRoot $name)
                        } elseif ($meta.result -eq 'completed') {
                            $meta.result = 'failed'
                            $meta.detail = "Log file not found: $source"
                        }
                    }
                } elseif ($meta.result -eq 'completed') {
                    $meta.result = 'failed'
                    $meta.detail = "Log directory not found: $logDir"
                }
                $trace = Join-Path $evidenceDir 'trace.jsonl'
                if (Test-Path -LiteralPath $trace -PathType Leaf) {
                    Copy-Item -LiteralPath (Assert-SafePath $trace) -Destination (Join-Path $clipRoot 'trace.jsonl')
                }
            } catch {
                $meta.result = 'failed'
                $meta.detail += " Log copy failed: $($_.Exception.Message)"
            }
            try {
                if (Test-Path -LiteralPath $evidenceDir -PathType Container) {
                    $resultEvidenceDir = Assert-SafePath (Join-Path $clipRoot 'evidence')
                    New-Item -ItemType Directory -Path $resultEvidenceDir | Out-Null
                    Copy-Template (Assert-SafePath $evidenceDir) $resultEvidenceDir $false
                }
            } catch {
                $meta.result = 'failed'
                $meta.detail += " Evidence copy failed: $($_.Exception.Message)"
            }
            Write-Json $metaPath $meta
        }
    }
} finally {
    [Environment]::SetEnvironmentVariable('MIV_NATIVE_VIDEO_PRESENT_TRACE', $oldTrace, 'Process')
}
& $pythonExe $analyzer $runRoot
if ($LASTEXITCODE -ne 0) { throw "Analyzer returned $LASTEXITCODE" }
Write-Host "Results: $runRoot"
