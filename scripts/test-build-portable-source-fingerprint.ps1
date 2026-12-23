[CmdletBinding()]
param(
    [switch] $Probe,
    [string] $ProbeOutput
)

$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$buildScript = Join-Path $PSScriptRoot 'build-portable.ps1'

function Import-FunctionFromScript {
    param(
        [string] $Path,
        [string] $Name
    )

    $tokens = $null
    $errors = $null
    $ast = [System.Management.Automation.Language.Parser]::ParseFile($Path, [ref] $tokens, [ref] $errors)
    if ($errors.Count -ne 0) {
        throw "failed to parse ${Path}: $($errors[0].Message)"
    }
    $definition = $ast.FindAll({
            param($node)
            $node -is [System.Management.Automation.Language.FunctionDefinitionAst] -and
            $node.Name -ceq $Name
        }, $true)
    if ($definition.Count -ne 1) {
        throw "expected exactly one function ${Name} in ${Path}, found $($definition.Count)"
    }
    Set-Item -Path "Function:script:$Name" -Value $definition[0].Body.GetScriptBlock()
}

foreach ($functionName in @(
        'Get-NormalizedPath',
        'Get-MivOrdinalUniquePaths',
        'Get-MivSourceFingerprintRecords',
        'Get-MivSourceFingerprint',
        'Write-SmokeBuildManifest',
        'Assert-SmokeBuildManifest'
    )) {
    Import-FunctionFromScript $buildScript $functionName
}

$representativeInput = @('x/a-b', 'x/ab', 'x/a_b', 'x/A', 'x/a', 'x/A')
$representativeExpected = @('x/A', 'x/a', 'x/a-b', 'x/a_b', 'x/ab')

function Assert-ExactSequence {
    param(
        [object[]] $Actual,
        [object[]] $Expected,
        [string] $Label
    )

    if ($Actual.Count -ne $Expected.Count) {
        throw "${Label}: count $($Actual.Count), expected $($Expected.Count)"
    }
    for ($index = 0; $index -lt $Expected.Count; $index++) {
        if (-not [System.StringComparer]::Ordinal.Equals([string] $Actual[$index], [string] $Expected[$index])) {
            throw "${Label}: item ${index} '$($Actual[$index])', expected '$($Expected[$index])'"
        }
    }
}

Assert-ExactSequence @(Get-MivOrdinalUniquePaths $representativeInput) $representativeExpected 'ordinal representative'

$originalCulture = [System.Threading.Thread]::CurrentThread.CurrentCulture
$originalUICulture = [System.Threading.Thread]::CurrentThread.CurrentUICulture
try {
    foreach ($cultureName in @('ja-JP', 'en-US', 'tr-TR')) {
        $culture = [System.Globalization.CultureInfo]::GetCultureInfo($cultureName)
        [System.Threading.Thread]::CurrentThread.CurrentCulture = $culture
        [System.Threading.Thread]::CurrentThread.CurrentUICulture = $culture
        Assert-ExactSequence @(Get-MivOrdinalUniquePaths $representativeInput) $representativeExpected "ordinal $cultureName"
    }
}
finally {
    [System.Threading.Thread]::CurrentThread.CurrentCulture = $originalCulture
    [System.Threading.Thread]::CurrentThread.CurrentUICulture = $originalUICulture
}

$records = @(Get-MivSourceFingerprintRecords $repoRoot)
$fingerprint = Get-MivSourceFingerprint $repoRoot
$licensePrefix = "AI-MODELS-LICENSE.txt`t"
if ($records.Where({ $_.StartsWith($licensePrefix, [StringComparison]::Ordinal) }).Count -ne 1) {
    throw 'AI-MODELS-LICENSE.txt is missing from the portable source fingerprint'
}
# Change a disposable repository copy, never the manager-owned root notice.
$fixtureParent = [IO.Path]::GetFullPath([IO.Path]::GetTempPath()).TrimEnd('\')
$licenseFixture = Join-Path $fixtureParent ('miv-license-fingerprint-' + [Guid]::NewGuid().ToString('N'))
try {
    [IO.Directory]::CreateDirectory((Join-Path $licenseFixture 'htdocs\mimageviewer\manual\sound')) | Out-Null
    & git -c init.templateDir= init --quiet $licenseFixture
    if ($LASTEXITCODE -ne 0) { throw 'failed to initialize the license fingerprint fixture' }
    $licenseCopy = Join-Path $licenseFixture 'AI-MODELS-LICENSE.txt'
    [IO.File]::Copy((Join-Path $repoRoot 'AI-MODELS-LICENSE.txt'), $licenseCopy)
    $beforeLicenseChange = Get-MivSourceFingerprint $licenseFixture
    [IO.File]::AppendAllText($licenseCopy, "`nfingerprint-probe`n")
    if ([StringComparer]::Ordinal.Equals($beforeLicenseChange, (Get-MivSourceFingerprint $licenseFixture))) {
        throw 'an AI-MODELS-LICENSE.txt change did not invalidate portable reuse'
    }
}
finally {
    if (Test-Path -LiteralPath $licenseFixture) {
        $resolvedFixture = (Resolve-Path -LiteralPath $licenseFixture).Path
        if (-not [StringComparer]::OrdinalIgnoreCase.Equals($resolvedFixture, $licenseFixture) -or
            -not [StringComparer]::OrdinalIgnoreCase.Equals([IO.Path]::GetDirectoryName($resolvedFixture), $fixtureParent)) {
            throw 'refusing to remove an unexpected license fingerprint fixture path'
        }
        $fixtureItems = @((Get-Item -LiteralPath $resolvedFixture -Force)) + @(Get-ChildItem -LiteralPath $resolvedFixture -Recurse -Force)
        if (@($fixtureItems | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }).Count -ne 0) {
            throw 'refusing to remove a license fingerprint fixture containing reparse points'
        }
        Remove-Item -LiteralPath $resolvedFixture -Recurse -Force
    }
}
$hostPrefix = "crates/browser-host/src/main.rs`t"
if ($records.Where({ $_.StartsWith($hostPrefix, [System.StringComparison]::Ordinal) }).Count -ne 1) {
    throw 'browser818_bundle: browser host is missing from the portable source fingerprint'
}
# browser818_bundle: changing only the host must invalidate -SkipBuild reuse.
$manifestFixtures = @(1..7 | ForEach-Object { [System.IO.Path]::GetTempFileName() })
try {
    for ($index = 1; $index -lt $manifestFixtures.Count; $index++) {
        [System.IO.File]::WriteAllText($manifestFixtures[$index], "artifact-$index")
    }
    $manifestArgs = @{
        Path = $manifestFixtures[0]
        CorePath = $manifestFixtures[1]
        RemotePath = $manifestFixtures[2]
        EpubWorkerPath = $manifestFixtures[3]
        McpPath = $manifestFixtures[4]
        MusicvideoPath = $manifestFixtures[5]
        BrowserHostPath = $manifestFixtures[6]
    }
    Write-SmokeBuildManifest @manifestArgs -SourceFingerprint $fingerprint
    Assert-SmokeBuildManifest @manifestArgs -ExpectedSourceFingerprint $fingerprint
    [System.IO.File]::WriteAllText($manifestFixtures[6], 'changed-host')
    $rejected = $false
    try { Assert-SmokeBuildManifest @manifestArgs -ExpectedSourceFingerprint $fingerprint }
    catch { $rejected = $_.Exception.Message.Contains('diagnostic artifact hash does not match') }
    if (-not $rejected) { throw 'browser818_bundle: stale browser host hash was accepted' }
}
finally {
    foreach ($file in $manifestFixtures) { Remove-Item -LiteralPath $file -Force }
}
$eguiCargoPrefix = "vendor/egui/Cargo.toml`t"
if ($records.Where({ $_.StartsWith($eguiCargoPrefix, [System.StringComparison]::Ordinal) }).Count -ne 1) {
    throw 'vendor/egui/Cargo.toml is missing from the portable source fingerprint'
}

$manualInputs = @(Get-ChildItem -LiteralPath (Join-Path $repoRoot 'htdocs\mimageviewer\manual'), (Join-Path $repoRoot 'htdocs\mimageviewer\manual\sound') -Filter '*.html' -File |
    Where-Object { $_.Name -cne 'changelog.html' })
foreach ($manual in $manualInputs) {
    $relative = $manual.FullName.Substring($repoRoot.Length + 1).Replace('\', '/') + "`t"
    if ($records.Where({ $_.StartsWith($relative, [StringComparison]::Ordinal) }).Count -ne 1) {
        throw "bundled help missing from portable fingerprint: $relative"
    }
}
$manualProbe = Join-Path $repoRoot ('htdocs\mimageviewer\manual\.miv-help-probe-' + [Guid]::NewGuid().ToString('N') + '.html')
try {
    [IO.File]::WriteAllText($manualProbe, '<main class="content"><h1>Probe</h1></main>')
    if ((Get-MivSourceFingerprint $repoRoot) -eq $fingerprint) {
        throw 'a bundled help change did not invalidate portable reuse'
    }
} finally {
    if (Test-Path -LiteralPath $manualProbe) { Remove-Item -LiteralPath $manualProbe -Force }
}

$eguiProbe = Join-Path $repoRoot ("vendor\egui\.miv-source-fingerprint-{0}.tmp" -f [Guid]::NewGuid().ToString('N'))
try {
    [System.IO.File]::WriteAllText(
        $eguiProbe,
        'fingerprint-probe',
        (New-Object System.Text.UTF8Encoding($false))
    )
    $changedFingerprint = Get-MivSourceFingerprint $repoRoot
    if ([System.StringComparer]::Ordinal.Equals($fingerprint, $changedFingerprint)) {
        throw 'a vendor/egui source change did not change the portable source fingerprint'
    }
}
finally {
    if (Test-Path -LiteralPath $eguiProbe -PathType Leaf) {
        Remove-Item -LiteralPath $eguiProbe -Force
    }
}
if (-not [System.StringComparer]::Ordinal.Equals($fingerprint, (Get-MivSourceFingerprint $repoRoot))) {
    throw 'portable source fingerprint did not return to its original value after the probe'
}
if ($Probe) {
    if (-not $ProbeOutput) {
        throw '-ProbeOutput is required with -Probe'
    }
    $payload = [ordered]@{
        shell = [string] $PSVersionTable.PSVersion
        representative = $representativeExpected
        records = $records
        fingerprint = $fingerprint
    }
    $json = $payload | ConvertTo-Json -Depth 3 -Compress
    [System.IO.File]::WriteAllText($ProbeOutput, $json, (New-Object System.Text.UTF8Encoding($false)))
    return
}

$shells = @(
    [ordered]@{ Name = 'Windows PowerShell 5.1'; Path = "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" },
    [ordered]@{ Name = 'PowerShell 7'; Path = (Get-Command pwsh.exe -ErrorAction Stop).Source }
)
$probeResults = @()
foreach ($shell in $shells) {
    if (-not (Test-Path -LiteralPath $shell.Path -PathType Leaf)) {
        throw "missing $($shell.Name): $($shell.Path)"
    }
    $probePath = Join-Path ([System.IO.Path]::GetTempPath()) ("miv-source-fingerprint-{0}.json" -f [Guid]::NewGuid().ToString('N'))
    try {
        & $shell.Path -NoProfile -ExecutionPolicy Bypass -File $PSCommandPath -Probe -ProbeOutput $probePath
        if ($LASTEXITCODE -ne 0) {
            throw "$($shell.Name) probe failed with exit $LASTEXITCODE"
        }
        $probeResults += (Get-Content -Raw -Encoding UTF8 -LiteralPath $probePath | ConvertFrom-Json)
    }
    finally {
        if (Test-Path -LiteralPath $probePath) {
            Remove-Item -LiteralPath $probePath -Force
        }
    }
}

Assert-ExactSequence @($probeResults[0].representative) @($probeResults[1].representative) 'cross-shell representative'
Assert-ExactSequence @($probeResults[0].records) @($probeResults[1].records) 'cross-shell source records'
if (-not [System.StringComparer]::Ordinal.Equals($probeResults[0].fingerprint, $probeResults[1].fingerprint)) {
    throw "cross-shell fingerprint mismatch: $($probeResults[0].fingerprint) != $($probeResults[1].fingerprint)"
}

Write-Host ("[source-fingerprint-test] PASS records={0} sha256={1} shells={2}/{3}" -f
    $probeResults[0].records.Count,
    $probeResults[0].fingerprint,
    $probeResults[0].shell,
    $probeResults[1].shell)
