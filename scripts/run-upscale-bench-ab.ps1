# Run only the isolated stage-0 bench CLI. Do not run from an RDP redirected drive.
[CmdletBinding()]
param(
    [string]$KitPath=$PSScriptRoot,
    [string]$ResultsPath,
    [ValidateRange(1,1000)][int]$Rounds=2,
    [string[]]$Models=@('realesrgan_x4plus','realesrgan_anime6b','realesr_general_v3','realcugan_4x','nmkd_siax_4x','denoise_realplksr'),
    [ValidateSet('directml','tensorrt','cpu')][string[]]$Backends=@('tensorrt','directml'),
    [ValidateSet('full','capped')][string[]]$Routes=@('full'),
    [ValidateRange(1,65536)][int]$TargetMaxDim=2048,
    [string[]]$Images=@(),
    [string[]]$Synthetic=@(),
    [ValidateRange(0,1000)][int]$Warmup=2,
    [ValidateRange(1,10000)][int]$Runs=5,
    [Parameter(Mandatory=$true)][ValidateSet('sub-pc','sub-pc2')][string]$MachineRole,
    [Parameter(Mandatory=$true)][string]$Observer,
    [Parameter(Mandatory=$true)][string]$EnvironmentNote
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version 2
$utf8=New-Object Text.UTF8Encoding($false)

function Test-Within {
    param([string]$Path,[string]$Root)
    $p=[IO.Path]::GetFullPath($Path).TrimEnd('\','/')
    $r=[IO.Path]::GetFullPath($Root).TrimEnd('\','/')
    return $p.Equals($r,[StringComparison]::OrdinalIgnoreCase) -or $p.StartsWith($r+'\',[StringComparison]::OrdinalIgnoreCase)
}
function Assert-NoReparse {
    param([string]$Path)
    $cursor=[IO.Path]::GetFullPath($Path)
    while($cursor){
        if(Test-Path -LiteralPath $cursor){
            if((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint){throw "Reparse point refused: $cursor"}
        }
        $parent=Split-Path -Parent $cursor
        if($parent -eq $cursor){break}
        $cursor=$parent
    }
}
function Copy-RealTree {
    param([string]$Source,[string]$Destination)
    Assert-NoReparse $Source
    New-Item -ItemType Directory -Path $Destination -Force | Out-Null
    foreach($item in (Get-ChildItem -LiteralPath $Source -Force)){
        if($item.Attributes -band [IO.FileAttributes]::ReparsePoint){throw "Reparse point refused: $($item.FullName)"}
        $dest=Join-Path $Destination $item.Name
        if($item.PSIsContainer){Copy-RealTree $item.FullName $dest}
        else{Copy-Item -LiteralPath $item.FullName -Destination $dest}
    }
}
function Write-Json {
    param([string]$Path,$Value)
    [IO.File]::WriteAllText($Path,(ConvertTo-Json -InputObject $Value -Depth 20),$utf8)
}
function Quote-NativeArgument {
    param([string]$Value)
    # Windows CommandLineToArgvW quoting, including trailing backslashes.
    return '"'+[regex]::Replace([regex]::Replace($Value,'(\\*)"','$1$1\"'),'(\\+)$','$1$1')+'"'
}
function Get-EnvironmentRecord {
    $gpu=@();$cpu=@();$errors=@();$powerPlan=$null;$ac=$null
    try{$gpu=@(Get-CimInstance Win32_VideoController | Select-Object Name,DriverVersion,PNPDeviceID)}catch{$errors+= $_.Exception.Message}
    try{$cpu=@(Get-CimInstance Win32_Processor | Select-Object Name,NumberOfCores,NumberOfLogicalProcessors)}catch{$errors+= $_.Exception.Message}
    try{
        $powerPlan=@(& powercfg.exe /getactivescheme 2>&1) -join "`n"
        if($LASTEXITCODE -ne 0){$errors+= 'powercfg /getactivescheme failed'}
    }catch{$errors+= $_.Exception.Message}
    try{
        if(-not ('UpscaleBench926.Power' -as [type])){
            Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
namespace UpscaleBench926 {
    [StructLayout(LayoutKind.Sequential)] public struct Status {
        public byte ACLineStatus, BatteryFlag, BatteryLifePercent, SystemStatusFlag;
        public int BatteryLifeTime, BatteryFullLifeTime;
    }
    public static class Power {
        [DllImport("kernel32.dll")] public static extern bool GetSystemPowerStatus(out Status status);
    }
}
'@
        }
        $status=New-Object UpscaleBench926.Status
        if([UpscaleBench926.Power]::GetSystemPowerStatus([ref]$status)){
            $ac=switch($status.ACLineStatus){0 {'offline'} 1 {'online'} default {'unknown'}}
        }
    }catch{$errors+= $_.Exception.Message}
    return [ordered]@{
        captured_utc=[DateTime]::UtcNow.ToString('o');machine=$env:COMPUTERNAME;machine_role=$MachineRole
        observer=$Observer;note=$EnvironmentNote;gpu=$gpu;cpu=$cpu;logical_processors=[Environment]::ProcessorCount
        ac_line=$ac;active_power_plan=$powerPlan;session_name=$env:SESSIONNAME
        rayon_num_threads=$env:RAYON_NUM_THREADS;ort_num_threads=$env:ORT_NUM_THREADS
        miv_trt_bench_loop=$env:MIV_TRT_BENCH_LOOP;collection_errors=$errors
    }
}

$KitPath=(Resolve-Path -LiteralPath $KitPath).Path.TrimEnd('\','/')
if($KitPath.StartsWith('\\')){throw 'Copy the whole kit to a local drive before running; do not benchmark over tsclient.'}
Assert-NoReparse $KitPath
if(Test-Within $KitPath $env:APPDATA){throw 'KitPath must be outside APPDATA.'}
$manifestPath=Join-Path $KitPath 'kit-manifest.json'
$hashPath=Join-Path $KitPath 'kit-manifest.sha256'
Assert-NoReparse $manifestPath
Assert-NoReparse $hashPath
$expected=(Get-Content -LiteralPath $hashPath -Encoding UTF8 -Raw).Trim()
if((Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash -ine $expected){throw 'Kit manifest hash mismatch.'}
$manifest=Get-Content -LiteralPath $manifestPath -Encoding UTF8 -Raw | ConvertFrom-Json
if($manifest.schema_version -ne 1){throw 'Unsupported kit manifest version.'}
$listed=@{}
foreach($record in $manifest.files){
    if([IO.Path]::IsPathRooted($record.path) -or $record.path -match '(^|[\\/])\.\.([\\/]|$)'){throw 'Unsafe manifest path.'}
    $path=[IO.Path]::GetFullPath((Join-Path $KitPath $record.path))
    if(-not (Test-Within $path $KitPath)){throw 'Manifest path escapes kit.'}
    Assert-NoReparse $path
    $file=Get-Item -LiteralPath $path -Force
    if($file.PSIsContainer -or $file.Length -ne $record.bytes -or
        (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ine $record.sha256){throw "Kit file mismatch: $($record.path)"}
    $listed[$path]=$true
}
# Reject unmanifested files in input trees, including DLLs and engine caches.
foreach($tree in @('artifacts','template-data','images')){
    $treePath=Join-Path $KitPath $tree
    if(-not (Test-Path -LiteralPath $treePath)){continue}
    $pending=New-Object 'Collections.Generic.Queue[string]'
    $pending.Enqueue($treePath)
    while($pending.Count){
        $dir=$pending.Dequeue();Assert-NoReparse $dir
        foreach($item in (Get-ChildItem -LiteralPath $dir -Force)){
            Assert-NoReparse $item.FullName
            if($item.PSIsContainer){$pending.Enqueue($item.FullName)}
            elseif(-not $listed.ContainsKey($item.FullName)){throw "Unmanifested kit file: $($item.FullName)"}
        }
    }
}
foreach($name in @('artifacts\A\bench_ai.exe','artifacts\B\bench_ai.exe','artifacts\A\mimageviewer-core.exe','artifacts\B\mimageviewer-core.exe')){
    if(-not $listed.ContainsKey((Join-Path $KitPath $name))){throw "Required manifest entry missing: $name"}
}
foreach($model in $Models){if($model -notmatch '^[a-z0-9_]+$'){throw "Invalid model name: $model"}}
foreach($spec in $Synthetic){if($spec -notmatch '^[1-9][0-9]*x[1-9][0-9]*(:alpha)?$'){throw "Invalid synthetic input: $spec"}}
if(-not $Models.Count -or -not $Backends.Count -or -not $Routes.Count){throw 'Models, Backends, and Routes must not be empty.'}
$inputImages=@()
if($Images.Count){
    foreach($image in $Images){
        $path=(Resolve-Path -LiteralPath $image).Path
        Assert-NoReparse $path
        if($path.StartsWith('\\')){throw 'Input images must be local.'}
        if(-not (Test-Path -LiteralPath $path -PathType Leaf)){throw "Not an image file: $path"}
        $inputImages+= $path
    }
}elseif(-not $Synthetic.Count){
    foreach($image in $manifest.images){
        $path=[IO.Path]::GetFullPath((Join-Path $KitPath $image.path))
        if(-not (Test-Within $path (Join-Path $KitPath 'images')) -or -not $listed.ContainsKey($path)){
            throw 'Kit image is not a verified image entry.'
        }
        $inputImages+= $path
    }
}
if(-not $inputImages.Count -and -not $Synthetic.Count){throw 'Supply -Images or -Synthetic, or include images when preparing the kit.'}
if(-not $ResultsPath){$ResultsPath=Join-Path (Split-Path -Parent $KitPath) ('results-'+[DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss'))}
$ResultsPath=[IO.Path]::GetFullPath($ResultsPath)
Assert-NoReparse $ResultsPath
if($ResultsPath.StartsWith('\\')){throw 'ResultsPath must be local.'}
if((Test-Within $ResultsPath $env:APPDATA) -or (Test-Within $ResultsPath $KitPath) -or (Test-Within $KitPath $ResultsPath)){
    throw 'ResultsPath must be outside APPDATA and must not overlap the kit.'
}
if(Test-Path -LiteralPath $ResultsPath){throw "ResultsPath already exists: $ResultsPath"}
foreach($image in $inputImages){if(Test-Within $image $ResultsPath){throw 'ResultsPath overlaps an input image.'}}
New-Item -ItemType Directory -Path $ResultsPath | Out-Null
Copy-Item -LiteralPath $manifestPath -Destination $ResultsPath
Copy-Item -LiteralPath $hashPath -Destination $ResultsPath
$environment=Get-EnvironmentRecord
Write-Json (Join-Path $ResultsPath 'environment-before.json') $environment
if($MachineRole -eq 'sub-pc2' -and $environment.ac_line -ne 'online'){throw 'Sub-PC2 requires verified AC power; see environment-before.json.'}
$inputs=@()
foreach($image in $inputImages){$inputs+= [ordered]@{path=$image;sha256=(Get-FileHash -LiteralPath $image -Algorithm SHA256).Hash.ToLowerInvariant()}}
$configuration=[ordered]@{rounds=$Rounds;order='A,B repeated for each case';models=$Models;backends=$Backends;routes=$Routes;
    target_max_dim=$TargetMaxDim;images=$inputs;synthetic=$Synthetic;warmup=$Warmup;runs=$Runs;kit_manifest_sha256=$expected}
Write-Json (Join-Path $ResultsPath 'configuration.json') $configuration
$records=New-Object Collections.ArrayList
$sequence=0
foreach($backend in $Backends){foreach($model in $Models){foreach($route in $Routes){
    for($round=1;$round -le $Rounds;$round++){foreach($label in @('A','B')){
        $sequence++
        $runName=('{0:D4}-{1}-{2}-{3}-r{4}-{5}' -f $sequence,$backend,$model,$route,$round,$label)
        $runPath=Join-Path $ResultsPath $runName
        New-Item -ItemType Directory -Path $runPath | Out-Null
        $dataPath=Join-Path $runPath 'data'
        Copy-RealTree (Join-Path $KitPath 'template-data') $dataPath
        $jsonPath=Join-Path $runPath 'bench.json'
        $arguments=@('--data-dir',$dataPath,'--json',$jsonPath,'--models',$model,'--backend',$backend,
            '--warmup',[string]$Warmup,'--runs',[string]$Runs)
        foreach($image in $inputImages){$arguments+= @('--image',$image)}
        foreach($spec in $Synthetic){$arguments+= @('--synthetic',$spec)}
        if($route -eq 'capped'){$arguments+= @('--target-max-dim',[string]$TargetMaxDim)}
        $exe=Join-Path $KitPath ('artifacts\'+$label+'\bench_ai.exe')
        $record=[ordered]@{sequence=$sequence;artifact=$label;source_commit=$manifest.artifacts.$label.source_commit;
            backend=$backend;model=$model;route=$route;round=$round;exe=$exe;arguments=$arguments;data_dir=$dataPath;
            started_utc=[DateTime]::UtcNow.ToString('o');exit_code=$null}
        Write-Json (Join-Path $runPath 'invocation.json') $record
        Write-Host "Running $runName"
        $start=New-Object Diagnostics.ProcessStartInfo
        $start.FileName=$exe
        $start.Arguments=($arguments | ForEach-Object {Quote-NativeArgument $_}) -join ' '
        $start.WorkingDirectory=Split-Path -Parent $exe
        $start.UseShellExecute=$false;$start.CreateNoWindow=$true
        $start.RedirectStandardOutput=$true;$start.RedirectStandardError=$true
        $start.StandardOutputEncoding=$utf8;$start.StandardErrorEncoding=$utf8
        $process=New-Object Diagnostics.Process
        $process.StartInfo=$start
        try{
            if(-not $process.Start()){throw 'Process did not start.'}
            $stdout=$process.StandardOutput.ReadToEndAsync()
            $stderr=$process.StandardError.ReadToEndAsync()
            $process.WaitForExit()
            [IO.File]::WriteAllText((Join-Path $runPath 'stdout.log'),$stdout.Result,$utf8)
            [IO.File]::WriteAllText((Join-Path $runPath 'stderr.log'),$stderr.Result,$utf8)
            $record.exit_code=$process.ExitCode
        }finally{$process.Dispose()}
        $record['finished_utc']=[DateTime]::UtcNow.ToString('o')
        Write-Json (Join-Path $runPath 'invocation.json') $record
        [void]$records.Add($record)
        Write-Json (Join-Path $ResultsPath 'runs.json') @($records.ToArray())
        if($record.exit_code -ne 0 -or -not (Test-Path -LiteralPath $jsonPath -PathType Leaf)){
            throw "Benchmark failed or JSON missing: $runPath. Logs and disposable data are retained."
        }
        # Reject malformed JSON immediately. Route/fallback/hash analysis belongs to the observer.
        $null=Get-Content -LiteralPath $jsonPath -Encoding UTF8 -Raw | ConvertFrom-Json
    }}
}}}
Write-Json (Join-Path $ResultsPath 'environment-after.json') (Get-EnvironmentRecord)
Write-Host "Results: $ResultsPath"
Write-Host 'Return the whole results folder. Keep the kit unchanged for repeat measurements.'
