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
    # Exercise the real kit maker with tiny data. Stub only its unrelated legacy
    # HQ/python preflight and catalog sizes in a private source copy; never run an exe.
    $makerRoot=Join-Path $fixture 'maker'
    foreach($relative in @('scripts\make-upscale-bench-kit.ps1','scripts\run-upscale-bench-ab.ps1',
        'tools\hq_model\prepare_test_models.py','tools\hq_model\build_hq_addon.py',
        'src\hq_model_addon.rs','docs\upscale-speed-926-bench.md')){
        $dest=Join-Path $makerRoot $relative
        New-Item -ItemType Directory -Path (Split-Path -Parent $dest) -Force | Out-Null
        Copy-Item -LiteralPath (Join-Path $repo $relative) -Destination $dest
    }
    [IO.File]::WriteAllText((Join-Path $makerRoot 'scripts\hq-model-test-assets.ps1'),'function Assert-HqTestModels { param([string]$Source) }')
    New-Item -ItemType Directory -Path (Join-Path $makerRoot 'src\ai') -Force | Out-Null
    $inputs=Join-Path $fixture 'maker-inputs'
    foreach($dir in @('artifact','models','tensorrt','addons\hq-models\packs\hq-model-v1')){
        New-Item -ItemType Directory -Path (Join-Path $inputs $dir) -Force | Out-Null
    }
    foreach($name in @('bench_ai.exe','mimageviewer-core.exe','avcodec-61.dll','avformat-61.dll','avutil-59.dll',
        'avfilter-10.dll','swscale-8.dll','swresample-5.dll','msvcp140.dll','msvcp140_1.dll','vcruntime140.dll','vcruntime140_1.dll')){
        [IO.File]::WriteAllText((Join-Path $inputs ('artifact\'+$name)),'not executable')
    }
    [IO.File]::WriteAllText((Join-Path $inputs 'models\legacy.onnx'),'legacy')
    [IO.File]::WriteAllText((Join-Path $inputs 'tensorrt\runtime.dll'),'runtime')
    $addons=Join-Path $inputs 'addons';$hq=Join-Path $addons 'hq-models';$pack=Join-Path $hq 'packs\hq-model-v1'
    $utf8=New-Object Text.UTF8Encoding($false)
    [IO.File]::WriteAllText((Join-Path $hq 'active.json'),'{"schema":1,"model_id":"hq-model-v1"}',$utf8)
    [IO.File]::WriteAllText((Join-Path $pack 'INSTALL_OK'),"1`n",$utf8)
    $files=@()
    foreach($name in @('extra.onnx','LICENSE','NOTICE')){
        $file=Join-Path $pack $name;[IO.File]::WriteAllText($file,'data',$utf8)
        $hash=(Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
        $kind=if($name -eq 'extra.onnx'){'model'}else{$name.ToLowerInvariant()}
        $files+=[ordered]@{name=$name;bytes=4;sha256=$hash;license='test';kind=$kind;parts=@()}
    }
    $index=[ordered]@{schema=1;model_id='hq-model-v1';files=$files}
    [IO.File]::WriteAllText((Join-Path $pack 'hq-model-index.json'),(ConvertTo-Json -InputObject $index -Depth 8),$utf8)
    $catalog='    BuiltinModelDescriptor { location: ModelLocation::HqPackExtra("extra.onnx"), license: "test", download: Some(DownloadIdentity { bytes: 4, sha256: "'+$hash+'" }), },'
    [IO.File]::WriteAllText((Join-Path $makerRoot 'src\ai\model_catalog.rs'),$catalog,$utf8)
    $kitArgs=@{ArtifactA=(Join-Path $inputs 'artifact');ArtifactB=(Join-Path $inputs 'artifact');
        SourceCommitA=('a'*40);SourceCommitB=('a'*40);ModelsPath=(Join-Path $inputs 'models');
        TensorRtPath=(Join-Path $inputs 'tensorrt');EnginesPath=(Join-Path $inputs 'no-engines')}
    $maker=Join-Path $makerRoot 'scripts\make-upscale-bench-kit.ps1'
    $kitArgs.OutputPath=Join-Path $fixture 'kit-without-addons'
    & $maker @kitArgs
    $manifestJson=Get-Content -LiteralPath (Join-Path $kitArgs.OutputPath 'kit-manifest.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $kitArgs.OutputPath 'template-data\addons'))) 'Omitted AddonsPath added a tree.'
    Assert-True (-not ($manifestJson.template.PSObject.Properties.Name -contains 'addons_source')) 'Omitted AddonsPath changed template metadata.'
    # Preserve all ten original positional parameters when AddonsPath is omitted.
    $legacyImage=Join-Path $inputs 'legacy-image.png'
    [IO.File]::WriteAllText($legacyImage,'image fixture; never decoded')
    $legacyOutput=Join-Path $fixture 'kit-legacy-positional'
    & $maker $kitArgs.ArtifactA $kitArgs.ArtifactB $kitArgs.SourceCommitA $kitArgs.SourceCommitB `
        $kitArgs.ModelsPath $kitArgs.TensorRtPath $kitArgs.EnginesPath @($legacyImage) $legacyOutput 'legacy positional build'
    $legacy=Get-Content -LiteralPath (Join-Path $legacyOutput 'kit-manifest.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    Assert-True ($legacy.template.models_source -eq $kitArgs.ModelsPath -and $legacy.template.tensorrt_source -eq $kitArgs.TensorRtPath) 'Legacy positional asset paths shifted.'
    Assert-True ($legacy.template.engines_source -eq $kitArgs.EnginesPath -and $legacy.build_description -eq 'legacy positional build') 'Legacy trailing parameters shifted.'
    Assert-True (@($legacy.images).Count -eq 1 -and $legacy.images[0].source -eq $legacyImage) 'Legacy positional Images shifted.'
    Assert-True (-not (Test-Path -LiteralPath (Join-Path $legacyOutput 'template-data\addons'))) 'Legacy positional omission added addons.'
    Assert-True (-not ($legacy.template.PSObject.Properties.Name -contains 'addons_source')) 'Legacy positional omission added metadata.'
    $kitArgs.AddonsPath=$addons;$kitArgs.OutputPath=Join-Path $fixture 'kit-with-addons'
    & $maker @kitArgs
    $manifestJson=Get-Content -LiteralPath (Join-Path $kitArgs.OutputPath 'kit-manifest.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    Assert-True ($manifestJson.template.addons_source -eq $addons) 'Addons source not recorded.'
    $addonRecords=@($manifestJson.files | Where-Object {$_.path -like 'template-data\addons\*'})
    Assert-True ($addonRecords.Count -eq 6) 'Downloaded HQ file set absent from manifest.'
    foreach($record in $addonRecords){
        $file=Join-Path $kitArgs.OutputPath $record.path
        Assert-True ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ieq $record.sha256) 'Addon manifest hash differs.'
    }
    $kitTemplate=Join-Path $kitArgs.OutputPath 'template-data';$byPath=@{}
    foreach($record in $manifestJson.files){$byPath[(Join-Path $kitArgs.OutputPath $record.path)]=$record}
    $runData=Join-Path $fixture 'addon-run-data';$addonLinks=Initialize-RunData $kitTemplate $runData $byPath
    $extra='addons\hq-models\packs\hq-model-v1\extra.onnx'
    [IO.File]::WriteAllText((Join-Path $runData $extra),'run edit')
    Assert-True ([IO.File]::ReadAllText((Join-Path $kitTemplate $extra)) -eq 'data') 'Run addon write changed the kit.'
    Assert-True ([IO.File]::ReadAllText((Join-Path $pack 'extra.onnx')) -eq 'data') 'Kit addon copy changed its source.'
    Assert-True ($addonLinks.Count -eq 1) 'Addons must not be hard-linked.'
    # Exactly 256 KiB is allowed; padding is valid JSON whitespace, not malformed input.
    $pointerJson='{"schema":1,"model_id":"hq-model-v1"}'
    $indexJson=ConvertTo-Json -InputObject $index -Depth 8
    [IO.File]::WriteAllText((Join-Path $hq 'active.json'),$pointerJson.PadRight(262144),$utf8)
    [IO.File]::WriteAllText((Join-Path $pack 'hq-model-index.json'),$indexJson.PadRight(262144),$utf8)
    $kitArgs.OutputPath=Join-Path $fixture 'kit-json-at-limit'
    & $maker @kitArgs
    Assert-True (Test-Path -LiteralPath (Join-Path $kitArgs.OutputPath 'kit-manifest.json')) '256 KiB JSON rejected.'
    [IO.File]::WriteAllText((Join-Path $hq 'active.json'),$pointerJson,$utf8)
    [IO.File]::WriteAllText((Join-Path $pack 'hq-model-index.json'),$indexJson,$utf8)
    foreach($failure in @('sentinel','pointer','index','unknown-index-field','catalog','missing-model','size','overlap',
        'oversized-pointer','oversized-index','pointer-id-array','index-id-array','name-array','kind-array','sha256-array','license-array')){
        $kitArgs.OutputPath=Join-Path $fixture ('invalid-addons-'+$failure)
        try{
            switch($failure){
                'sentinel' {Remove-Item -LiteralPath (Join-Path $pack 'INSTALL_OK')}
                'pointer' {[IO.File]::WriteAllText((Join-Path $hq 'active.json'),'{"schema":1,"model_id":"../escape"}',$utf8)}
                'index' {[IO.File]::WriteAllText((Join-Path $pack 'hq-model-index.json'),'{bad json',$utf8)}
                'oversized-pointer' {[IO.File]::WriteAllText((Join-Path $hq 'active.json'),$pointerJson.PadRight(262145),$utf8)}
                'oversized-index' {[IO.File]::WriteAllText((Join-Path $pack 'hq-model-index.json'),$indexJson.PadRight(262145),$utf8)}
                'pointer-id-array' {[IO.File]::WriteAllText((Join-Path $hq 'active.json'),'{"schema":1,"model_id":["hq-model-v1"]}',$utf8)}
                'index-id-array' {
                    $bad=ConvertFrom-Json $indexJson;$bad.model_id=@('hq-model-v1')
                    [IO.File]::WriteAllText((Join-Path $pack 'hq-model-index.json'),(ConvertTo-Json -InputObject $bad -Depth 8),$utf8)
                }
                {$_ -in @('name-array','kind-array','sha256-array','license-array')} {
                    $bad=ConvertFrom-Json $indexJson;$field=$failure.Replace('-array','')
                    $bad.files[0].$field=@($bad.files[0].$field)
                    [IO.File]::WriteAllText((Join-Path $pack 'hq-model-index.json'),(ConvertTo-Json -InputObject $bad -Depth 8),$utf8)
                }
                'unknown-index-field' {
                    $bad=ConvertFrom-Json (ConvertTo-Json -InputObject $index -Depth 8)
                    $bad | Add-Member -NotePropertyName unexpected -NotePropertyValue 1
                    [IO.File]::WriteAllText((Join-Path $pack 'hq-model-index.json'),(ConvertTo-Json -InputObject $bad -Depth 8),$utf8)
                }
                'catalog' {
                    $bad=ConvertFrom-Json (ConvertTo-Json -InputObject $index -Depth 8)
                    $bad.files[0].sha256='0'*64
                    [IO.File]::WriteAllText((Join-Path $pack 'hq-model-index.json'),(ConvertTo-Json -InputObject $bad -Depth 8),$utf8)
                }
                'missing-model' {Remove-Item -LiteralPath (Join-Path $pack 'extra.onnx')}
                'size' {[IO.File]::WriteAllText((Join-Path $pack 'extra.onnx'),'wrong size',$utf8)}
                'overlap' {$kitArgs.OutputPath=Join-Path $addons 'kit-inside-source'}
            }
            $rejected=$false;try{& $maker @kitArgs}catch{$rejected=$true}
            Assert-True $rejected ('Invalid addons accepted: '+$failure)
            Assert-True (-not (Test-Path -LiteralPath $kitArgs.OutputPath)) 'Rejected addons created a partial kit.'
        }finally{
            [IO.File]::WriteAllText((Join-Path $pack 'INSTALL_OK'),"1`n",$utf8)
            [IO.File]::WriteAllText((Join-Path $hq 'active.json'),'{"schema":1,"model_id":"hq-model-v1"}',$utf8)
            [IO.File]::WriteAllText((Join-Path $pack 'hq-model-index.json'),(ConvertTo-Json -InputObject $index -Depth 8),$utf8)
            [IO.File]::WriteAllText((Join-Path $pack 'extra.onnx'),'data',$utf8)
        }
    }
    Write-Output 'PASS: NTFS isolation/integrity; optional addons kit creation, downloaded pack validation, and writable addon copies.'
}finally{
    $resolved=[IO.Path]::GetFullPath($fixture)
    if(-not (Test-Within $resolved $repo) -or (Split-Path -Leaf $resolved) -notlike '.upscale-bench-data-test-*'){
        throw 'Refusing fixture cleanup outside the verified workspace path.'
    }
    if(Test-Path -LiteralPath $resolved){Remove-FixtureTree $resolved}
}
