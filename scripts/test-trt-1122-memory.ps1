# In-memory regressions only. Never calls a real counter, GPU, executable, or runner.
[CmdletBinding()]
param()
$ErrorActionPreference='Stop'
Set-StrictMode -Version 2
$tokens=$null;$errors=$null
$ast=[Management.Automation.Language.Parser]::ParseFile((Join-Path $PSScriptRoot 'run-trt-1122-bench.ps1'),[ref]$tokens,[ref]$errors)
if($errors.Count){throw 'Wrapper syntax errors.'}
foreach($node in $ast.EndBlock.Statements){
    if($node -is [Management.Automation.Language.FunctionDefinitionAst] -and
        $node.Name -in @('Get-GpuSample','Get-MemoryCoverage','Invoke-MemoryCases','Clear-MemoryPeaks','Assert-MemorySharedIntegrity','Test-ExplicitIntegrity')){
        . ([scriptblock]::Create($node.Extent.Text))
    }
}
function Assert-True($Value,$Message){if(-not $Value){throw $Message}}
$stamp=[DateTime]::UtcNow
function Get-KitProcesses {
    foreach($processId in @(11,12)){
        [pscustomobject]@{pid=$processId;name=$(if($processId -eq 11){'bench_ai.exe'}else{'mimageviewer-core.exe'});
            path=('C:\fake-kit\artifacts\A\'+$processId);started_utc=$stamp.AddSeconds(-1).ToString('o')}
    }
}
$scenario='mixed'
function Get-Counter {
    [CmdletBinding()]
    param($Counter,$MaxSamples)
    if($scenario -eq 'failed'){throw 'simulated whole-read failure'}
    if($scenario -eq 'nonterminating'){
        $exception=New-Object InvalidOperationException 'simulated invalid sample warning'
        $record=New-Object Management.Automation.ErrorRecord $exception,'sample-invalid',([Management.Automation.ErrorCategory]::InvalidData),$null
        $PSCmdlet.WriteError($record)
    }
    [pscustomobject]@{Timestamp=$stamp;CounterSamples=@(
        [pscustomobject]@{InstanceName='pid_11_a';Status=0;CookedValue=100.0},
        [pscustomobject]@{InstanceName='pid_11_b';Status=0;CookedValue=50.0},
        [pscustomobject]@{InstanceName='pid_12_a';Status=0;CookedValue=200.0},
        [pscustomobject]@{InstanceName='pid_11_invalid';Status=1;CookedValue=999.0},
        [pscustomobject]@{InstanceName='pid_99_unrelated';Status=1;CookedValue=999.0},
        [pscustomobject]@{InstanceName='pid_12_nan';Status=0;CookedValue=[double]::NaN}
    )}
}
$mixed=Get-GpuSample
Assert-True (-not $mixed.read_failed -and $mixed.invalid_samples -eq 3) 'Invalid instances must be counted without failing the read.'
Assert-True ($mixed.rows.Count -eq 2 -and $mixed.total_bytes -eq 350) 'Valid instances or PID sums were lost.'
Assert-True (@($mixed.rows | Where-Object {$_.pid -eq 11})[0].bytes -eq 150) 'Multiple valid instances must sum per PID.'
$scenario='nonterminating';$partial=Get-GpuSample
Assert-True (-not $partial.read_failed -and $partial.total_bytes -eq 350 -and $partial.read_errors.Count -gt 0) 'Nonterminating errors discarded valid returned samples.'
$scenario='failed';$failed=Get-GpuSample
Assert-True ($failed.read_failed -and $failed.rows.Count -eq 0 -and $failed.read_errors[0] -like '*whole-read*') 'Whole-read failure was not retained/skipped.'
$stamp=$stamp.AddSeconds(1);$scenario='mixed';$next=Get-GpuSample
Assert-True ($next.total_bytes -eq 350) 'A failed read prevented the next read.'
$inv=[pscustomobject]@{started_utc=$stamp.AddSeconds(-2).ToString('o');finished_utc=$stamp.AddSeconds(2).ToString('o')}
$coverage=Get-MemoryCoverage @($failed,$mixed) $mixed.rows $inv 'mimageviewer-core.exe'
Assert-True ($coverage.valid_samples -eq 1 -and $coverage.failed_reads -eq 1 -and $coverage.quality -eq 'limited') 'Sparse read coverage was not marked limited.'
$noWorker=@($mixed.rows | Where-Object {$_.name -ne 'mimageviewer-core.exe'})
$coverage=Get-MemoryCoverage @($mixed) $noWorker $inv 'mimageviewer-core.exe'
Assert-True ($coverage.valid_samples -eq 0 -and $coverage.quality -eq 'unavailable') 'Parent samples must not qualify the worker.'
$validRows=@($mixed.rows)+@($next.rows)
$coverage=Get-MemoryCoverage @($mixed,$next) $validRows $inv 'mimageviewer-core.exe'
Assert-True ($coverage.valid_samples -eq 2 -and $coverage.complete_positive_reads -eq 0 -and $coverage.partial_positive_reads -eq 2 -and $coverage.quality -eq 'limited') 'Two consecutive partial positive reads were treated as complete.'
$unrelated=@($mixed,$next | ForEach-Object {[pscustomobject]@{timestamp_utc=$_.timestamp_utc;read_failed=$false;invalid_pids=@{99=8}}})
$coverage=Get-MemoryCoverage $unrelated $validRows $inv 'mimageviewer-core.exe'
Assert-True ($coverage.valid_samples -eq 2 -and $coverage.complete_positive_reads -eq 2 -and $coverage.partial_positive_reads -eq 0 -and $coverage.quality -eq 'sampled') 'Unrelated invalid PID reduced target coverage.'
$coverage=Get-MemoryCoverage ($unrelated+@($failed,$failed,$failed)) $validRows $inv 'mimageviewer-core.exe'
Assert-True ($coverage.quality -eq 'limited') 'Mostly failed reads were not marked limited.'
$case=@{peak_total_bytes=100;process_peaks=@(1);runs=@(@{peak_total_bytes=100})}
Clear-MemoryPeaks $case
Assert-True ($null -eq $case.peak_total_bytes -and $case.process_peaks.Count -eq 0 -and $null -eq $case.runs[0].peak_total_bytes) 'Failed-case peaks survived.'
$ResultsRoot='C:\fake-results';$calls=New-Object Collections.ArrayList;$failures=New-Object Collections.ArrayList
$integrity='good';$kitComparisonValid=$true;$runnerPhase='complete'
function Assert-RealPath($Path){}
function Test-Path {
    param($LiteralPath,$PathType)
    if($LiteralPath -like '*integrity-failure.json'){return $integrity -eq 'marker'}
    if($integrity -eq 'missing-invocation' -and $PathType -eq 'Leaf'){return $false}
    return $true
}
function Get-ChildItem {param($LiteralPath,[switch]$Directory) if($integrity -ne 'no-records'){[pscustomobject]@{FullName=(Join-Path $LiteralPath 'run-A')}}}
function Read-Json($Path){
    if($integrity -eq 'unreadable'){throw 'simulated unreadable invocation'}
    if($integrity -eq 'malformed'){return ('{bad json' | ConvertFrom-Json)}
    if($integrity -eq 'null'){return $null}
    if($integrity -eq 'missing-flag'){return [pscustomobject]@{}}
    [pscustomobject]@{shared_assets_unchanged=($integrity -ne 'corrupt')}
}
function Invoke-MemoryRun($Arguments,$Backend,$Model){
    [void]$calls.Add($Backend+'/'+$Model)
    $Arguments.RunState.phase=$runnerPhase
    Assert-True ($Arguments.Rounds -eq 1 -and $Arguments.Warmup -eq 0 -and $Arguments.Runs -eq 1) 'Memory invocation changed.'
    if($calls.Count -eq 1){throw 'simulated first-case failure'}
}
Invoke-MemoryCases @{KitPath='C:\fake-kit'} 'C:\fake-image.png'
Assert-True ($calls.Count -eq 4 -and $failures.Count -eq 1 -and $calls[3] -eq 'directml/nomosuni_2x') 'A failed memory case stopped later cases.'
Assert-True $kitComparisonValid 'Ordinary sampling failure invalidated shared assets.'
foreach($state in @('marker','corrupt','missing-invocation','unreadable','malformed','null','missing-flag','no-records')){
    $integrity=$state;$calls=New-Object Collections.ArrayList;$failures=New-Object Collections.ArrayList;$kitComparisonValid=$true
    Invoke-MemoryCases @{KitPath='C:\fake-kit'} 'C:\fake-image.png'
    Assert-True ($calls.Count -eq 1 -and -not $kitComparisonValid) ('Unsafe kit reused: '+$state)
    Assert-True (@($failures | Where-Object {$_ -like 'Stopped remaining memory cases:*'}).Count -eq 1) 'Integrity stop reason missing.'
}
# A pre-result kit mismatch must invalidate prior timing; an AC failure must not.
foreach($phase in @('kit_check','before_shared_use','entry','shared_use','shared_failed')){
    $runnerPhase=$phase;$integrity='good';$calls=New-Object Collections.ArrayList;$failures=New-Object Collections.ArrayList;$kitComparisonValid=$true
    Invoke-MemoryCases @{KitPath='C:\fake-kit'} 'C:\fake-image.png'
    Assert-True ($calls.Count -eq 1 -and $failures.Count -gt 0) ('Preflight failure did not stop memory cases: '+$phase)
    Assert-True ($kitComparisonValid -eq ($phase -eq 'before_shared_use')) ('Wrong prior timing validity for phase: '+$phase)
}
# Verify the runner actually publishes each phase at the relevant failure boundary.
$runnerSource=Get-Content -LiteralPath (Join-Path $PSScriptRoot 'run-upscale-bench-ab.ps1') -Raw -Encoding UTF8
$phaseStart=$runnerSource.IndexOf('if($null -ne $RunState){$RunState.phase=''kit_check''}')
$phaseEnd=$runnerSource.IndexOf('$manifest=Get-Content', $phaseStart)
Assert-True ($phaseStart -ge 0 -and $phaseEnd -gt $phaseStart) 'Runner kit-check phase boundary missing.'
$kitCheck=[scriptblock]::Create($runnerSource.Substring($phaseStart,$phaseEnd-$phaseStart))
function Assert-NoReparse($Path){}
function Get-Content {param($LiteralPath,[switch]$Raw,$Encoding) 'expected-hash'}
function Get-FileHash {param($LiteralPath,$Algorithm) [pscustomobject]@{Hash='mismatching-hash'}}
$RunState=@{};$KitPath='C:\fake-kit';$caught=$false
try{. $kitCheck}catch{$caught=$true}
Assert-True ($caught -and $RunState.phase -eq 'kit_check') 'Kit mismatch did not publish the failed kit-check phase.'
$envStart=$runnerSource.IndexOf('$environment=Get-EnvironmentRecord')
$envEnd=$runnerSource.IndexOf('$inputs=@()', $envStart)
Assert-True ($envStart -ge 0 -and $envEnd -gt $envStart) 'Runner environment phase boundary missing.'
$phaseLine='if($null -ne $RunState){$RunState.phase=''before_shared_use''}'
$phaseStart=$runnerSource.IndexOf($phaseLine)
Assert-True ($phaseStart -ge 0 -and $phaseStart -lt $envStart) 'Before-shared-use phase must precede environment collection.'
$envCheck=[scriptblock]::Create($runnerSource.Substring($phaseStart,$phaseLine.Length)+"`n"+$runnerSource.Substring($envStart,$envEnd-$envStart))
function Get-EnvironmentRecord {@{ac_line='offline'}}
function Write-Json($Path,$Value){}
$RunState=@{};$MachineRole='sub-pc2';$ResultsPath='C:\fake-results';$caught=$false
try{. $envCheck}catch{$caught=$true}
Assert-True ($caught -and $RunState.phase -eq 'before_shared_use') 'AC failure did not preserve the before-shared-use phase.'
# Exercise the production shortage branch without starting Invoke-MemoryRun.
$branch=@($ast.FindAll({param($n) $n -is [Management.Automation.Language.IfStatementAst] -and $n.Extent.Text.StartsWith('if(-not $coverage.valid_samples)')},$true))
Assert-True ($branch.Count -eq 1) 'Missing/ambiguous shortage branch.'
$coverage=@{valid_samples=0};$required='mimageviewer-core.exe';$run=@{path='C:\fake-results\run-B'}
$case=@{first_read_error='unrelated warning during A';diagnostics=@()};$failure=$null
. ([scriptblock]::Create($branch[0].Extent.Text))
Assert-True ($failure -like '*No positive Dedicated Usage sample*run-B' -and $failure -notlike '*unrelated warning*') 'Shortage cause replaced by earlier diagnostic.'
Assert-True ($case.first_read_error -eq 'unrelated warning during A') 'Earlier diagnostic lost.'
Write-Output 'PASS: invalid/partial reads, complete coverage, shortage cause, ordinary-failure continuation, and shared-integrity stop.'
