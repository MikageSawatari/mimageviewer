# Round 4 of the help LLM test (docs/local-llm-help-1124-research.md section 12), 4B only.
# Uses the help index rebuilt after the manual got named h2 ids (index-20261218.json).
#   1. aliases: fill in aliases for sections whose text or id changed (the rest were copied by hash)
#   2. alias8:  retrieval with aliases (alias 8, terms 1); answers with the base and the strong instructions
# Call through run-heavy.ps1 -Gpu. ASCII only.
param(
    [string]$Stamp = (Get-Date -Format "yyyyMMdd-HHmm"),
    [string[]]$Steps = @("aliases", "alias8"),
    [string]$Only = ""
)
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$eval = "G:\home\vlm-eval"
$vk = Join-Path $eval "bin\llama-b12032-vulkan\app\llama-server.exe"
$m4 = Join-Path $eval "models\miv-qwen3.5-4b\Qwen3.5-4B-Q4_K_M.gguf"
$idx = Join-Path $eval "help\index-20261218.json"
$aliases = Join-Path $eval "help\aliases-4b-20261218.json"
$cond = Join-Path $here "run-help-condition.ps1"
foreach ($s in $Steps) {
    Write-Host "=== $s"
    if ($s -eq "aliases") {
        & $cond -ServerExe $vk -Model $m4 -Label "aliases" -OutDir (Join-Path $eval "runs\$Stamp-help-aliases") `
            -Index $idx -Aliases $aliases -GenAliases
    } elseif ($s -eq "alias8") {
        & $cond -ServerExe $vk -Model $m4 -Label "4b-alias8" -OutDir (Join-Path $eval "runs\$Stamp-help-4b-alias8") `
            -Index $idx -Aliases $aliases -AliasWeight 8 -TermsWeight 1 -Answers "base,strong" -Only $Only
    }
}
