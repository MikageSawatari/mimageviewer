# Small disposable-file regressions only. Never starts a benchmark or product.
[CmdletBinding()]
param()
$ErrorActionPreference='Stop'
Set-StrictMode -Version 2
$repo=[IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$runner=Join-Path $PSScriptRoot 'run-upscale-bench-ab.ps1'
$tokens=$null;$errors=$null
$ast=[Management.Automation.Language.Parser]::ParseFile($runner,[ref]$tokens,[ref]$errors)
if($errors.Count){throw 'Runner syntax errors.'}
$names=@('Test-Within','Assert-NoReparse','Copy-RealTree','Get-NtfsVolumeIdentity','Assert-SameNtfsVolume',
    'Link-SharedTree','Initialize-RunData','Test-SharedAssets')
foreach($node in $ast.EndBlock.Statements){
    if($node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -in $names){
        . ([scriptblock]::Create($node.Extent.Text))
    }
}
function Assert-True {
    param([bool]$Value,[string]$Message)
    if(-not $Value){throw $Message}
}
function Remove-FixtureTree {
    param([string]$Path)
    Assert-NoReparse $Path
    foreach($item in (Get-ChildItem -LiteralPath $Path -Force)){
        Assert-NoReparse $item.FullName
        if($item.PSIsContainer){Remove-FixtureTree $item.FullName}
        else{Remove-Item -LiteralPath $item.FullName -Force}
    }
    Remove-Item -LiteralPath $Path -Force
}
$fixture=Join-Path $repo ('.upscale-bench-data-test-'+[Guid]::NewGuid().ToString('N'))
Assert-True (Test-Within $fixture $repo) 'Fixture escapes workspace.'
if(Test-Path -LiteralPath $fixture){throw 'Fixture already exists.'}
New-Item -ItemType Directory -Path $fixture | Out-Null
try{
    $template=Join-Path $fixture 'kit\template-data'
    foreach($dir in @('models','tensorrt\nested','tensorrt-engines','other-cache')){
        New-Item -ItemType Directory -Path (Join-Path $template $dir) -Force | Out-Null
    }
    $contents=@{'models\model.onnx'='model-fixture';'tensorrt\nested\runtime.dll'='pack-fixture';
        'tensorrt-engines\cache.engine'='engine-fixture';'other-cache\state.bin'='state-fixture';
        'onnxruntime.dll'='dml-fixture'}
    foreach($name in $contents.Keys){[IO.File]::WriteAllText((Join-Path $template $name),$contents[$name])}
    $manifest=@{}
    foreach($file in (Get-ChildItem -LiteralPath $template -File -Recurse)){
        $manifest[$file.FullName]=[pscustomobject]@{bytes=$file.Length;sha256=(Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash}
    }
    $destination=Join-Path $fixture 'results\run\data'
    $volume=Assert-SameNtfsVolume (Join-Path $fixture 'kit') $destination
    Assert-True ($volume -like '\\?\Volume{*') 'Missing NTFS volume identity.'
    Assert-True (-not (Test-Path -LiteralPath $destination)) 'Preflight must not create results.'
    New-Item -ItemType Directory -Path (Split-Path -Parent $destination) -Force | Out-Null
    $links=Initialize-RunData $template $destination $manifest
    Assert-True ($links -is [Collections.ArrayList]) 'Linked-file collection lost its type.'
    Assert-True ($links.Count -eq 1) 'Only TensorRT pack files should be linked.'
    Assert-True ((Test-SharedAssets $links).unchanged) 'Unchanged links failed verification.'
    foreach($entry in $links){
        $item=Get-Item -LiteralPath $entry.path
        Assert-True (Test-Within $entry.source (Join-Path $template 'tensorrt')) 'A non-pack file was shared.'
        Assert-True ($item.LinkType -eq 'HardLink') 'Asset is not a hard link.'
        Assert-True (-not ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) 'Asset is a reparse point.'
    }
    foreach($name in @('models\model.onnx','tensorrt-engines\cache.engine','other-cache\state.bin','onnxruntime.dll')){
        [IO.File]::WriteAllText((Join-Path $destination $name),'changed-only-in-run')
        Assert-True ([IO.File]::ReadAllText((Join-Path $template $name)) -eq $contents[$name]) 'Writable entry was shared.'
    }
    Assert-True ((Test-SharedAssets $links).unchanged) 'Writable-copy changes affected shared assets.'
    [IO.File]::WriteAllText((Join-Path $destination 'models\new.onnx'),'new-model')
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $template 'models\new.onnx'))) 'Model directory was shared.'
    $model=Join-Path $destination 'models\model.onnx'
    Remove-Item -LiteralPath $model
    [IO.File]::WriteAllText($model,'replacement')
    Assert-True ([IO.File]::ReadAllText((Join-Path $template 'models\model.onnx')) -eq $contents['models\model.onnx']) 'Model replacement changed the kit.'
    Assert-True ((Test-SharedAssets $links).unchanged) 'Model replacement was included in the shared-pack check.'
    $pack=Join-Path $destination 'tensorrt\nested\runtime.dll'
    Remove-Item -LiteralPath $pack
    [IO.File]::WriteAllText($pack,'replacement')
    $check=Test-SharedAssets $links
    Assert-True (-not $check.unchanged -and $check.failures.Count -eq 1) 'Pack replacement was not detected.'
    Remove-Item -LiteralPath $pack
    New-Item -ItemType HardLink -Path $pack -Target (Join-Path $template 'tensorrt\nested\runtime.dll') | Out-Null
    [IO.File]::WriteAllText($pack,'in-place-mutation')
    $check=Test-SharedAssets $links
    Assert-True (-not $check.unchanged -and $check.failures.Count -eq 2) 'Pack source and destination mutations were not detected.'
    Assert-True ([IO.File]::ReadAllText((Join-Path $template 'tensorrt\nested\runtime.dll')) -eq 'in-place-mutation') 'Fixture hard links did not share bytes.'
    Remove-Item -LiteralPath $pack
    Assert-True (-not (Test-SharedAssets $links).unchanged) 'Missing linked file was not detected.'
    $nativeVolumeFunction=${function:Get-NtfsVolumeIdentity}
    try{
        function Get-NtfsVolumeIdentity {
            param([string]$Path)
            if($Path -eq 'kit'){return 'volume-a'}
            return 'volume-b'
        }
        $rejected=$false
        try{$null=Assert-SameNtfsVolume 'kit' 'results'}catch{
            $rejected=$_.Exception.Message -like '*same NTFS volume*'
        }
        Assert-True $rejected 'Different volumes were accepted.'
    }finally{Set-Item -LiteralPath Function:\Get-NtfsVolumeIdentity -Value $nativeVolumeFunction}
    Write-Output 'PASS: NTFS volume preflight, hard links, independent writable copies, and integrity failures.'
}finally{
    $resolved=[IO.Path]::GetFullPath($fixture)
    if(-not (Test-Within $resolved $repo) -or (Split-Path -Leaf $resolved) -notlike '.upscale-bench-data-test-*'){
        throw 'Refusing fixture cleanup outside the verified workspace path.'
    }
    if(Test-Path -LiteralPath $resolved){Remove-FixtureTree $resolved}
}
