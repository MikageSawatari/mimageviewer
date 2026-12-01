# Test-only -File entry point. No product, Sandbox or task is started.
[CmdletBinding()]
param([ValidateSet('Stage', 'Judge')][string]$Mode,
    [Parameter(Mandatory = $true)][string]$ComboRoot,
    [string]$DataDir, [string]$EvidenceDir, [string]$DumpDir)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
if ($Mode -eq 'Stage') {
    . (Join-Path $ComboRoot 'Nightly.ps1')
    Resolve-ComboStageInputs -ScriptRoot $ComboRoot | ConvertTo-Json -Compress
} else {
    . (Join-Path $ComboRoot 'Judge.ps1')
    $arguments = @{ DataDir = $DataDir; EvidenceDir = $EvidenceDir; DumpDir = $DumpDir; ExitCode = [int64]0; KilledByRunner = $false }
    # Omit AckFile in all three caller contexts, outside the defining file.
    $facts = @(Get-ComboRunFacts @arguments)
    $facts += & { Get-ComboRunFacts @arguments }
    $facts += & (Get-Command Get-ComboRunFacts) @arguments
    @($facts | ForEach-Object {
        [ordered]@{ panic_count = $_.PanicCount; known = $_.KnownPanicCount; regression = $_.RegressionPanicCount }
    }) | ConvertTo-Json -Compress
}
