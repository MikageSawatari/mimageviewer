# Run the help LLM conditions one after another (docs/local-llm-help-1124-research.md).
# Call through run-heavy.ps1 -Gpu. ASCII only.
param(
    [string]$Stamp = (Get-Date -Format "yyyyMMdd-HHmm"),
    [string[]]$Conditions = @("4b-vk", "9b-vk", "4b-cpu"),
    [string]$Only = ""
)
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$eval = "G:\home\vlm-eval"
$vk = Join-Path $eval "bin\llama-b12032-vulkan\app\llama-server.exe"
$m4 = Join-Path $eval "models\miv-qwen3.5-4b\Qwen3.5-4B-Q4_K_M.gguf"
$m9 = Join-Path $eval "models\unsloth__Qwen3.5-9B-GGUF\Qwen3.5-9B-Q4_K_M.gguf"
$cond = @{
    "4b-vk"  = @{ Model = $m4; Device = "Vulkan0"; Ngl = 999; Only = $Only }
    "9b-vk"  = @{ Model = $m9; Device = "Vulkan0"; Ngl = 999; Only = $Only }
    "4b-vk-pages" = @{ Model = $m4; Device = "Vulkan0"; Ngl = 999; Only = $Only; Pages = $true }
    "9b-vk-pages" = @{ Model = $m9; Device = "Vulkan0"; Ngl = 999; Only = $Only; Pages = $true }
    "4b-cpu" = @{ Model = $m4; Device = "none"; Ngl = 0; Only = "q01,q10,q18" }
}
foreach ($c in $Conditions) {
    $p = $cond[$c]
    $out = Join-Path $eval "runs\$Stamp-help-$c"
    Write-Host "=== $c -> $out"
    & (Join-Path $here "run-help-condition.ps1") -ServerExe $vk -Model $p.Model -Label $c -OutDir $out `
        -Device $p.Device -Ngl $p.Ngl -Only $p.Only -Pages:([bool]$p.Pages)
}
