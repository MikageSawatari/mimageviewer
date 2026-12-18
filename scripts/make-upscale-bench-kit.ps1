# Assemble trusted, already-built release artifacts. Never builds or launches them.
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$ArtifactA,
    [Parameter(Mandatory=$true)][string]$ArtifactB,
    [Parameter(Mandatory=$true)][ValidatePattern('^([0-9a-fA-F]{40}|[0-9a-fA-F]{64})$')][string]$SourceCommitA,
    [Parameter(Mandatory=$true)][ValidatePattern('^([0-9a-fA-F]{40}|[0-9a-fA-F]{64})$')][string]$SourceCommitB,
    [string]$ModelsPath,
    [string]$TensorRtPath=(Join-Path $env:APPDATA 'mimageviewer\tensorrt'),
    [string]$EnginesPath=(Join-Path $env:APPDATA 'mimageviewer\tensorrt-engines'),
    [string[]]$Images=@(),
    [string]$OutputPath=('C:\miv-bench-926\kit-'+[DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss')),
    [string]$BuildDescription='release; non-portable; stage-0 isolation enabled',
    [string]$AddonsPath
)
$ErrorActionPreference='Stop'
Set-StrictMode -Version 2
$utf8=New-Object Text.UTF8Encoding($false)
if(-not $ModelsPath){$ModelsPath=Join-Path $PSScriptRoot '..\vendor\models'}
. (Join-Path $PSScriptRoot 'hq-model-test-assets.ps1')
Assert-HqTestModels $ModelsPath

function Assert-NoReparse {
    param([string]$Path)
    $cursor=[IO.Path]::GetFullPath($Path)
    while($cursor){
        if(Test-Path -LiteralPath $cursor){
            $item=Get-Item -LiteralPath $cursor -Force
            if($item.Attributes -band [IO.FileAttributes]::ReparsePoint){throw "Reparse point refused: $cursor"}
        }
        $parent=Split-Path -Parent $cursor
        if($parent -eq $cursor){break}
        $cursor=$parent
    }
}
function Test-Within {
    param([string]$Path,[string]$Root)
    $p=[IO.Path]::GetFullPath($Path).TrimEnd('\','/')
    $r=[IO.Path]::GetFullPath($Root).TrimEnd('\','/')
    return $p.Equals($r,[StringComparison]::OrdinalIgnoreCase) -or $p.StartsWith($r+'\',[StringComparison]::OrdinalIgnoreCase)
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

function Get-HqBenchCatalog {
    # Same catalog extraction as tools/hq_model/build_hq_addon.py, without a second model table.
    $text=Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\src\ai\model_catalog.rs') -Raw -Encoding UTF8
    $rows=@{}
    foreach($row in ($text -split '    BuiltinModelDescriptor \{' | Select-Object -Skip 1)){
        if($row -notmatch 'location:\s*ModelLocation::HqPack(?:Extra)?\("([^"]+)"\)'){continue}
        $name=$Matches[1]
        if($rows.ContainsKey($name) -or $name -notmatch '^[A-Za-z0-9_-]+\.onnx$'){throw 'Invalid HQ catalog filename.'}
        if($row -notmatch 'download:\s*Some\(DownloadIdentity\s*\{\s*bytes:\s*([\d_]+),\s*sha256:\s*"([0-9a-f]{64})"'){throw 'HQ catalog identity missing.'}
        $bytes=[long]($Matches[1].Replace('_',''));$hash=$Matches[2]
        if($row -notmatch 'license:\s*"([^"]+)"'){throw 'HQ catalog license missing.'}
        $rows[$name]=@{bytes=$bytes;sha256=$hash;license=$Matches[1]}
    }
    if(-not $rows.Count){throw 'Empty HQ catalog.'}
    return $rows
}
function Assert-HqJsonFields($Value,$Required,$Optional=@()) {
    if($null -eq $Value -or $Value -isnot [pscustomobject]){throw 'Expected HQ JSON object.'}
    $names=@($Value.PSObject.Properties.Name)
    foreach($name in $Required){if($name -cnotin $names){throw "Missing HQ JSON field: $name"}}
    foreach($name in $names){if($name -cnotin (@($Required)+@($Optional))){throw "Unknown HQ JSON field: $name"}}
}
function Read-HqBenchJson($Path) {
    # Same manifest byte limit as addon::read_pack_manifest; inspect before reading.
    $file=Get-Item -LiteralPath $Path -Force
    if($file.PSIsContainer -or $file.Length -gt 262144){throw "HQ JSON exceeds 256 KiB or is not a file: $Path"}
    Get-Content -LiteralPath $Path -Raw -Encoding UTF8 | ConvertFrom-Json
}
function Assert-HqJsonStrings($Value,$Names) {
    foreach($name in $Names){if($Value.$name -isnot [string]){throw "HQ JSON field must be a string: $name"}}
}
function Assert-DownloadedHqAddons {
    param([string]$Source)
    # Match resolve(FileSizes), including index/catalog identities; reject links before writing the kit.
    $pending=New-Object 'Collections.Generic.Queue[string]';$pending.Enqueue($Source)
    while($pending.Count){
        $path=$pending.Dequeue();Assert-NoReparse $path
        foreach($item in Get-ChildItem -LiteralPath $path -Force){
            Assert-NoReparse $item.FullName
            if($item.PSIsContainer){$pending.Enqueue($item.FullName)}
        }
    }
    $root=Join-Path $Source 'hq-models'
    $pointer=Read-HqBenchJson (Join-Path $root 'active.json')
    Assert-HqJsonFields $pointer @('schema','model_id')
    Assert-HqJsonStrings $pointer @('model_id')
    $contract=Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\src\hq_model_addon.rs') -Raw -Encoding UTF8
    if($contract -notmatch 'pub const MODEL_ID: &str = "([^"]+)"'){throw 'HQ model ID missing from source.'}
    $modelId=$Matches[1]
    if(($pointer.schema -isnot [long] -and $pointer.schema -isnot [int]) -or $pointer.schema -ne 1 -or $pointer.model_id -cne $modelId){throw 'Invalid HQ active pointer.'}
    $pack=Join-Path $root ('packs\'+$modelId)
    if(-not (Test-Path -LiteralPath (Join-Path $pack 'INSTALL_OK') -PathType Leaf)){throw 'HQ downloaded pack has no INSTALL_OK.'}
    $index=Read-HqBenchJson (Join-Path $pack 'hq-model-index.json')
    Assert-HqJsonFields $index @('schema','model_id','files')
    Assert-HqJsonStrings $index @('model_id')
    $rows=Get-HqBenchCatalog
    if(($index.schema -isnot [long] -and $index.schema -isnot [int]) -or $index.schema -ne 1 -or $index.model_id -cne $modelId -or $index.files -isnot [array] -or @($index.files).Count -ne $rows.Count+2){throw 'Invalid HQ installed index identity/file count.'}
    $seen=@{}
    foreach($file in $index.files){
        Assert-HqJsonFields $file @('name','kind','bytes','sha256','license') @('parts')
        Assert-HqJsonStrings $file @('name','kind','sha256','license')
        $parts=$file.PSObject.Properties['parts']
        if($null -ne $parts -and ($parts.Value -isnot [array] -or @($parts.Value).Count)){throw 'Invalid HQ split assets.'}
        $name=[string]$file.name
        if(($file.bytes -isnot [long] -and $file.bytes -isnot [int]) -or $file.license -isnot [string] -or $name -notmatch '^[A-Za-z0-9_-]+(?:\.onnx)?$' -or $seen.ContainsKey($name) -or $file.sha256 -notmatch '^[0-9a-fA-F]{64}$'){throw 'Invalid/duplicate HQ index file.'}
        $seen[$name]=$true
        if($name -cin $rows.Keys){
            $expected=$rows[$name]
            if($file.kind -cne 'model' -or $file.bytes -ne $expected.bytes -or $file.sha256 -cne $expected.sha256 -or $file.license -cne $expected.license){throw "HQ catalog mismatch: $name"}
        }elseif($name -ceq 'LICENSE' -or $name -ceq 'NOTICE'){
            if($file.kind -cne $name.ToLowerInvariant() -or $file.bytes -le 0 -or $file.bytes -gt 262144){throw 'Invalid HQ LICENSE/NOTICE.'}
        }else{throw "Unexpected HQ file: $name"}
        $path=Join-Path $pack $name
        if(-not (Test-Path -LiteralPath $path -PathType Leaf) -or (Get-Item -LiteralPath $path).Length -ne $file.bytes){throw "HQ pack file missing/size mismatch: $name"}
    }
    foreach($name in @($rows.Keys)+@('LICENSE','NOTICE')){if(-not $seen.ContainsKey($name)){throw "Missing HQ index entry: $name"}}
}

$ArtifactA=(Resolve-Path -LiteralPath $ArtifactA).Path
$ArtifactB=(Resolve-Path -LiteralPath $ArtifactB).Path
$ModelsPath=(Resolve-Path -LiteralPath $ModelsPath).Path
$TensorRtPath=(Resolve-Path -LiteralPath $TensorRtPath).Path
$OutputPath=[IO.Path]::GetFullPath($OutputPath)
if($OutputPath.StartsWith('\\')){throw 'OutputPath must be on a local drive; copy the finished kit over RDP afterward.'}
Assert-NoReparse $OutputPath
if(Test-Within $OutputPath $env:APPDATA){throw 'OutputPath must be outside APPDATA.'}
if(Test-Path -LiteralPath $OutputPath){throw "OutputPath already exists: $OutputPath"}
$sources=@($ArtifactA,$ArtifactB,$ModelsPath,$TensorRtPath)
if(Test-Path -LiteralPath $EnginesPath){$EnginesPath=(Resolve-Path -LiteralPath $EnginesPath).Path;$sources+= $EnginesPath}
if($AddonsPath){$AddonsPath=(Resolve-Path -LiteralPath $AddonsPath).Path;$sources+= $AddonsPath}
foreach($source in $sources){
    Assert-NoReparse $source
    if(-not (Test-Path -LiteralPath $source -PathType Container)){throw "Source is not a directory: $source"}
    if((Test-Within $OutputPath $source) -or (Test-Within $source $OutputPath)){throw "OutputPath overlaps source: $source"}
}
if($AddonsPath){Assert-DownloadedHqAddons $AddonsPath}
$required=@('bench_ai.exe','mimageviewer-core.exe','avcodec-61.dll','avformat-61.dll','avutil-59.dll',
    'avfilter-10.dll','swscale-8.dll','swresample-5.dll','msvcp140.dll','msvcp140_1.dll','vcruntime140.dll','vcruntime140_1.dll')
foreach($source in @($ArtifactA,$ArtifactB)){
    foreach($name in $required){
        $path=Join-Path $source $name
        Assert-NoReparse $path
        if(-not (Test-Path -LiteralPath $path -PathType Leaf)){throw "Required artifact missing: $path"}
    }
}
$resolvedImages=@()
foreach($image in $Images){
    $path=(Resolve-Path -LiteralPath $image).Path
    Assert-NoReparse $path
    if(-not (Test-Path -LiteralPath $path -PathType Leaf)){throw "Not an image file: $path"}
    $resolvedImages+= $path
}

New-Item -ItemType Directory -Path $OutputPath | Out-Null
# Keep offline HQ preflight usable when the UI runner is copied to the sub-PC kit.
# These are source tables/tools only; no build or application startup is involved.
$repoRoot=Split-Path -Parent $PSScriptRoot
foreach($relative in @('scripts\hq-model-test-assets.ps1','tools\hq_model\prepare_test_models.py',
    'tools\hq_model\build_hq_addon.py','src\ai\model_catalog.rs','src\hq_model_addon.rs')){
    $destination=Join-Path $OutputPath $relative
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $destination) | Out-Null
    $toolSource=Join-Path $repoRoot $relative
    Assert-NoReparse $toolSource
    Copy-Item -LiteralPath $toolSource -Destination $destination
}
foreach($label in @('A','B')){
    $source=if($label -eq 'A'){$ArtifactA}else{$ArtifactB}
    $dest=Join-Path $OutputPath ('artifacts\'+$label)
    New-Item -ItemType Directory -Path $dest -Force | Out-Null
    # Copy all root-level DLLs from this trusted artifact, including transitive dependencies.
    $files=@(Get-Item -LiteralPath (Join-Path $source 'bench_ai.exe'))+
        @(Get-Item -LiteralPath (Join-Path $source 'mimageviewer-core.exe'))+
        @(Get-ChildItem -LiteralPath $source -Filter '*.dll' -File -Force)
    foreach($file in $files){Assert-NoReparse $file.FullName;Copy-Item -LiteralPath $file.FullName -Destination $dest}
}
Copy-RealTree $ModelsPath (Join-Path $OutputPath 'template-data\models')
Copy-RealTree $TensorRtPath (Join-Path $OutputPath 'template-data\tensorrt')
if($AddonsPath){Copy-RealTree $AddonsPath (Join-Path $OutputPath 'template-data\addons')}
$copiedEngines=Test-Path -LiteralPath $EnginesPath -PathType Container
if($copiedEngines){Copy-RealTree $EnginesPath (Join-Path $OutputPath 'template-data\tensorrt-engines')}
$imageRecords=@()
for($i=0;$i -lt $resolvedImages.Count;$i++){
    $relative='images\'+('{0:D3}-' -f ($i+1))+[IO.Path]::GetFileName($resolvedImages[$i])
    New-Item -ItemType Directory -Path (Join-Path $OutputPath 'images') -Force | Out-Null
    Copy-Item -LiteralPath $resolvedImages[$i] -Destination (Join-Path $OutputPath $relative)
    $imageRecords+= [ordered]@{path=$relative;source=$resolvedImages[$i]}
}
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'run-upscale-bench-ab.ps1') -Destination $OutputPath
$guide=Join-Path $PSScriptRoot '..\docs\upscale-speed-926-bench.md'
Copy-Item -LiteralPath $guide -Destination $OutputPath
$records=@(Get-ChildItem -LiteralPath $OutputPath -File -Recurse -Force | Sort-Object FullName | ForEach-Object {
    [ordered]@{path=$_.FullName.Substring($OutputPath.TrimEnd('\').Length+1);bytes=$_.Length;
        sha256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()}
})
$manifest=[ordered]@{
    schema_version=1;created_utc=[DateTime]::UtcNow.ToString('o');build_description=$BuildDescription
    artifacts=@{A=@{source_commit=$SourceCommitA;source_folder=$ArtifactA};B=@{source_commit=$SourceCommitB;source_folder=$ArtifactB}}
    template=@{models_source=$ModelsPath;tensorrt_source=$TensorRtPath;engines_source=$EnginesPath;engines_copied=$copiedEngines}
    images=$imageRecords;files=$records
}
$manifestPath=Join-Path $OutputPath 'kit-manifest.json'
if($AddonsPath){$manifest.template['addons_source']=$AddonsPath}
[IO.File]::WriteAllText($manifestPath,($manifest | ConvertTo-Json -Depth 12),$utf8)
$digest=(Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash.ToLowerInvariant()
[IO.File]::WriteAllText((Join-Path $OutputPath 'kit-manifest.sha256'),$digest+"`n",$utf8)
Write-Host "Kit: $OutputPath"
Write-Host "Manifest SHA256: $digest"
Write-Host 'No executable was launched. APPDATA sources were read only.'
