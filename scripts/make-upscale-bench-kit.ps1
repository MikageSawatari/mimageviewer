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
    [string]$BuildDescription='release; non-portable; stage-0 isolation enabled'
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
foreach($source in $sources){
    Assert-NoReparse $source
    if(-not (Test-Path -LiteralPath $source -PathType Container)){throw "Source is not a directory: $source"}
    if((Test-Within $OutputPath $source) -or (Test-Within $source $OutputPath)){throw "OutputPath overlaps source: $source"}
}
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
[IO.File]::WriteAllText($manifestPath,($manifest | ConvertTo-Json -Depth 12),$utf8)
$digest=(Get-FileHash -LiteralPath $manifestPath -Algorithm SHA256).Hash.ToLowerInvariant()
[IO.File]::WriteAllText((Join-Path $OutputPath 'kit-manifest.sha256'),$digest+"`n",$utf8)
Write-Host "Kit: $OutputPath"
Write-Host "Manifest SHA256: $digest"
Write-Host 'No executable was launched. APPDATA sources were read only.'
