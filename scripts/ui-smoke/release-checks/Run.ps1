# Sequential, disposable suite; never uses process-name activation or global instance IPC.
[CmdletBinding()]
param([switch]$InteractiveApproved, [switch]$SkipBuild, [switch]$IncludeFirstAi, [switch]$FromKit,
    [ValidateRange(30,3600)][int]$TimeoutSeconds=360)
$ErrorActionPreference='Stop'
Set-StrictMode -Version 2
if (-not $InteractiveApproved) { [Console]::Error.WriteLine('ReleaseChecks requires explicit interactive approval.'); exit 2 }
. (Join-Path $PSScriptRoot 'Support.ps1')
$repo=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..\..'))
$scripts=Join-Path $repo 'scripts'
Import-ReleaseCheckFunctions (Join-Path $scripts 'ui-smoke.ps1') @('Get-NormalizedPath','Assert-ExactPath','Assert-NoReparsePath','Assert-NoReparseTree','Join-NativeArguments','Quote-NativeArgument','Open-UiSmokeRunnerLock','Invoke-UiSmokeCapturedProcess')
Import-ReleaseCheckFunctions (Join-Path $scripts 'build-portable.ps1') @('Get-MivOrdinalUniquePaths','Get-MivSourceFingerprintRecords','Get-MivSourceFingerprint','Assert-SmokeBuildManifest')
$smoke=Join-Path $repo 'target\portable-smoke'
$exe=Join-Path $smoke 'mimageviewer.exe'; $data=Join-Path $smoke 'data'
$run=Join-Path $repo ('target\ui-smoke\runs\release-checks-'+[DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss')+'-'+[Guid]::NewGuid().ToString('N').Substring(0,8))
$preflight=Invoke-ReleaseCheckPreflight {
if($FromKit){
    . (Join-Path $scripts 'relcheck-kit\KitSupport.ps1')
    $script:expectedFingerprint=Assert-ReleaseCheckKit $repo
    Assert-ReleaseCheckKitRunRoot $repo
    $env:PYTHONDONTWRITEBYTECODE='1'
}
Assert-ReleaseCheckPaths $repo $exe $data $run
Initialize-ReleaseCheckNative
# Read-only preflight happens before prepare/build/fixture generation.
[MivReleaseCheckNative]::CheckDesktop()
$script:geometryPreflight=Get-ReleaseCheckGeometryPreflight
Assert-NoReparsePath (Join-Path $repo 'target') $repo 'release-lock'
New-Item -ItemType Directory -Path (Join-Path $repo 'target\ui-smoke') -Force | Out-Null
Open-UiSmokeRunnerLock (Join-Path $repo 'target\ui-smoke\runner.lock')
}
if($preflight.exit_code -ne 0){
    # No unsafe run path is written, and desktop/lock failures are never exit 1.
    [Console]::Error.WriteLine(('ReleaseChecks SKIPPED: '+$preflight.environment_error))
    exit 2
}
$lock=$preflight.value
$cases=New-Object 'Collections.Generic.List[object]'
$owned=$null; $ownedStart=$null; $background=$null; $activeDir=$null
$metadata=[ordered]@{suite='ReleaseChecks'; include_first_ai=[bool]$IncludeFirstAi; run_directory=$run; approval_scope='7 idle + 2 perf + stopped-profile seed sessions'; started_utc=[DateTime]::UtcNow.ToString('o'); os=[Environment]::OSVersion.VersionString; window_size=@{}; dpi_by_case=@{}; window_geometry_by_case=@{}; static_geometry=$script:geometryPreflight.static_geometry; geometry_preflight=$script:geometryPreflight; cpu_names=@(); gpu_names=@()}
$metadata.execution_mode=if($FromKit){'kit'}else{'repo'}
if($FromKit){
    $kit=Get-Content -LiteralPath (Join-Path $repo 'release-check-kit.json') -Encoding UTF8 -Raw | ConvertFrom-Json
    $metadata.kit=@{kit_id=$kit.kit_id;kit_manifest_sha256=(Get-Content -LiteralPath (Join-Path $repo 'release-check-kit.sha256') -Encoding ASCII -Raw).Trim();scripts_source_head=$kit.scripts_source_head;artifact_source_head=$kit.artifact.source_head}
}

function Assert-NoSmokeProcess {
    foreach($p in (Get-Process -ErrorAction Stop)) {
        if($p.ProcessName -notin @('mimageviewer','mimageviewer-core','mimageviewer-remote','mimageviewer-epub-worker')){continue}
        try{$path=$p.Path}catch{throw 'Cannot inspect an existing mIV process; no replacement is safe.'}
        if(-not $path){throw 'Cannot inspect an existing mIV process; no replacement is safe.'}
        if((Get-NormalizedPath $path).StartsWith((Get-NormalizedPath $smoke)+'\',[StringComparison]::OrdinalIgnoreCase)){throw 'Another smoke process owns the disposable tree.'}
    }
}
function Stop-OwnedReleaseProcess {
    if($null -eq $script:owned){return}
    $script:owned.Refresh()
    if(-not $script:owned.HasExited){
        $c=Get-CimInstance Win32_Process -Filter "ProcessId=$($script:owned.Id)" -ErrorAction Stop
        Assert-ReleaseCheckIdentity $script:owned $c $script:owned.Id $script:ownedStart $exe $data
        Stop-Process -Id $script:owned.Id -Force -ErrorAction Stop
        $script:owned.WaitForExit()
    }
    $script:owned=$null
}
function Test-OwnedReleaseProcessAlive {
    # Normal Quit may finish between the loop condition and the WMI lookup.
    # The owned Process handle distinguishes that exit from a reused numeric PID.
    $script:owned.Refresh()
    if($script:owned.HasExited){return $false}
    try{
        $c=Get-CimInstance Win32_Process -Filter "ProcessId=$($script:owned.Id)" -ErrorAction Stop
        Assert-ReleaseCheckIdentity $script:owned $c $script:owned.Id $script:ownedStart $exe $data
        return $true
    }catch{
        $script:owned.Refresh()
        if($script:owned.HasExited){return $false}
        throw
    }
}
function Save-ReleaseLogs {
    param([string]$Directory)
    Assert-NoReparseTree (Join-Path $data 'logs') 'release-logs'
    foreach($name in @('perf_events.jsonl','mimageviewer.log')){
        $source=Join-Path $data ('logs\names\'+$name)
        if(Test-Path -LiteralPath $source -PathType Leaf){Copy-Item -LiteralPath $source -Destination (Join-Path $Directory $name)}
    }
}
function Clear-ReleaseLogs {
    # Previous sessions have already been archived. A restored seed's runtime
    # logs must never masquerade as a new session, even on an early launch crash.
    Assert-NoReparseTree (Join-Path $data 'logs') 'release-logs'
    foreach($name in @('perf_events.jsonl','mimageviewer.log')){
        $source=Join-Path $data ('logs\names\'+$name)
        if(Test-Path -LiteralPath $source -PathType Leaf){Remove-Item -LiteralPath $source -Force}
    }
}
function Restore-ReleaseSeed {
    param([string]$Seed)
    Assert-NoSmokeProcess
    Assert-ReleaseCheckPaths $repo $exe $data $run
    Assert-NoReparseTree $Seed 'release-seed'
    $null=Assert-ExactPath $data (Join-Path $repo 'target\portable-smoke\data') 'release-restore'
    Remove-Item -LiteralPath $data -Recurse -Force
    Copy-Item -LiteralPath $Seed -Destination $data -Recurse
    Assert-ReleaseCheckArtifact $repo -ExpectedSourceFingerprint $(if($FromKit){$script:expectedFingerprint}else{Get-MivSourceFingerprint $repo})
}
function Complete-ReleaseSession {
    param([string]$CaseId,[string]$Directory,$ForegroundTimeline=$null)
    $script:owned.WaitForExit();$exitCode=$script:owned.ExitCode
    $processPid=$script:owned.Id;$script:owned=$null
    $foregroundRecordingError=$null
    if($null -ne $ForegroundTimeline){
        # Bracket the typed failure even when the last normal loop saw exit.
        # Preserve the known process verdict before stopping on recording I/O.
        try{Write-ReleaseCheckForegroundTimeline $ForegroundTimeline -Force}
        catch{$foregroundRecordingError=$_.Exception.Message}
    }
    $exitResult=New-ReleaseCheckProcessExitResult $CaseId $exitCode $processPid $Directory -ForegroundRecordingError $foregroundRecordingError
    # Record the case verdict before an evidence/archive error can escape.
    # A later environment error cannot erase an established FAIL or a crash.
    if($null -ne $exitResult){$cases.Add($exitResult)}
    if($foregroundRecordingError){throw ('Foreground timeline recording failed: '+$foregroundRecordingError)}
    Save-ReleaseLogs $Directory
    $script:activeDir=$null # archived session no longer owns the restored logs
    if($null -eq $exitResult){
        $caseEvidence=Join-Path $Directory 'case-evidence.json'
        if(-not (Test-Path -LiteralPath $caseEvidence)){throw "$CaseId missing normal completion evidence."}
        $evidence=Get-Content -LiteralPath $caseEvidence -Encoding UTF8 -Raw | ConvertFrom-Json
        $evidence | Add-Member -MemberType NoteProperty -Name exit -Value @{process_exited=$true;forced=$false;process_exit_code=$exitCode} -Force
        Write-ReleaseCheckJson $caseEvidence $evidence
    }
    return [pscustomobject]@{directory=$Directory;pid=$processPid;process_exit_code=$exitCode;exit_result=$exitResult}
}
function Invoke-ReleaseSession {
    param([string]$CaseId,[string]$Overlay,[bool]$Idle)
    Assert-NoSmokeProcess
    Assert-ReleaseCheckArtifact $repo -ExpectedSourceFingerprint $(if($FromKit){$script:expectedFingerprint}else{Get-MivSourceFingerprint $repo})
    $dir=Join-Path $run $CaseId
    New-Item -ItemType Directory -Path $dir | Out-Null
    $cacheProof=Invoke-UiSmokeCapturedProcess (Get-Command python -ErrorAction Stop).Source @(
        (Join-Path $scripts 'ui-smoke\release_checks_preflight.py'),'--manifest',$fixtureManifest,
        '--data-dir',$data,'--case-id',$CaseId,'--json-out',(Join-Path $dir 'pre-launch-cache.json'),'--stopped'
    ) $repo (Join-Path $dir 'preflight.stdout.log') (Join-Path $dir 'preflight.stderr.log')
    if($cacheProof.ExitCode -ne 0){
        $reason=[string](Get-Content -LiteralPath (Join-Path $dir 'preflight.stderr.log') -Encoding UTF8 -Raw)
        throw ('Stopped-profile cache proof unavailable: '+$reason.Trim())
    }
    $scriptPath=Join-Path $dir 'scenario.rhai'
    $template=Get-Content -LiteralPath (Join-Path $scripts 'ui-smoke\release-checks.rhai') -Encoding UTF8 -Raw
    $template=$template.Replace('__CASE_ID__',$CaseId).Replace('__CASE_DIRECTORY__',$dir.Replace('\','/')).Replace('__FIXTURE_ROOT__',$fixture.Replace('\','/')).Replace('__INCLUDE_FIRST_AI__',([bool]$IncludeFirstAi).ToString().ToLowerInvariant())
    $template=$template.Replace('__RUNNER_PID__',([string]$PID))
    $mode=if($CaseId -eq 'perf-uncached'){'uncached'}else{'cached'}
    $many=if($CaseId -eq 'tray-close-while-loading'){$m.paths.'tray-while'}elseif($CaseId -eq 'tray-close-after-loading'){$m.paths.'tray-after'}else{$m.paths.$mode}
    foreach($token in @{
        '__STATIC_PATH__'=$m.paths.static; '__MANY_PATH__'=$many; '__VIDEO_CHILD__'=$m.video_pin.child;
        '__VIDEO_SOURCE__'=$m.video_pin.source; '__VIDEO_PARENT__'=$m.video_pin.parent; '__SEARCH_TERM__'=$m.search.term
    }.GetEnumerator()){
        if([string]$token.Value -match '["\r\n]'){throw 'Unsafe generated Rhai literal.'}
        $template=$template.Replace($token.Key,([string]$token.Value).Replace('\','/'))
    }
    $template=$template.Replace('__SEARCH_HITS__',(@($m.search.expected_hits)|ConvertTo-Json -Compress))
    $seedRecipe=@($m.seed_requirements.sessions | Where-Object {$_.case_id -eq $CaseId})
    $cachePaths=if($seedRecipe.Count -eq 1){@($seedRecipe[0].cache_paths)}else{@($m.seed_requirements.cache.prepare)}
    $template=$template.Replace('__CACHE_PATHS__',(ConvertTo-Json -InputObject @($cachePaths) -Compress))
    $template=$template.Replace('__NAVIGATION_PATHS__',(@($m.perf.$mode.navigation_order)|ConvertTo-Json -Compress))
    $template=$template.Replace('__LOAD_PATHS__',(ConvertTo-Json -InputObject @($m.perf.$mode.load_order) -Compress))
    [IO.File]::WriteAllText($scriptPath,$template,(New-Object Text.UTF8Encoding($false)))
    $sessionOverlay=Get-Content -LiteralPath $Overlay -Encoding UTF8 -Raw | ConvertFrom-Json
    # Perf measures the real initial many-folder startup shape. Other roots
    # remain untouched until the recipe opens them after indexing settles.
    $sessionOverlay.startup_folder_path=if($seedRecipe.Count -eq 1){$seedRecipe[0].startup_path}elseif($CaseId -like 'perf-*'){$many}else{$m.paths.static}
    $geometry=Get-ReleaseCheckCaseGeometry $CaseId $script:geometryPreflight.static_geometry.dpi
    # Fixture overlays and native launch must use the same selected table row.
    if($CaseId -in @('static-foreground','static-background','seed-profile')){
        if(($sessionOverlay.window_size -join ',') -ne ($geometry.window_size -join ',') -or $sessionOverlay.grid_cols -ne $geometry.grid_cols){throw 'Static overlay differs from the selected DPI geometry.'}
    }
    $sessionOverlay.window_size=$geometry.window_size
    # first-ai reuses the static overlay, but retains its original nonstatic size/columns.
    if($CaseId -eq 'first-ai'){$sessionOverlay.grid_cols=$geometry.grid_cols}
    $metadata.window_size[$CaseId]=@($geometry.window_size)
    Write-ReleaseCheckJson (Join-Path $dir 'window-plan.json') $geometry
    Write-ReleaseCheckJson (Join-Path $dir 'settings-override.json') $sessionOverlay
    $arguments=@('--data-dir',$data,'--perf-log','--log-names','--test-script',$scriptPath,'--test-evidence-dir',$dir,'--settings-override',(Join-Path $dir 'settings-override.json'),'--window-size',($geometry.window_size -join 'x'))
    Clear-ReleaseLogs
    $script:owned=Start-Process -FilePath $exe -ArgumentList (Join-NativeArguments $arguments) -WorkingDirectory $smoke -PassThru
    $script:activeDir=$dir # only a successfully launched session owns app logs
    $null=$script:owned.Handle  # cache the handle so ExitCode is available after exit
    $script:ownedStart=$script:owned.StartTime.ToUniversalTime()
    Write-ReleaseCheckJson (Join-Path $dir 'process.json') @{pid=$script:owned.Id;start_time_utc=$script:ownedStart.ToString('o');exe=$exe;data_dir=$data}
    $foregroundTimeline=New-ReleaseCheckForegroundTimeline $dir $script:owned.Id
    $rootWindow=Join-Path $dir 'root-window.json';$publishedRoot=[long]0
    $timer=[Diagnostics.Stopwatch]::StartNew(); $focusTimer=[Diagnostics.Stopwatch]::StartNew(); $ready=Join-Path $dir 'ready.json';$focusAcquired=$false
    while(-not $script:owned.HasExited){
        if(-not (Test-OwnedReleaseProcessAlive)){break}
        if($publishedRoot -eq 0){$publishedRoot=Read-ReleaseCheckRootWindow $rootWindow $script:owned.Id}
        Write-ReleaseCheckForegroundTimeline $foregroundTimeline $publishedRoot
        if($timer.Elapsed.TotalSeconds -gt $TimeoutSeconds){throw "$CaseId session deadline exceeded."}
        if(-not $focusAcquired -and $focusTimer.Elapsed.TotalSeconds -le 20 -and $publishedRoot -ne 0){
            # Once mIV owns foreground, the script may already have opened its
            # image host. Do not steal focus back to root in that case.
            # Before mIV owns foreground, retain the proven runner activation.
            if($CaseId -like 'multiwindow-*' -and
                (Get-ReleaseCheckWindowSample $script:owned.Id).foreground_pid -eq $script:owned.Id){
                Assert-ReleaseCheckPublishedRootOwner $script:owned.Id $publishedRoot
                $focusAcquired=$true
            }
            else{$focusAcquired=Invoke-ReleaseCheckInitialForeground $script:owned.Id $publishedRoot}
            if($focusAcquired){
                $actual=Get-ReleaseCheckWindowGeometry $script:owned.Id $publishedRoot
                $metadata.dpi_by_case[$CaseId]=$actual.dpi
                $metadata.window_geometry_by_case[$CaseId]=$actual
                Assert-ReleaseCheckWindowGeometry $actual $geometry
            }
        }
        if(-not $focusAcquired -and $focusTimer.Elapsed.TotalSeconds -gt 20){throw 'Exact root foreground unavailable within 20 seconds.'}
        if($Idle -and $publishedRoot -ne 0 -and (Test-Path -LiteralPath $ready -PathType Leaf)){
            $r=Get-Content -LiteralPath $ready -Encoding UTF8 -Raw | ConvertFrom-Json
            Assert-ReleaseCheckReadyRoot $r $script:owned.Id $publishedRoot $CaseId $dir
            if($CaseId -like 'static-*'){
                $actual=Get-ReleaseCheckWindowGeometry $script:owned.Id $publishedRoot
                $metadata.dpi_by_case[$CaseId]=$actual.dpi
                $metadata.window_geometry_by_case[$CaseId]=$actual
                Assert-ReleaseCheckWindowGeometry $actual $geometry
            }
            $backgroundHwnd=0
            if($CaseId.Contains('background')){
                Add-Type -AssemblyName System.Windows.Forms
                $script:background=New-Object Windows.Forms.Form
                $script:background.Text='mIV disposable release-check background';$script:background.Width=480;$script:background.Height=160
                $foregroundProof=Set-ReleaseCheckBackgroundForeground $r $script:owned.Id $script:background $PID
                $backgroundHwnd=$foregroundProof.foreground_hwnd
                Write-ReleaseCheckJson (Join-Path $dir 'background-ready.json') $foregroundProof
            } elseif($CaseId -eq 'static-foreground'){
                $null=[MivReleaseCheckNative]::SetForegroundWindow([IntPtr]$publishedRoot)
            }
            if($CaseId -like 'multiwindow-*'){
                $targets=Read-ReleaseCheckMultiwindow $dir $script:owned.Id $publishedRoot
                Write-ReleaseCheckJson (Join-Path $dir 'window-targets.json') $targets
                $targetHwnd=if($CaseId -eq 'multiwindow-image-foreground'){$targets.image.hwnd}else{$publishedRoot}
                Assert-ReleaseCheckWindowSamples @((Get-ReleaseCheckWindowSample $script:owned.Id)) 'static-foreground' $script:owned.Id $targetHwnd 0
            }
            $scenario=if($CaseId -like 'multiwindow-*'){'static-foreground'}elseif($CaseId.StartsWith('tray-')){'tray-residency'}else{$CaseId}
            $samplerArgs=@('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File',(Join-Path $scripts 'check-idle-health.ps1'),'-PortableSmoke','-InteractiveApproved','-SkipPrompt','-Scenario',$scenario,'-CaseId',$CaseId,'-ProcessId',[string]$script:owned.Id,'-ExpectedStartTimeUtc',$script:ownedStart.ToString('o'),'-SleepEvidencePath',(Join-Path $dir 'completion.json'),'-OutputDirectory',$dir,'-RootHwnd',[string]$publishedRoot,'-BackgroundHwnd',[string]$backgroundHwnd)
            if($FromKit){$samplerArgs+='-FromKit'}
            if($backgroundHwnd -ne 0){$samplerArgs+=@('-BackgroundProcessId',[string]$PID)}
            if($CaseId -eq 'video-pin-background'){$samplerArgs+=@('-TargetKey',[string]$r.target_key)}
            # Separate host preserves the suite even when the sampler exits.
            $hostExe=[Diagnostics.Process]::GetCurrentProcess().MainModule.FileName
            $sampler=Start-Process -FilePath $hostExe -ArgumentList (Join-NativeArguments $samplerArgs) -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $dir 'sampler.stdout.log') -RedirectStandardError (Join-Path $dir 'sampler.stderr.log')
            $null=$sampler.Handle  # cache the handle so ExitCode is available after exit
            while(-not $sampler.HasExited){
                if($script:background){[Windows.Forms.Application]::DoEvents()}
                if($timer.Elapsed.TotalSeconds -gt $TimeoutSeconds){Stop-Process -Id $sampler.Id -Force;throw 'Sampler deadline exceeded.'}
                Start-Sleep -Milliseconds 100;$sampler.Refresh()
            }
            Write-ReleaseCheckJson (Join-Path $dir 'sampler-finished.json') @{exit_code=$sampler.ExitCode}
            if($script:background){$script:background.Close();$script:background.Dispose();$script:background=$null}
            $Idle=$false
        }
        Start-Sleep -Milliseconds 100
    }
    # If shutdown already destroyed root before the post-failure sample, the
    # classifier conservatively keeps FAIL rather than guessing lost foreground.
    return Complete-ReleaseSession $CaseId $dir $foregroundTimeline
}
try {
    New-Item -ItemType Directory -Path $run | Out-Null
    Assert-NoSmokeProcess
    $metadata.cpu_names=@(Get-CimInstance Win32_Processor -ErrorAction Stop | ForEach-Object {$_.Name})
    $metadata.gpu_names=@(Get-CimInstance Win32_VideoController -ErrorAction Stop | ForEach-Object {$_.Name})
    Add-Type -AssemblyName System.Windows.Forms
    $screen=[Windows.Forms.Screen]::PrimaryScreen.Bounds
    $metadata.remote_session=[MivReleaseCheckNative]::GetSystemMetrics(0x1000) -ne 0
    $metadata.primary_screen=('{0}x{1}' -f $screen.Width,$screen.Height)
    $prepare=@('-NoProfile','-NonInteractive','-ExecutionPolicy','Bypass','-File',(Join-Path $scripts 'prepare-portable-smoke.ps1'),'-TestScript')
    if($FromKit){$prepare+='-FromKit'}
    if($SkipBuild){$prepare+='-SkipBuild'}
    $prepareProcess=Start-Process -FilePath ([Diagnostics.Process]::GetCurrentProcess().MainModule.FileName) -ArgumentList (Join-NativeArguments $prepare) -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $run 'prepare.stdout.log') -RedirectStandardError (Join-Path $run 'prepare.stderr.log')
    $null=$prepareProcess.Handle  # cache the handle so ExitCode is available after exit
    $prepareProcess.WaitForExit()
    if($prepareProcess.ExitCode -ne 0){throw 'Portable preparation failed.'}
    if($FromKit){
        . (Join-Path $scripts 'relcheck-kit\KitSupport.ps1')
        $null=Assert-ReleaseCheckKit $repo
    }
    Assert-ReleaseCheckArtifact $repo -ExpectedSourceFingerprint $(if($FromKit){$script:expectedFingerprint}else{Get-MivSourceFingerprint $repo})
    $metadata.artifact=Get-Content -LiteralPath (Join-Path $smoke '.test-script-build.json') -Encoding UTF8 -Raw | ConvertFrom-Json
    $metadata.source=$metadata.artifact.source_head+'/'+$metadata.artifact.source_fingerprint_sha256
    $metadata.exe_sha256=$metadata.artifact.core_sha256
    $metadata.run_path=$run
    $metadata.thresholds_version=(Get-FileHash -LiteralPath (Join-Path $scripts 'idle_health_thresholds.json') -Algorithm SHA256).Hash.ToLowerInvariant()
    Copy-Item -LiteralPath (Join-Path $smoke '.test-script-build.json') -Destination (Join-Path $run 'test-script-build.json')
    $fixture=Join-Path $run 'fixture'
    $ffmpeg=if($FromKit){Join-Path $repo 'tools\ffmpeg\ffmpeg.exe'}else{(Get-Command ffmpeg.exe -ErrorAction Stop).Source}
    & python (Join-Path $scripts 'ui-smoke\generate_release_checks_fixture.py') --output $fixture --ffmpeg $ffmpeg --dpi $metadata.static_geometry.dpi
    if($LASTEXITCODE -ne 0){throw 'Fixture generation failed.'}
    & python (Join-Path $scripts 'ui-smoke\generate_release_checks_fixture.py') --output $fixture --verify
    if($LASTEXITCODE -ne 0){throw 'Generated fixture integrity check failed.'}
    $fixtureManifest=Join-Path $fixture 'fixture-manifest.json'
    $m=Get-Content -LiteralPath $fixtureManifest -Encoding UTF8 -Raw | ConvertFrom-Json
    if($m.static.dpi -ne $metadata.static_geometry.dpi -or ($m.static.window_size -join ',') -ne ($metadata.static_geometry.window_size -join ',') -or $m.static.grid_cols -ne $metadata.static_geometry.grid_cols){throw 'Fixture static geometry differs from preflight.'}
    $metadata.fixture_manifest=$fixtureManifest
    $metadata.fixture_version=$m.recipe_version
    # Seed each geometry in a normal session, retaining the same isolated data.
    # No case clone is made until both sessions have exited and flushed.
    # A committed SQLite WAL is part of that stopped profile; exit does not
    # promise a main-file checkpoint. Preflight reads DB + WAL without edits.
    foreach($seedRecipe in $m.seed_requirements.sessions){
        $seedSession=Invoke-ReleaseSession $seedRecipe.case_id $m.overlays.($seedRecipe.overlay) $false
        if($null -ne $seedSession.exit_result){throw 'Seed session did not complete successfully; process verdict retained.'}
        $seedEvents=@(Get-Content -LiteralPath (Join-Path $seedSession.directory 'perf_events.jsonl') -Encoding UTF8 | ForEach-Object {try{$_|ConvertFrom-Json}catch{}})
        if(-not @($seedEvents|Where-Object {$_.cat -eq 'qa' -and $_.kind -eq 'on_exit'}).Count){throw 'Seed normal on_exit/flush proof missing.'}
        Assert-NoSmokeProcess
        Assert-NoReparseTree $data 'release-seed-source'
        $seedEvidencePath=Join-Path $seedSession.directory 'case-evidence.json'
        $seedEvidence=Get-Content -LiteralPath $seedEvidencePath -Encoding UTF8 -Raw | ConvertFrom-Json
        $seedEvidence|Add-Member -MemberType NoteProperty -Name seed_phase -Value 'preparation' -Force
        $seedEvidence|Add-Member -MemberType NoteProperty -Name seed_kinds -Value @($seedRecipe.seed_kinds) -Force
        $seedEvidence|Add-Member -MemberType NoteProperty -Name seed_cache_paths -Value @($seedRecipe.cache_paths) -Force
        # Mark only after the stopped profile has actually been copied.
        $seedCheckpoint=Join-Path $run ($seedRecipe.case_id+'-stopped')
        Copy-Item -LiteralPath $data -Destination $seedCheckpoint -Recurse
        $seedEvidence|Add-Member -MemberType NoteProperty -Name copied_after_process_exit -Value $true -Force
        Write-ReleaseCheckJson $seedEvidencePath $seedEvidence
        & python (Join-Path $scripts 'release_check_analysis.py') evidence $seedEvidencePath --jsonl (Join-Path $seedSession.directory 'perf_events.jsonl') --expected-pid $seedSession.pid --json-out (Join-Path $seedSession.directory 'seed-check.json')
        $seedExit=$LASTEXITCODE
        $cases.Add((Join-Path $seedSession.directory 'seed-check.json'))
        if($seedExit -ne 0){throw 'Normal seed cache/pin/index persistence was not proven.'}
    }
    $seed=Join-Path $run 'seed-perf-cached-stopped'
    $caseIds=@('static-foreground','static-background','video-pin-background','tray-close-while-loading','tray-close-after-loading','perf-cached','perf-uncached','multiwindow-image-foreground','multiwindow-list-foreground')
    if($IncludeFirstAi){$caseIds+='first-ai';$metadata.approval_scope+=' + isolated first AI'}
    foreach($id in $caseIds){
        Restore-ReleaseSeed $seed
        $overlay=if($id -eq 'first-ai'){$m.overlays.'static-foreground'}else{$m.overlays.$id}
        $session=Invoke-ReleaseSession $id $overlay ($id -notlike 'perf-*' -and $id -ne 'first-ai')
        if($null -ne $session.exit_result){break}
        $resultPath=Join-Path $session.directory 'case.json'
        if($id -like 'perf-*' -or $id -eq 'first-ai'){
            & python (Join-Path $scripts 'analyze_perf.py') (Join-Path $session.directory 'perf_events.jsonl') perf-smoke --case-id $id --expected-pid $session.pid --case-evidence (Join-Path $session.directory 'case-evidence.json') --fixture-manifest $fixtureManifest --json-out $resultPath
        }else{
            & python (Join-Path $scripts 'release_check_analysis.py') idle-case (Join-Path $session.directory 'perf_events.jsonl') --case-id $id --expected-pid $session.pid --sampler (Join-Path $session.directory 'sampler.json') --case-evidence (Join-Path $session.directory 'case-evidence.json') --json-out $resultPath
        }
        $verdictExit=$LASTEXITCODE
        if(-not (Test-Path -LiteralPath $resultPath)){throw "$id analysis did not produce evidence."}
        $cases.Add($resultPath)
        if(-not (Test-ReleaseCheckContinueAfterAnalysis $id $verdictExit -Analysis (Get-Content -LiteralPath $resultPath -Encoding UTF8 -Raw | ConvertFrom-Json))){break}
    }
}catch{
    $cases.Add((New-ReleaseCheckRunnerErrorResult $_))
}finally{
    try{Stop-OwnedReleaseProcess}catch{$cases.Add([ordered]@{case_id='cleanup';verdict='SKIPPED';exit_code=2;environment_errors=@($_.Exception.Message)})}
    if($script:activeDir){try{Save-ReleaseLogs $script:activeDir}catch{$cases.Add([ordered]@{case_id='archive';verdict='SKIPPED';exit_code=2;environment_errors=@($_.Exception.Message)})}}
    if($script:background){$script:background.Close();$script:background.Dispose()}
    $lock.Dispose()
}
$metadata.environment=@{os=$metadata.os;cpu=$metadata.cpu_names;gpu=$metadata.gpu_names;window_size=$metadata.window_size;dpi_by_case=$metadata.dpi_by_case;static_geometry=$metadata.static_geometry;geometry_preflight=$metadata.geometry_preflight;remote_session=$metadata['remote_session'];primary_screen=$metadata['primary_screen']}
Write-ReleaseCheckJson (Join-Path $run 'suite-input.json') @{metadata=$metadata;cases=@($cases.ToArray())}
& python (Join-Path $scripts 'release_check_analysis.py') summary (Join-Path $run 'suite-input.json') --json-out (Join-Path $run 'summary.json') --markdown-out (Join-Path $run 'release-record.md')
Write-Host "ReleaseChecks evidence: $run"
exit $LASTEXITCODE
