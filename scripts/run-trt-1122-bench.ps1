# Run from outside the immutable kit. Windows PowerShell 5.1, ASCII source.
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$KitPath,
    [Parameter(Mandatory=$true)][string]$ResultsRoot,
    [Parameter(Mandatory=$true)][ValidateSet('sub-pc','sub-pc2')][string]$MachineRole,
    [Parameter(Mandatory=$true)][ValidateNotNullOrEmpty()][string]$Observer,
    [Parameter(Mandatory=$true)][ValidateNotNullOrEmpty()][string]$EnvironmentNote
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version 2
$utf8=New-Object Text.UTF8Encoding($false)
function Write-Json($Path,$Value){
    [IO.File]::WriteAllText($Path,(ConvertTo-Json -InputObject $Value -Depth 40),$utf8)
}
function Read-Json($Path){Get-Content -LiteralPath $Path -Raw -Encoding UTF8 | ConvertFrom-Json}
function Assert-RealPath($Path){
    $cursor=[IO.Path]::GetFullPath($Path)
    while($cursor){
        if(Test-Path -LiteralPath $cursor){
            if((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint){throw "Reparse point refused: $cursor"}
        }
        $parent=Split-Path -Parent $cursor
        if($parent -eq $cursor){break};$cursor=$parent
    }
}
function Within($Path,$Root){
    $p=[IO.Path]::GetFullPath($Path).TrimEnd('\','/')
    $r=[IO.Path]::GetFullPath($Root).TrimEnd('\','/')
    $p.Equals($r,[StringComparison]::OrdinalIgnoreCase) -or $p.StartsWith($r+'\',[StringComparison]::OrdinalIgnoreCase)
}
function Get-KitProcesses {
    foreach($p in @(Get-Process -Name bench_ai,mimageviewer-core -ErrorAction SilentlyContinue)){
        try{
            $path=$p.Path
            if(-not $path){if(-not $p.HasExited){throw "Cannot identify executable path for PID $($p.Id)"};continue}
            if((Within $path $KitPath) -and ([IO.Path]::GetFileName($path) -in @('bench_ai.exe','mimageviewer-core.exe'))){
                Assert-RealPath $path
                [pscustomobject]@{pid=$p.Id;name=[IO.Path]::GetFileName($path);path=$path;started_utc=$p.StartTime.ToUniversalTime().ToString('o')}
            }
        }catch{if(-not $p.HasExited){throw}}
        finally{$p.Dispose()}
    }
}
function Get-GpuSample {
    # Bracket the counter read to reject PID reuse and processes that disappeared.
    $before=@{};foreach($p in @(Get-KitProcesses)){$before[$p.pid]=$p}
    $readErrors=@();$sets=@()
    try{$sets=@(Get-Counter -Counter '\GPU Process Memory(*)\Dedicated Usage' -MaxSamples 1 -ErrorAction SilentlyContinue -ErrorVariable +readErrors)}
    catch{$readErrors+= $_}
    $messages=@($readErrors | ForEach-Object {$_.ToString()})
    if(-not $sets.Count){
        if(-not $messages.Count){$messages=@('GPU memory counter returned no sample set.')}
        return [pscustomobject]@{timestamp_utc=[DateTime]::UtcNow.ToString('o');rows=@();total_bytes=0;invalid_samples=0;invalid_pids=@{};read_failed=$true;read_errors=$messages}
    }
    $counter=$sets[0];$totals=@{};$invalid=0;$invalidPids=@{}
    foreach($s in $counter.CounterSamples){
        $bad=$s.Status -ne 0
        if(-not $bad){$bad=[double]::IsNaN($s.CookedValue) -or [double]::IsInfinity($s.CookedValue) -or $s.CookedValue -lt 0}
        if($bad){$invalid++}
        if($s.InstanceName -match '^pid_(\d+)_'){
            $processId=[int]$Matches[1]
            if($bad){
                if(-not $invalidPids.ContainsKey($processId)){$invalidPids[$processId]=0};$invalidPids[$processId]++
                continue
            }
            if($before.ContainsKey($processId)){
                if(-not $totals.ContainsKey($processId)){$totals[$processId]=[double]0}
                $totals[$processId]+=[double]$s.CookedValue
            }
        }
    }
    $rows=@();$total=[double]0
    foreach($p in @(Get-KitProcesses)){
        if($before.ContainsKey($p.pid) -and $before[$p.pid].started_utc -eq $p.started_utc -and $totals.ContainsKey($p.pid)){
            $bytes=$totals[$p.pid]
            $rows+= [pscustomobject]@{timestamp_utc=$counter.Timestamp.ToUniversalTime().ToString('o');pid=$p.pid;name=$p.name;bytes=$bytes;path=$p.path;started_utc=$p.started_utc}
            $total+=$bytes
        }
    }
    [pscustomobject]@{timestamp_utc=$counter.Timestamp.ToUniversalTime().ToString('o');rows=$rows;total_bytes=$total;invalid_samples=$invalid;invalid_pids=$invalidPids;read_failed=(@($counter.CounterSamples).Count -eq 0);read_errors=$messages}
}
function Get-MemoryCoverage($Reads,$Rows,$Invocation,$Required){
    $readsInRun=@($Reads | Where-Object {$_.timestamp_utc -ge $Invocation.started_utc -and $_.timestamp_utc -le $Invocation.finished_utc})
    $valid=@($Rows | Where-Object {$_.name -eq $Required -and $_.bytes -gt 0})
    $failed=@($readsInRun | Where-Object {$_.read_failed}).Count
    # Unrelated invalid instances do not lower this run's coverage classification.
    $pids=@($Rows | Where-Object {$_.name -eq $Required} | Select-Object -ExpandProperty pid -Unique)
    $affected=0;$completePositive=0;$partialPositive=0
    foreach($read in $readsInRun){
        if($read.read_failed){continue}
        $hasMissing=$false
        foreach($processId in $pids){if($read.invalid_pids.ContainsKey([int]$processId)){$hasMissing=$true;break}}
        if($hasMissing){$affected++}
        if(@($valid | Where-Object {$_.timestamp_utc -eq $read.timestamp_utc}).Count){
            if($hasMissing){$partialPositive++}else{$completePositive++}
        }
    }
    [ordered]@{valid_samples=$valid.Count;read_attempts=$readsInRun.Count;failed_reads=$failed;affected_reads=$affected;
        complete_positive_reads=$completePositive;partial_positive_reads=$partialPositive;
        quality=$(if(-not $valid.Count){'unavailable'}elseif($completePositive -lt 2 -or $failed+$affected -gt $completePositive){'limited'}else{'sampled'})}
}
function Assert-MemorySharedIntegrity($Root,$RunState){
    if($null -eq $RunState -or -not $RunState.ContainsKey('phase')){throw 'Runner phase unavailable; shared assets are unverified. Rebuild the kit with the updated runner.'}
    if($RunState.phase -eq 'before_shared_use'){return 'stop_before_shared_use'}
    if($RunState.phase -notin @('between_runs','complete')){throw "Shared assets failed/unverified at runner phase: $($RunState.phase)"}
    Assert-RealPath $Root
    if(Test-Path -LiteralPath (Join-Path $Root 'integrity-failure.json')){throw "Shared asset integrity failure: $Root"}
    $dirs=@(Get-ChildItem -LiteralPath $Root -Directory)
    if(-not $dirs.Count){throw "Shared asset verification unavailable: no run records in $Root"}
    foreach($dir in $dirs){
        $path=Join-Path $dir.FullName 'invocation.json';Assert-RealPath $path
        if(-not (Test-Path -LiteralPath $path -PathType Leaf)){throw "Shared asset verification unavailable: $path"}
        $inv=Read-Json $path
        if($null -eq $inv -or -not (Test-ExplicitIntegrity $inv)){throw "Shared asset verification failed/unavailable: $path"}
    }
}
function Invoke-MemoryCases($BaseArguments,$Image){
    foreach($backend in @('tensorrt','directml')){foreach($model in @('realesr_general_v3','nomosuni_2x')){
        $a=$BaseArguments.Clone();$a.ResultsPath=Join-Path $ResultsRoot ('vram\'+$backend+'-'+$model)
        $a.RunState=@{}
        $a.Models=@($model);$a.Backends=@($backend);$a.Images=@($Image);$a.Rounds=1;$a.Warmup=0;$a.Runs=1
        try{Invoke-MemoryRun $a $backend $model}catch{[void]$failures.Add($backend+'/'+$model+': '+$_.Exception.Message)}
        try{
            $action=Assert-MemorySharedIntegrity $a.ResultsPath $a.RunState
            if($action -eq 'stop_before_shared_use'){
                [void]$failures.Add('Stopped remaining memory cases: runner preflight/environment check failed before shared assets were used; verified timing is retained.')
                return
            }
        }catch{
            $script:kitComparisonValid=$false
            [void]$failures.Add('Stopped remaining memory cases: '+$_.Exception.Message)
            return
        }
    }}
}
function Invoke-MemoryRun($Arguments,$Backend,$Model){
    $case=[ordered]@{backend=$Backend;model=$Model;status='pending';error=$null;diagnostics=@();first_read_error=$null;invalid_samples=0;failed_reads=0;counter_error_reads=0;sample_count=0;matched_samples=0;peak_total_bytes=$null;process_peaks=@();runs=@();csv=$Backend+'-'+$Model+'-samples.csv'}
    [void]$memory.Add($case)
    $case['runner_state']=$Arguments.RunState
    $writer=New-Object IO.StreamWriter (Join-Path $ResultsRoot $case.csv),$false,$utf8
    $writer.WriteLine('"timestamp_utc","pid","name","bytes","path","started_utc","invocation"')
    $samples=New-Object Collections.ArrayList
    $reads=New-Object Collections.ArrayList
    $peaks=@{};$ps=[PowerShell]::Create();$async=$null;$failure=$null
    try{
        $null=$ps.AddScript('param($runner,$arguments) $ErrorActionPreference="Stop"; & $runner @arguments').AddArgument($runner).AddArgument($Arguments)
        $async=$ps.BeginInvoke()
        $clock=[Diagnostics.Stopwatch]::StartNew()
        while(-not $async.IsCompleted){
            $start=$clock.ElapsedMilliseconds
            $case.sample_count++
            try{
                $sample=Get-GpuSample
                [void]$reads.Add($sample)
                $case.invalid_samples+=$sample.invalid_samples
                if($sample.read_failed){$case.failed_reads++}
                if(@($sample.read_errors).Count){
                    $case.counter_error_reads++
                    if(-not $case.first_read_error){$case.first_read_error=$sample.read_errors -join '; '}
                }
                if(@($sample.rows).Count){
                    $case.matched_samples++
                }
                foreach($row in $sample.rows){
                    $row | Add-Member -NotePropertyName invocation -NotePropertyValue ''
                    [void]$samples.Add($row)
                }
            }catch{
                $case.failed_reads++
                $message='GPU counter/process sampling failed: '+$_.Exception.Message
                if(-not $case.first_read_error){$case.first_read_error=$message}
                [void]$reads.Add([pscustomobject]@{timestamp_utc=[DateTime]::UtcNow.ToString('o');read_failed=$true;invalid_pids=@{}})
            }
            $delay=250-($clock.ElapsedMilliseconds-$start)
            if($delay -gt 0){Start-Sleep -Milliseconds $delay}
        }
        try{$null=$ps.EndInvoke($async);if($ps.HadErrors){throw ($ps.Streams.Error | Out-String)}}catch{
            if(-not $failure){$failure=$_.Exception.Message}else{$case.diagnostics+=$_.Exception.Message}
        }
        foreach($run in @(Get-RunInventory $Arguments.ResultsPath @($Backend) @($Model) 1)){
            $inv=Read-Json (Join-Path $run.path 'invocation.json')
            $null=Read-Json (Join-Path $run.path 'bench.json')
            $required='bench_ai.exe';if($Backend -eq 'tensorrt'){$required='mimageviewer-core.exe'}
            $rows=@($samples | Where-Object {
                $_.started_utc -ge $inv.started_utc -and $_.timestamp_utc -le $inv.finished_utc -and
                $_.path -ieq (Join-Path $KitPath ('artifacts\'+$run.artifact+'\'+$_.name))
            })
            foreach($row in $rows){$row.invocation=$run.path}
            $coverage=Get-MemoryCoverage @($reads.ToArray()) $rows $inv $required
            $peak=$null
            foreach($s in @($rows | Group-Object timestamp_utc)){
                $total=($s.Group | Measure-Object bytes -Sum).Sum
                if($null -eq $peak -or $total -gt $peak){$peak=$total}
            }
            $case.runs+= [ordered]@{invocation=$run.path;artifact=$run.artifact;required_process=$required;valid_samples=$coverage.valid_samples;read_attempts=$coverage.read_attempts;failed_reads=$coverage.failed_reads;affected_reads=$coverage.affected_reads;complete_positive_reads=$coverage.complete_positive_reads;partial_positive_reads=$coverage.partial_positive_reads;quality=$coverage.quality;peak_total_bytes=$peak}
            if(-not $coverage.valid_samples){
                $message="No positive Dedicated Usage sample for $required in $($run.path)"
                $case.diagnostics+=$message
                if(-not $failure){$failure=$message}
            }
            if($null -ne $peak -and ($null -eq $case.peak_total_bytes -or $peak -gt $case.peak_total_bytes)){$case.peak_total_bytes=$peak}
            foreach($row in $rows){
                $key=[string]$row.pid+'|'+$row.started_utc
                if(-not $peaks.ContainsKey($key) -or $row.bytes -gt $peaks[$key].bytes){$peaks[$key]=$row}
            }
        }
        if($failure){throw $failure}
        $case.status='complete'
    }catch{
        $case.status='failed';$case.error=$_.Exception.Message
        if($failure){$case.error=$failure;if($_.Exception.Message -ne $failure){$case.diagnostics+=$_.Exception.Message}}
        throw $case.error
    }
    finally{
        $case.process_peaks=@($peaks.Values | Sort-Object pid,started_utc)
        if($case.status -ne 'complete'){Clear-MemoryPeaks $case}
        foreach($row in $samples){$writer.WriteLine(($row | ConvertTo-Csv -NoTypeInformation | Select-Object -Skip 1))}
        $writer.Dispose();$ps.Dispose()
        Write-Json (Join-Path $ResultsRoot ($Backend+'-'+$Model+'-memory.json')) $case
    }
}
function Clear-MemoryPeaks($Case){
    $Case.peak_total_bytes=$null;$Case.process_peaks=@()
    foreach($r in $Case.runs){$r.peak_total_bytes=$null}
}
function Get-RunInventory($Root,$Backends,$Models,$Rounds){
    $expectedRuns=@{};$sequence=0
    foreach($b in $Backends){foreach($m in $Models){for($r=1;$r -le $Rounds;$r++){foreach($label in @('A','B')){
        $sequence++;$name='{0:D4}-{1}-{2}-full-r{3}-{4}' -f $sequence,$b,$m,$r,$label
        $expectedRuns[$name]=[pscustomobject]@{path=(Join-Path $Root $name);backend=$b;model=$m;round=$r;artifact=$label;sequence=$sequence}
    }}}}
    Assert-RealPath $Root
    if(-not (Test-Path -LiteralPath $Root -PathType Container)){throw "Benchmark case not started / result directory absent: $Root"}
    $dirs=@(Get-ChildItem -LiteralPath $Root -Directory)
    if($dirs.Count -ne $expectedRuns.Count){throw "Run count mismatch: $Root (expected $($expectedRuns.Count))"}
    foreach($dir in $dirs){
        Assert-RealPath $dir.FullName
        if(-not $expectedRuns.ContainsKey($dir.Name)){throw "Unexpected/duplicate run: $($dir.FullName)"}
        $e=$expectedRuns[$dir.Name]
        foreach($file in @('invocation.json','bench.json')){
            $p=Join-Path $dir.FullName $file;Assert-RealPath $p
            if(-not (Test-Path -LiteralPath $p -PathType Leaf)){throw "Missing $p"}
        }
        $inv=Read-Json (Join-Path $dir.FullName 'invocation.json')
        if($inv.backend -cne $e.backend -or $inv.model -cne $e.model -or $inv.round -ne $e.round -or
            $inv.artifact -cne $e.artifact -or $inv.sequence -ne $e.sequence -or $inv.route -cne 'full'){
            throw "Invocation identity mismatch/duplicate: $($dir.FullName)"
        }
    }
    $expectedRuns.Values | Sort-Object sequence
}
function Get-RunEvidence($Invocation,$Bench){
    $issues=New-Object Collections.ArrayList;$hits=New-Object Collections.ArrayList
    $data=[IO.Path]::GetFullPath($Invocation.data_dir)
    if(-not (Within $data $ResultsRoot)){throw 'Data directory escapes results.'}
    Assert-RealPath $data
    $logs=Join-Path $data 'logs\v2';Assert-RealPath $logs
    $requiredLogs=@('mimageviewer.log')
    $needsWorker=$Invocation.backend -eq 'tensorrt' -and -not $Bench.legacy_direct_trt
    if($needsWorker){$requiredLogs+='trt-worker.log'}
    foreach($name in $requiredLogs){
        $p=Join-Path $logs $name;Assert-RealPath $p
        if(-not (Test-Path -LiteralPath $p -PathType Leaf) -or -not ([string](Get-Content -LiteralPath $p -Raw -Encoding UTF8)).Trim()){
            [void]$issues.Add('Missing/empty required log: '+$p);continue
        }
        if($needsWorker -and $name -eq 'trt-worker.log'){
            $pattern='\[TRT-worker\] LoadModel '+[regex]::Escape($Invocation.model)+':\s*[0-9]'
            if(-not (Select-String -LiteralPath $p -Pattern $pattern -Encoding UTF8)){[void]$issues.Add('Worker has no LoadModel record for '+$Invocation.model)}
        }
    }
    if(-not (Test-Path -LiteralPath $logs)){[void]$issues.Add('Missing data/logs/v2; backend fallback cannot be checked.')}
    else{
        $queue=New-Object 'Collections.Generic.Queue[string]';$queue.Enqueue($logs);$files=0
        while($queue.Count){foreach($f in Get-ChildItem -LiteralPath ($queue.Dequeue()) -Force){
            Assert-RealPath $f.FullName
            if($f.PSIsContainer){$queue.Enqueue($f.FullName);continue}
            $files++;$lineNo=0
            foreach($line in Get-Content -LiteralPath $f.FullName -Encoding UTF8){
                $lineNo++
                if(Test-FallbackLine $line){[void]$hits.Add([ordered]@{file=$f.FullName;line=$lineNo;text=$line})}
            }
        }}
        if(-not $files){[void]$issues.Add('Empty data/logs/v2; backend fallback cannot be checked.')}
    }
    if($hits.Count){[void]$issues.Add('Provider registration failure or CPU fallback found in logs.')}
    $expectedEngines=@{}
    foreach($f in $manifest.files){
        if($f.path -like 'template-data\tensorrt-engines\*'){$expectedEngines[$f.path.Substring(31)]=$f.sha256}
    }
    $actual=@{};$cache=$Bench.environment.engine_cache
    $cacheRoot=([string]$cache.path).Replace('\\?\','').TrimEnd('\','/')
    if(-not $cacheRoot -or -not (Within $cacheRoot $data)){[void]$issues.Add('Engine cache path escapes run data.')}
    foreach($f in $cache.files){
        $p=([string]$f.path).Replace('\\?\','')
        if(-not $cacheRoot -or -not (Within $p $cacheRoot)){[void]$issues.Add('Engine identity escapes cache.');continue}
        $relative=$p.Substring($cacheRoot.Length+1)
        if($actual.ContainsKey($relative)){[void]$issues.Add('Duplicate engine identity: '+$relative)}
        $actual[$relative]=$f.sha256
        if(-not $f.sha256 -or -not $expectedEngines.ContainsKey($relative) -or $expectedEngines[$relative] -ine $f.sha256){[void]$issues.Add('Engine added/changed/unreadable: '+$relative)}
    }
    foreach($key in $expectedEngines.Keys){if(-not $actual.ContainsKey($key)){[void]$issues.Add('Engine missing: '+$key)}}
    [pscustomobject]@{valid=($issues.Count -eq 0);issues=@($issues.ToArray());log_hits=@($hits.ToArray());engine_cache_files=@($cache.files)}
}
function Test-FallbackLine($Line){
    # runtime.rs, directml.rs and ort 2.0.0-rc.15/src/ep/mod.rs.
    $Line -match 'TensorRT/CUDA EP registration failed|DirectML Selected\([^)]*\) registration/session initialization failed|DirectML GPU selection unavailable, using ORT default|DirectML session initialized: route=Cpu|ORT default failed, falling back to CPU|No execution providers from .+ registered successfully; may fall back to CPU|An error occurred when attempting to register .(TensorrtExecutionProvider|CUDAExecutionProvider|DmlExecutionProvider).'
}
function Test-ExplicitIntegrity($Invocation){
    $p=$Invocation.PSObject.Properties['shared_assets_unchanged']
    $null -ne $p -and $p.Value -is [bool] -and $p.Value -eq $true
}
function Get-RealFiles($Root){
    Assert-RealPath $Root
    $queue=New-Object 'Collections.Generic.Queue[string]';$queue.Enqueue($Root)
    while($queue.Count){foreach($item in Get-ChildItem -LiteralPath ($queue.Dequeue()) -Force){
        Assert-RealPath $item.FullName
        if($item.PSIsContainer){$queue.Enqueue($item.FullName)}else{$item}
    }}
}
function Get-RegistrationEvidence($Text,$Model,$Data){
    $placements=@($Text -split '\r?\n' | Where-Object {$_ -match 'All nodes placed on \['})
    $allTrt=$placements.Count -gt 0 -and @($placements | Where-Object {$_ -notmatch 'All nodes placed on \[TensorrtExecutionProvider\]'}).Count -eq 0
    $engineLines=@();$expectedFiles=@($manifest.files | Where-Object {$_.path -like ('template-data\tensorrt-engines\'+$Model+'\*.engine')})
    $loaded=$expectedFiles.Count -gt 0
    foreach($f in $expectedFiles){
        $engine=Join-Path $Data $f.path.Substring(14)
        $pattern='\[TensorRT EP\] DeSerialized '+[regex]::Escape($engine)+'\s*$'
        $hits=@($Text -split '\r?\n' | Where-Object {$_.Replace('\\?\','') -match $pattern})
        if(-not $hits.Count){$loaded=$false};$engineLines+=$hits
    }
    [pscustomobject]@{valid=($allTrt -and $loaded);placement_lines=$placements;engine_load_lines=$engineLines;expected_engines=@($expectedFiles.path)}
}
function Invoke-RegistrationGate($Model){
    $path=Join-Path $ResultsRoot ('registration\'+$Model)
    New-Item -ItemType Directory -Path $path | Out-Null
    $data=Join-Path $path 'data';$linked=$null
    $record=[ordered]@{model=$Model;status='pending';error=$null;exit_code=$null;diagnostics=$null;evidence=$null;shared_assets_unchanged=$null}
    $invocation=[ordered]@{exe=(Join-Path $KitPath 'artifacts\A\bench_ai.exe');arguments=@();data_dir=$data;backend='tensorrt';model=$Model;exit_code=$null;shared_assets_unchanged=$null}
    [void]$registration.Add($record)
    try{
        $linked=Initialize-RunData (Join-Path $KitPath 'template-data') $data $listed
        $exe=Join-Path $KitPath 'artifacts\A\bench_ai.exe'
        $argsGate=@('--data-dir',$data,'--json',(Join-Path $path 'bench.json'),'--backend','tensorrt','--legacy-direct-trt','--ort-verbose','--models',$Model,'--image',$hd[0],'--warmup','0','--runs','1')
        $invocation.arguments=$argsGate
        Write-Json (Join-Path $path 'invocation.json') $invocation
        $start=New-Object Diagnostics.ProcessStartInfo
        $start.FileName=$exe;$start.Arguments=($argsGate | ForEach-Object {Quote-NativeArgument $_}) -join ' '
        $start.WorkingDirectory=Split-Path -Parent $exe;$start.UseShellExecute=$false;$start.CreateNoWindow=$true
        $start.RedirectStandardOutput=$true;$start.RedirectStandardError=$true
        $start.StandardOutputEncoding=$utf8;$start.StandardErrorEncoding=$utf8
        $process=New-Object Diagnostics.Process;$process.StartInfo=$start
        try{
            if(-not $process.Start()){throw 'Registration bench did not start.'}
            $stdout=$process.StandardOutput.ReadToEndAsync();$stderr=$process.StandardError.ReadToEndAsync()
            $process.WaitForExit();$record.exit_code=$process.ExitCode
            [IO.File]::WriteAllText((Join-Path $path 'stdout.log'),$stdout.Result,$utf8)
            [IO.File]::WriteAllText((Join-Path $path 'stderr.log'),$stderr.Result,$utf8)
        }finally{$process.Dispose()}
        if($record.exit_code -ne 0){throw 'Registration bench failed; see stdout/stderr logs.'}
        $bench=Read-Json (Join-Path $path 'bench.json')
        if($bench.schema_version -ne 2 -or -not $bench.legacy_direct_trt -or $bench.backend -ne 'tensorrt' -or @($bench.errors).Count -or @($bench.records).Count -ne 1 -or $bench.records[0].error -or $bench.records[0].output_mismatch){throw 'Invalid registration bench result.'}
        $r=$bench.records[0]
        if($r.model -ne $Model -or $r.image_w -ne 1920 -or $r.image_h -ne 1080 -or @($r.run_records).Count -ne 1 -or @($r.warmup_records).Count -ne 0){throw 'Registration bench did not perform the expected single model/image/run.'}
        $record.diagnostics=Get-RegistrationEvidence $stderr.Result $Model $data
        if(-not $record.diagnostics.valid){throw 'Registration gate lacks all-node TensorRT placement or expected engine deserialization evidence.'}
        $inv=[pscustomobject]@{data_dir=$data;backend='tensorrt';model=$Model}
        $record.evidence=Get-RunEvidence $inv $bench
        if(-not $record.evidence.valid){throw ($record.evidence.issues -join '; ')}
        # Rehash the real directory after process exit as well as checking bench JSON.
        $bench.environment.engine_cache.files=@(Get-RealFiles (Join-Path $data 'tensorrt-engines') | ForEach-Object {
            [pscustomobject]@{path=$_.FullName;sha256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash}
        })
        $record.evidence=Get-RunEvidence $inv $bench
        if(-not $record.evidence.valid){throw ($record.evidence.issues -join '; ')}
        $record.status='complete'
    }catch{$record.status='failed';$record.error=$_.Exception.Message;throw}
    finally{
        if($null -ne $linked){
            $check=Test-SharedAssets $linked
            Write-Json (Join-Path $path 'shared-assets-check.json') $check
            $record.shared_assets_unchanged=$check.unchanged
            if(-not $check.unchanged){$record.status='failed';$record.error='Registration shared assets changed.'}
        }
        $invocation.exit_code=$record.exit_code;$invocation.shared_assets_unchanged=$record.shared_assets_unchanged
        Write-Json (Join-Path $path 'invocation.json') $invocation
        Write-Json (Join-Path $path 'registration.json') $record
    }
    if($record.status -ne 'complete'){throw $record.error}
}
function Stats($Values){
    $v=@($Values | Sort-Object);if(-not $v.Count){return $null}
    $mid=[int][Math]::Floor($v.Count/2)
    $median=$v[$mid];if($v.Count%2 -eq 0){$median=($v[$mid-1]+$v[$mid])/2}
    [ordered]@{count=$v.Count;median_ms=$median;min_ms=$v[0];max_ms=$v[-1]}
}
function Cell($Value){([string]$Value).Replace('|','\|').Replace("`r",' ').Replace("`n",' ')}

# Validate before creating the result directory or evaluating any kit code.
foreach($path in @($KitPath,$ResultsRoot,$PSScriptRoot)){
    if($path -notmatch '^[A-Za-z]:[\\/]'){throw 'Use absolute local drive paths.'}
    Assert-RealPath $path
    if(Within $path $env:APPDATA){throw 'Paths inside APPDATA are refused.'}
}
$KitPath=[IO.Path]::GetFullPath($KitPath).TrimEnd('\','/')
$ResultsRoot=[IO.Path]::GetFullPath($ResultsRoot).TrimEnd('\','/')
if((Within $ResultsRoot $KitPath) -or (Within $KitPath $ResultsRoot) -or (Within $PSScriptRoot $KitPath)){
    throw 'ResultsRoot must not overlap the kit; keep this wrapper outside the kit.'
}
if(Test-Path -LiteralPath $ResultsRoot){throw "ResultsRoot already exists: $ResultsRoot"}
$manifestPath=Join-Path $KitPath 'kit-manifest.json';$hashPath=Join-Path $KitPath 'kit-manifest.sha256'
Assert-RealPath $manifestPath;Assert-RealPath $hashPath
$expected=(Get-Content -LiteralPath $hashPath -Raw -Encoding UTF8).Trim()
if((Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash -ine $expected){throw 'Kit manifest hash mismatch.'}
$manifest=Read-Json $manifestPath
if($manifest.schema_version -ne 1){throw 'Unsupported kit manifest.'}
$listed=@{}
foreach($f in $manifest.files){
    if([IO.Path]::IsPathRooted($f.path) -or $f.path -match '(^|[\\/])\.\.([\\/]|$)'){throw 'Unsafe manifest path.'}
    $path=[IO.Path]::GetFullPath((Join-Path $KitPath $f.path));Assert-RealPath $path
    if(-not (Within $path $KitPath)){throw 'Manifest path escapes kit.'}
    $item=Get-Item -LiteralPath $path -Force
    if($item.PSIsContainer -or $item.Length -ne $f.bytes -or (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ine $f.sha256){throw "Kit file mismatch: $path"}
    $listed[$path]=$f
}
foreach($tree in @('artifacts','template-data','images')){
    foreach($file in @(Get-RealFiles (Join-Path $KitPath $tree))){
        if(-not $listed.ContainsKey($file.FullName)){throw "Unmanifested kit file: $($file.FullName)"}
    }
}
$runner=Join-Path $KitPath 'run-upscale-bench-ab.ps1'
if(-not $listed.ContainsKey($runner)){throw 'Runner must be in the verified manifest.'}
if($manifest.artifacts.A.source_commit -cne $manifest.artifacts.B.source_commit -or
    $manifest.artifacts.A.source_folder -ine $manifest.artifacts.B.source_folder){throw 'A and B must declare the same source folder and commit.'}
foreach($f in @($manifest.files | Where-Object {$_.path -like 'artifacts\A\*'})){
    $b=Join-Path $KitPath ('artifacts\B\'+$f.path.Substring(12))
    if(-not $listed.ContainsKey($b) -or $listed[$b].sha256 -ine $f.sha256){throw 'A/B artifact hashes differ.'}
}
# Reuse only these verified runner helpers, keeping its exact NTFS identity rules.
$tokens=$null;$parseErrors=$null
$ast=[Management.Automation.Language.Parser]::ParseFile($runner,[ref]$tokens,[ref]$parseErrors)
if($parseErrors.Count){throw 'Runner parse failed.'}
foreach($name in @('Assert-NoReparse','Get-NtfsVolumeIdentity','Assert-SameNtfsVolume','Copy-RealTree','Link-SharedTree','Initialize-RunData','Test-SharedAssets','Quote-NativeArgument','Get-EnvironmentRecord')){
    $fn=@($ast.FindAll({param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst]},$false) | Where-Object {$_.Name -eq $name})
    if($fn.Count -ne 1){throw "Missing runner helper: $name"}
    . ([scriptblock]::Create($fn[0].Extent.Text))
}
$volume=Assert-SameNtfsVolume $KitPath $ResultsRoot
foreach($name in @('artifacts\A\bench_ai.exe','artifacts\B\bench_ai.exe','artifacts\A\mimageviewer-core.exe','artifacts\B\mimageviewer-core.exe')){
    $path=Join-Path $KitPath $name
    if(-not $listed.ContainsKey($path) -or -not (Test-Path -LiteralPath $path -PathType Leaf)){throw "Required executable manifest entry/file missing: $name"}
}
foreach($tree in @('models','tensorrt','addons\hq-models')){
    $path=Join-Path $KitPath ('template-data\'+$tree)
    Assert-RealPath $path
    if(-not (Test-Path -LiteralPath $path -PathType Container)){throw "Required template asset tree missing: $tree. nomosuni_2x requires a downloaded HQ pack; rebuild the kit with -AddonsPath pointing to its addons directory."}
}
if(@($manifest.images).Count -ne 4){throw 'Exactly four kit images are required.'}
Add-Type -AssemblyName System.Drawing
$images=@();$hd=@()
foreach($entry in $manifest.images){
    $path=[IO.Path]::GetFullPath((Join-Path $KitPath $entry.path));Assert-RealPath $path
    if(-not (Within $path (Join-Path $KitPath 'images')) -or -not $listed.ContainsKey($path)){throw 'Unverified kit image.'}
    $images+=$path;$image=[Drawing.Image]::FromFile($path)
    try{if($image.Width -eq 1920 -and $image.Height -eq 1080){$hd+=$path}}finally{$image.Dispose()}
}
if($hd.Count -ne 1){throw 'Exactly one kit image must be 1920x1080.'}
if(@(Get-KitProcesses).Count){throw 'Kit bench/worker processes already exist. Close them before measuring.'}
New-Item -ItemType Directory -Path $ResultsRoot | Out-Null
$failures=New-Object Collections.ArrayList;$memory=New-Object Collections.ArrayList
$processRecords=New-Object Collections.ArrayList;$routeFailures=New-Object Collections.ArrayList
$excluded=New-Object Collections.ArrayList
$registration=New-Object Collections.ArrayList;$kitComparisonValid=$true
$remaining=@();$remainingError=$null
$base=@{KitPath=$KitPath;MachineRole=$MachineRole;Observer=$Observer;EnvironmentNote=$EnvironmentNote;Routes=@('full')}
try{
    $environment=Get-EnvironmentRecord
    Write-Json (Join-Path $ResultsRoot 'environment-before-registration.json') $environment
    if($MachineRole -eq 'sub-pc2' -and $environment.ac_line -ne 'online'){throw 'Sub-PC2 requires verified AC power before registration; see environment-before-registration.json.'}
    foreach($model in @('realesr_general_v3','nomosuni_2x')){Invoke-RegistrationGate $model}
    $argsTiming=$base.Clone();$argsTiming.ResultsPath=Join-Path $ResultsRoot 'timing'
    $argsTiming.Models=@('realesr_general_v3','nomosuni_2x');$argsTiming.Backends=@('tensorrt','directml')
    $argsTiming.Images=$images;$argsTiming.Rounds=2;$argsTiming.Warmup=1;$argsTiming.Runs=3
    & $runner @argsTiming
    Invoke-MemoryCases $base $hd[0]
}catch{[void]$failures.Add($_.Exception.Message)}
finally{
    try{$remaining=@(Get-KitProcesses)}catch{$remainingError=$_.Exception.Message;[void]$failures.Add('Final process check: '+$remainingError)}
}

# Read partial results too: a runner error must not hide fallback/error evidence.
$roots=@((Join-Path $ResultsRoot 'timing'))
$roots+= @(foreach($b in @('tensorrt','directml')){foreach($m in @('realesr_general_v3','nomosuni_2x')){Join-Path $ResultsRoot ('vram\'+$b+'-'+$m)}})
foreach($root in $roots){
    $caseFailures=$failures.Count;$caseRoutes=$routeFailures.Count
    $inventoryValid=$true
    if(Test-Path -LiteralPath (Join-Path $root 'integrity-failure.json')){
        $kitComparisonValid=$false;[void]$failures.Add("Shared integrity failure: $root")
    }
    try{
        if($root -eq $roots[0]){$null=@(Get-RunInventory $root @('tensorrt','directml') @('realesr_general_v3','nomosuni_2x') 2)}
        else{
            $leaf=Split-Path -Leaf $root;$parts=$leaf.Split('-')
            $null=@(Get-RunInventory $root @($parts[0]) @($parts[1]) 1)
        }
    }catch{$inventoryValid=$false;[void]$failures.Add($_.Exception.Message)}
    $dirs=@();if(Test-Path -LiteralPath $root){$dirs=@(Get-ChildItem -LiteralPath $root -Directory | Sort-Object Name)}
    foreach($dir in $dirs){
        $invPath=Join-Path $dir.FullName 'invocation.json';$benchPath=Join-Path $dir.FullName 'bench.json'
        # Only existing run directories reach here. Absent runs after a failed
        # registration gate never used shared assets and do not invalidate the kit.
        try{
            Assert-RealPath $invPath
            if(-not (Test-Path -LiteralPath $invPath -PathType Leaf)){throw "Missing $invPath"}
            $inv=Read-Json $invPath
            if($null -eq $inv){throw "Empty/null invocation JSON: $invPath"}
        }catch{
            $kitComparisonValid=$false
            [void]$failures.Add("${invPath}: shared asset verification unavailable; all kit comparisons invalid. "+$_.Exception.Message)
            continue
        }
        try{
            $runFailures=$failures.Count;$runRoutes=$routeFailures.Count
            if(-not (Test-ExplicitIntegrity $inv)){
                $kitComparisonValid=$false
                [void]$failures.Add("${invPath}: shared_assets_unchanged must be explicit boolean true; all kit comparisons invalid.")
            }
            if($inv.process_error -or $inv.exit_code -ne 0){[void]$failures.Add("$($dir.FullName): process error/exit: $($inv.process_error) / $($inv.exit_code)")}
            if(-not (Test-Path -LiteralPath $benchPath)){throw "Missing bench.json: $($dir.FullName)"}
            $bench=Read-Json $benchPath
            if($bench.schema_version -ne 2 -or $bench.backend -ne $inv.backend){throw "Unexpected bench schema/backend: $benchPath"}
            $evidence=Get-RunEvidence $inv $bench
            if(-not $evidence.valid){[void]$failures.Add("${benchPath}: "+($evidence.issues -join '; '))}
            $isTiming=$root -eq $roots[0]
            $expectedRecords=1;$expectedRuns=1;$expectedWarmup=0
            if($isTiming){$expectedRecords=4;$expectedRuns=3;$expectedWarmup=1}
            if(@($bench.records).Count -ne $expectedRecords){[void]$failures.Add("${benchPath}: unexpected image record count.")}
            foreach($e in $bench.errors){[void]$failures.Add("${benchPath}: "+(ConvertTo-Json -InputObject $e -Compress))}
            $index=0
            foreach($record in $bench.records){
                if(@($record.run_records).Count -ne $expectedRuns -or @($record.warmup_records).Count -ne $expectedWarmup){
                    [void]$failures.Add("${benchPath}: incomplete runs/warmup: $($record.image)")
                }
                $counts=@{}
                foreach($run in @($record.warmup_records)+@($record.run_records)){
                    if(-not @($run.tile_routes).Count){[void]$failures.Add("${benchPath}: missing tile route evidence: $($record.image)")}
                    foreach($tile in $run.tile_routes){
                        $route=[string]$tile.route
                        if(-not $counts.ContainsKey($route)){$counts[$route]=0};$counts[$route]++
                        if($inv.backend -eq 'tensorrt' -and $route -cne 'trt'){
                            [void]$routeFailures.Add([ordered]@{file=$benchPath;image=$record.image;phase=$run.phase;run=$run.run;tile=$tile.tile;route=$route})
                        }
                    }
                }
                if($record.error){[void]$failures.Add("${benchPath}: $($record.image): $($record.error)")}
                if($record.output_mismatch){[void]$failures.Add("${benchPath}: output mismatch: $($record.image)")}
                $first=$null;$warmup=$null;$workerStart=$null;$oneShot=$null
                if($index -eq 0 -and $isTiming -and @($record.warmup_caller_ms).Count){
                    $warmup=[double]$record.warmup_caller_ms[0];$first=$warmup
                    if($inv.backend -eq 'tensorrt'){
                        $workerStart=$bench.environment.worker_start_ms
                        if($null -eq $workerStart -or [double]$workerStart -lt 0){throw "Missing/invalid worker_start_ms: $benchPath"}
                        $first+=[double]$workerStart
                    }
                }
                $values=@($record.run_records | ForEach-Object {[double]$_.caller_wall_ms})
                $steady=$null
                if($isTiming){$steady=Stats $values}else{if($values.Count){$oneShot=$values[0]}}
                [void]$processRecords.Add([pscustomobject]@{kind=$(if($isTiming){'timing'}else{'vram'});process=$dir.Name;file=$benchPath;artifact=$inv.artifact;round=$inv.round;backend=$inv.backend;model=$inv.model;image=$record.image;image_w=$record.image_w;image_h=$record.image_h;eligible=$false;first_image_ms=$first;first_warmup_ms=$warmup;worker_start_ms=$workerStart;one_shot_caller_ms=$oneShot;caller_ms=$values;steady=$steady;tile_routes=$counts;error=$record.error;evidence=$evidence})
                $index++
            }
            if(-not $index){throw "Empty bench records: $benchPath"}
            $valid=$failures.Count -eq $runFailures -and $routeFailures.Count -eq $runRoutes -and $inventoryValid
            foreach($r in @($processRecords | Where-Object {$_.file -eq $benchPath})){$r.eligible=$valid}
            if(-not $valid){[void]$excluded.Add($benchPath)}
        }catch{[void]$failures.Add($_.Exception.Message)}
    }
    if($root -ne $roots[0] -and ($failures.Count -ne $caseFailures -or $routeFailures.Count -ne $caseRoutes)){
        foreach($m in $memory){if($root -eq (Join-Path $ResultsRoot ('vram\'+$m.backend+'-'+$m.model))){
            $m.status='failed'
            if(-not $m.error){$m.error='Run inventory/evidence validation failed; see summary failures.'}
            Clear-MemoryPeaks $m
        }}
    }
}
foreach($r in $registration){if($r.shared_assets_unchanged -eq $false){$kitComparisonValid=$false}}
if(-not $kitComparisonValid){
    foreach($r in $processRecords){$r.eligible=$false}
    foreach($m in $memory){$m.status='failed';$m.diagnostics+='All kit comparisons invalid: shared asset integrity is unproven or failed.';Clear-MemoryPeaks $m}
}
$groups=@()
foreach($g in @($processRecords | Where-Object {$_.kind -eq 'timing' -and $_.eligible} | Group-Object backend,model,image)){
    $r=$g.Group[0];$values=@($g.Group | ForEach-Object {$_.caller_ms})
    $first=@($g.Group | Where-Object {$null -ne $_.first_image_ms} | Select-Object process,first_image_ms,first_warmup_ms,worker_start_ms)
    $groups+= [pscustomobject]@{backend=$r.backend;model=$r.model;image=$r.image;first_images=$first;steady=(Stats $values);trt_speed_ratio=$null}
}
foreach($g in $groups | Where-Object {$_.backend -eq 'tensorrt'}){
    $d=@($groups | Where-Object {$_.backend -eq 'directml' -and $_.model -eq $g.model -and $_.image -eq $g.image})
    if($d.Count -eq 1 -and $g.steady -and $d[0].steady -and $g.steady.median_ms -gt 0){$g.trt_speed_ratio=$d[0].steady.median_ms/$g.steady.median_ms}
}
if(@($processRecords | Where-Object {$_.kind -eq 'timing'}).Count -ne 64){[void]$failures.Add('Incomplete timing data: expected 16 processes x 4 images = 64 records.')}
$ok=$kitComparisonValid -and $registration.Count -eq 2 -and @($registration | Where-Object {$_.status -ne 'complete'}).Count -eq 0 -and $failures.Count -eq 0 -and $routeFailures.Count -eq 0 -and $memory.Count -eq 4 -and @($memory | Where-Object {$_.status -ne 'complete'}).Count -eq 0
foreach($m in $memory){Write-Json (Join-Path $ResultsRoot ($m.backend+'-'+$m.model+'-memory.json')) $m}
$summary=[ordered]@{schema_version=2;success=$ok;kit_comparison_valid=$kitComparisonValid;registration=@($registration.ToArray());machine=$env:COMPUTERNAME;machine_role=$MachineRole;observer=$Observer;environment_note=$EnvironmentNote;kit=$KitPath;kit_manifest_sha256=$expected;ntfs_volume=$volume;created_utc=[DateTime]::UtcNow.ToString('o');failures=@($failures.ToArray());trt_route_failures=@($routeFailures.ToArray());timing=$groups;records=@($processRecords.ToArray());memory=@($memory.ToArray());remaining_processes=$remaining;remaining_process_check_error=$remainingError;notes=@('A and B are repeated samples of the same build. Ratios only compare backends on this machine.','First image = first warmup + environment.worker_start_ms for TensorRT, first warmup only for DirectML. Components are retained; worker start is added exactly once. VRAM runs have one_shot_caller_ms, not steady time.','Steady summary pools caller_wall_ms from all runs; per-process median/min/max and raw values are in records. Speed ratio = DirectML median / TensorRT median; above 1 means TensorRT is faster.','VRAM samples target 250 ms; counter reads/process enumeration can lengthen the interval. Peaks shorter than the interval and short-lived processes may be missed.','Dedicated Usage sums all counter instances per PID, then all matched kit bench/worker PIDs at each sample. Process maxima need not be simultaneous.','Invalid instances and failed counter reads are skipped and counted; sampling and remaining memory cases continue unless shared asset integrity failed or cannot be verified. Failed cases have null peaks and empty process_peaks; raw valid samples remain in CSV. All peaks are sampled lower bounds. Quality is limited when fewer than 2 complete positive reads exist, or failed plus required-PID-affected reads exceed complete positive reads; otherwise sampled. Partial positive reads remain sampled lower bounds and do not count as complete. Unrelated invalid instances do not reduce quality.')}
Write-Json (Join-Path $ResultsRoot 'summary.json') $summary
$md=New-Object Collections.Generic.List[string]
if(-not $kitComparisonValid){$md.Add('FAILURE: shared asset integrity failed/unproven; ALL comparisons for this kit are invalid.')}
if($registration.Count -ne 2 -or @($registration | Where-Object {$_.status -ne 'complete'}).Count){$md.Add('FAILURE: TensorRT registration gate incomplete/failed; timing must not start.')}
if($failures.Count -or $excluded.Count){$md.Add('FAILURE: invalid measurements excluded from timing comparisons. See failures and per-record evidence in summary.json.')}
if($routeFailures.Count){$md.Add('FAILURE: TensorRT used routes other than trt ('+$routeFailures.Count+' tiles). See summary.json trt_route_failures.')}
$md.Add('Status: '+$(if($ok){'PASS'}else{'FAILURE / incomplete'}))
$md.Add('Machine: '+(Cell $env:COMPUTERNAME)+' / '+$MachineRole+'; observer: '+(Cell $Observer))
$md.Add('Environment: '+(Cell $EnvironmentNote));$md.Add('')
$md.Add('| Registration model | Status | Error |')
$md.Add('|---|---|---|')
foreach($r in $registration){$md.Add('| '+$r.model+' | '+$r.status+' | '+(Cell $r.error)+' |')}
$md.Add('Registration gate verifies this machine/DLL/engine/EP configuration in-process; it does not observe registration inside the worker.')
$md.Add('')
$md.Add('| Backend | Model | Image | First image ms (process=value) | Steady median / min / max ms | DML/TRT |')
$md.Add('|---|---|---|---|---|---|')
foreach($g in $groups){
    $first=($g.first_images | ForEach-Object {$_.process+'='+$_.first_image_ms}) -join '; '
    $s=$g.steady;$stat='unavailable';if($s){$stat='{0:F3} / {1:F3} / {2:F3}' -f $s.median_ms,$s.min_ms,$s.max_ms}
    $md.Add('| '+$g.backend+' | '+$g.model+' | '+(Cell $g.image)+' | '+(Cell $first)+' | '+$stat+' | '+$g.trt_speed_ratio+' |')
}
$md.Add('');$md.Add('| Process | Backend / model / image | Eligible | First ms (warmup + worker start) | VRAM first caller ms | Steady median / min / max ms | Tile routes (warmup + runs) | Error |')
$md.Add('|---|---|---|---|---|---|---|---|')
foreach($r in $processRecords){
    $stat='';if($r.steady){$stat='{0:F3} / {1:F3} / {2:F3}' -f $r.steady.median_ms,$r.steady.min_ms,$r.steady.max_ms}
    $routes=($r.tile_routes.GetEnumerator() | Sort-Object Name | ForEach-Object {$_.Key+'='+$_.Value}) -join '; '
    $first='';if($null -ne $r.first_image_ms){
        $first=[string]$r.first_image_ms+' (warmup='+$r.first_warmup_ms
        if($null -ne $r.worker_start_ms){$first+='; worker_start='+$r.worker_start_ms}
        $first+=')'
    }
    $md.Add('| '+$r.kind+'/'+$r.process+' | '+$r.backend+' / '+$r.model+' / '+(Cell $r.image)+' | '+$r.eligible+' | '+$first+' | '+$r.one_shot_caller_ms+' | '+$stat+' | '+(Cell $routes)+' | '+(Cell $r.error)+' |')
}
$md.Add('');$md.Add('| VRAM backend / model | Status | Sampled total peak bytes | Per-process peak bytes (PID, name, start) | Invalid instances / failed reads / error reads |')
$md.Add('|---|---|---|---|---|')
foreach($m in $memory){
    $p=($m.process_peaks | ForEach-Object {[string]$_.pid+', '+$_.name+', '+$_.started_utc+' = '+$_.bytes}) -join '; '
    $md.Add('| '+$m.backend+' / '+$m.model+' | '+$m.status+' | '+$m.peak_total_bytes+' | '+(Cell $p)+' | '+$m.invalid_samples+' / '+$m.failed_reads+' / '+$m.counter_error_reads+' |')
    if($m.error){$md.Add('Memory error: '+(Cell $m.error))}
    if($m.first_read_error){$md.Add('First counter read diagnostic: '+(Cell $m.first_read_error))}
    foreach($d in $m.diagnostics){$md.Add('Memory diagnostic: '+(Cell $d))}
}
$md.Add('');$md.Add('| VRAM invocation | Required process | Positive samples / complete reads / partial reads | Read attempts / failed / required-PID affected | Quality | Peak total bytes |')
$md.Add('|---|---|---|---|---|---|')
foreach($m in $memory){foreach($r in $m.runs){$md.Add('| '+(Cell $r.invocation)+' | '+$r.required_process+' | '+$r.valid_samples+' / '+$r.complete_positive_reads+' / '+$r.partial_positive_reads+' | '+$r.read_attempts+' / '+$r.failed_reads+' / '+$r.affected_reads+' | '+$r.quality+' | '+$r.peak_total_bytes+' |')}}
$md.Add('');foreach($n in $summary.notes){$md.Add($n);$md.Add('')}
foreach($f in $failures){$md.Add('Error: '+(Cell $f));$md.Add('')}
$md.Add('Final kit bench/worker process check: '+$(if($remainingError){'UNKNOWN: '+(Cell $remainingError)}elseif($remaining.Count){'REMAINING (not stopped)'}else{'none'}))
foreach($p in $remaining){$md.Add('PID '+$p.pid+' '+(Cell $p.path)+' start='+$p.started_utc)}
[IO.File]::WriteAllLines((Join-Path $ResultsRoot 'summary.md'),$md,$utf8)
Write-Host "Results: $ResultsRoot"
if(-not $ok){exit 1}
exit 0
