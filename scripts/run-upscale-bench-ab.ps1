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
    [Parameter(Mandatory=$true)][string]$EnvironmentNote,
    [hashtable]$RunState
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
function Get-NtfsVolumeIdentity {
    param([string]$Path)
    $existing=[IO.Path]::GetFullPath($Path)
    while(-not (Test-Path -LiteralPath $existing)){
        $parent=Split-Path -Parent $existing
        if(-not $parent -or $parent -eq $existing){throw "No existing ancestor: $Path"}
        $existing=$parent
    }
    Assert-NoReparse $existing
    if(-not ('UpscaleBench926.Volume' -as [type])){
        Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
namespace UpscaleBench926 {
    public static class Volume {
        [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
        public static extern bool GetVolumePathName(string path, StringBuilder root, uint length);
        [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
        public static extern bool GetVolumeNameForVolumeMountPoint(string root, StringBuilder name, uint length);
        [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
        public static extern bool GetVolumeInformation(string root, StringBuilder label, uint labelLength,
            out uint serial, out uint maxComponent, out uint flags, StringBuilder format, uint formatLength);
    }
}
'@
    }
    $root=New-Object Text.StringBuilder 1024
    $name=New-Object Text.StringBuilder 1024
    $label=New-Object Text.StringBuilder 1024
    $format=New-Object Text.StringBuilder 64
    [uint32]$serial=0;[uint32]$maxComponent=0;[uint32]$flags=0
    if(-not [UpscaleBench926.Volume]::GetVolumePathName($existing,$root,1024)){
        throw "Cannot resolve volume for $Path (Win32 $([Runtime.InteropServices.Marshal]::GetLastWin32Error()))."
    }
    if(-not [UpscaleBench926.Volume]::GetVolumeNameForVolumeMountPoint($root.ToString(),$name,1024)){
        throw "Cannot identify volume for $Path (Win32 $([Runtime.InteropServices.Marshal]::GetLastWin32Error()))."
    }
    if(-not [UpscaleBench926.Volume]::GetVolumeInformation($root.ToString(),$label,1024,
        [ref]$serial,[ref]$maxComponent,[ref]$flags,$format,64)){
        throw "Cannot query filesystem for $Path (Win32 $([Runtime.InteropServices.Marshal]::GetLastWin32Error()))."
    }
    if($format.ToString() -ine 'NTFS'){throw "NTFS is required: $Path uses $format"}
    return $name.ToString()
}
function Assert-SameNtfsVolume {
    param([string]$Kit,[string]$Results)
    $kitVolume=Get-NtfsVolumeIdentity $Kit
    $resultsVolume=Get-NtfsVolumeIdentity $Results
    if($kitVolume -ine $resultsVolume){throw 'KitPath and ResultsPath must be on the same NTFS volume; no copy fallback is allowed.'}
    return $kitVolume
}
function Link-SharedTree {
    param([string]$Source,[string]$Destination,$ManifestByPath,[Collections.ArrayList]$LinkedFiles)
    Assert-NoReparse $Source
    New-Item -ItemType Directory -Path $Destination -Force | Out-Null
    foreach($item in (Get-ChildItem -LiteralPath $Source -Force)){
        Assert-NoReparse $item.FullName
        $dest=Join-Path $Destination $item.Name
        if($item.PSIsContainer){Link-SharedTree $item.FullName $dest $ManifestByPath $LinkedFiles}
        else{
            if(-not $ManifestByPath.ContainsKey($item.FullName)){throw "Shared file absent from manifest: $($item.FullName)"}
            New-Item -ItemType HardLink -Path $dest -Target $item.FullName | Out-Null
            $record=$ManifestByPath[$item.FullName]
            [void]$LinkedFiles.Add([ordered]@{source=$item.FullName;path=$dest;bytes=$record.bytes;sha256=$record.sha256})
        }
    }
}
function Initialize-RunData {
    param([string]$Template,[string]$Destination,$ManifestByPath)
    Assert-NoReparse $Template
    New-Item -ItemType Directory -Path $Destination | Out-Null
    $linked=New-Object Collections.ArrayList
    foreach($item in (Get-ChildItem -LiteralPath $Template -Force)){
        Assert-NoReparse $item.FullName
        $dest=Join-Path $Destination $item.Name
        # Only the read-only TensorRT pack is shared. Model extraction can
        # overwrite existing files, so models and all other entries are copies.
        if($item.PSIsContainer -and $item.Name -eq 'tensorrt'){
            Link-SharedTree $item.FullName $dest $ManifestByPath $linked
        }elseif($item.PSIsContainer){Copy-RealTree $item.FullName $dest}
        else{Copy-Item -LiteralPath $item.FullName -Destination $dest}
    }
    return ,$linked
}
function Test-SharedAssets {
    param([Collections.ArrayList]$LinkedFiles)
    $failures=New-Object Collections.ArrayList
    foreach($record in $LinkedFiles){
        # Check both names: an in-place write affects the kit, while replacing
        # a disposable name can break the link without changing the kit name.
        foreach($path in @($record.source,$record.path)){
            try{
                Assert-NoReparse $path
                $file=Get-Item -LiteralPath $path -Force
                $actual=(Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
                if($file.PSIsContainer -or $file.Length -ne $record.bytes -or $actual -ine $record.sha256){
                    [void]$failures.Add([ordered]@{path=$path;expected_sha256=$record.sha256;actual_sha256=$actual;error='size or hash mismatch'})
                }
            }catch{
                [void]$failures.Add([ordered]@{path=$path;expected_sha256=$record.sha256;actual_sha256=$null;error=$_.Exception.Message})
            }
        }
    }
    return [ordered]@{checked_utc=[DateTime]::UtcNow.ToString('o');unchanged=($failures.Count -eq 0);
        linked_files=$LinkedFiles.Count;checked_paths=2*$LinkedFiles.Count;failures=@($failures.ToArray())}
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

# Optional in-process handoff to the wrapper, including failures before results exist.
if($null -ne $RunState){$RunState.Clear();$RunState.phase='entry'}
$KitPath=(Resolve-Path -LiteralPath $KitPath).Path.TrimEnd('\','/')
if($KitPath.StartsWith('\\')){throw 'Copy the whole kit to a local drive before running; do not benchmark over tsclient.'}
Assert-NoReparse $KitPath
if(Test-Within $KitPath $env:APPDATA){throw 'KitPath must be outside APPDATA.'}
if($null -ne $RunState){$RunState.phase='kit_check'}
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
    $listed[$path]=$record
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
if($null -ne $RunState){$RunState.phase='before_shared_use'}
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
$sharedVolume=Assert-SameNtfsVolume $KitPath $ResultsPath
foreach($tree in @('models','tensorrt')){
    if(-not (Test-Path -LiteralPath (Join-Path $KitPath ('template-data\'+$tree)) -PathType Container)){
        throw "Required template asset tree missing: $tree"
    }
}
New-Item -ItemType Directory -Path $ResultsPath | Out-Null
Copy-Item -LiteralPath $manifestPath -Destination $ResultsPath
Copy-Item -LiteralPath $hashPath -Destination $ResultsPath
$environment=Get-EnvironmentRecord
Write-Json (Join-Path $ResultsPath 'environment-before.json') $environment
if($MachineRole -eq 'sub-pc2' -and $environment.ac_line -ne 'online'){throw 'Sub-PC2 requires verified AC power; see environment-before.json.'}
$inputs=@()
foreach($image in $inputImages){$inputs+= [ordered]@{path=$image;sha256=(Get-FileHash -LiteralPath $image -Algorithm SHA256).Hash.ToLowerInvariant()}}
$configuration=[ordered]@{rounds=$Rounds;order='A,B repeated for each case';models=$Models;backends=$Backends;routes=$Routes;
    target_max_dim=$TargetMaxDim;images=$inputs;synthetic=$Synthetic;warmup=$Warmup;runs=$Runs;kit_manifest_sha256=$expected;
    shared_assets='NTFS hard links: tensorrt only';shared_volume=$sharedVolume}
Write-Json (Join-Path $ResultsPath 'configuration.json') $configuration
$records=New-Object Collections.ArrayList
$sequence=0
foreach($backend in $Backends){foreach($model in $Models){foreach($route in $Routes){
    for($round=1;$round -le $Rounds;$round++){foreach($label in @('A','B')){
        $sequence++
        $runName=('{0:D4}-{1}-{2}-{3}-r{4}-{5}' -f $sequence,$backend,$model,$route,$round,$label)
        $runPath=Join-Path $ResultsPath $runName
        if($null -ne $RunState){$RunState.phase='shared_use'}
        New-Item -ItemType Directory -Path $runPath | Out-Null
        $dataPath=Join-Path $runPath 'data'
        $linkedFiles=Initialize-RunData (Join-Path $KitPath 'template-data') $dataPath $listed
        $jsonPath=Join-Path $runPath 'bench.json'
        $arguments=@('--data-dir',$dataPath,'--json',$jsonPath,'--models',$model,'--backend',$backend,
            '--warmup',[string]$Warmup,'--runs',[string]$Runs)
        foreach($image in $inputImages){$arguments+= @('--image',$image)}
        foreach($spec in $Synthetic){$arguments+= @('--synthetic',$spec)}
        if($route -eq 'capped'){$arguments+= @('--target-max-dim',[string]$TargetMaxDim)}
        $exe=Join-Path $KitPath ('artifacts\'+$label+'\bench_ai.exe')
        $record=[ordered]@{sequence=$sequence;artifact=$label;source_commit=$manifest.artifacts.$label.source_commit;
            backend=$backend;model=$model;route=$route;round=$round;exe=$exe;arguments=$arguments;data_dir=$dataPath;
            started_utc=[DateTime]::UtcNow.ToString('o');exit_code=$null;process_error=$null;shared_assets_unchanged=$null}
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
        }catch{$record.process_error=$_.Exception.Message}finally{$process.Dispose()}
        $record['finished_utc']=[DateTime]::UtcNow.ToString('o')
        $integrity=Test-SharedAssets $linkedFiles
        if($null -ne $RunState){$RunState.phase=$(if($integrity.unchanged){'between_runs'}else{'shared_failed'})}
        Write-Json (Join-Path $runPath 'shared-assets-check.json') $integrity
        $record.shared_assets_unchanged=$integrity.unchanged
        Write-Json (Join-Path $runPath 'invocation.json') $record
        [void]$records.Add($record)
        Write-Json (Join-Path $ResultsPath 'runs.json') @($records.ToArray())
        if(-not $integrity.unchanged){
            Write-Json (Join-Path $ResultsPath 'integrity-failure.json') ([ordered]@{run=$runName;status='shared_assets_changed';check=$integrity})
            throw "Shared asset integrity failed: $runPath. Stop using this kit and preserve the result."
        }
        if($record.process_error -or $record.exit_code -ne 0 -or -not (Test-Path -LiteralPath $jsonPath -PathType Leaf)){
            throw "Benchmark failed or JSON missing: $runPath. Logs and disposable data are retained."
        }
        # Reject malformed JSON immediately. Route/fallback/hash analysis belongs to the observer.
        $null=Get-Content -LiteralPath $jsonPath -Encoding UTF8 -Raw | ConvertFrom-Json
    }}
}}}
Write-Json (Join-Path $ResultsPath 'environment-after.json') (Get-EnvironmentRecord)
if($null -ne $RunState){$RunState.phase='complete'}
Write-Host "Results: $ResultsPath"
Write-Host 'Return the JSON/log handoff described in the guide. Keep the kit unchanged for repeat measurements.'
