# Round 3 of the help LLM test (docs/local-llm-help-1124-research.md section 10), 4B only.
#   1. aliases: generate per-section everyday phrasings from the manual (offline, no questions)
#   2. alias:   retrieval with aliases; answers with the base and the strong instructions
#   3. think:   same terms and excerpts as 2; answers with a short thinking step (budget 256)
# Call through run-heavy.ps1 -Gpu. ASCII only.
param(
    [string]$Stamp = (Get-Date -Format "yyyyMMdd-HHmm"),
    [string[]]$Steps = @("aliases", "alias", "think"),
    [string]$Only = ""
)
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$eval = "G:\home\vlm-eval"
$vk = Join-Path $eval "bin\llama-b12032-vulkan\app\llama-server.exe"
$m4 = Join-Path $eval "models\miv-qwen3.5-4b\Qwen3.5-4B-Q4_K_M.gguf"
$aliases = Join-Path $eval "help\aliases-4b.json"
$cond = Join-Path $here "run-help-condition.ps1"
$aliasOut = Join-Path $eval "runs\$Stamp-help-4b-alias"
foreach ($s in $Steps) {
    Write-Host "=== $s"
    if ($s -eq "aliases") {
        & $cond -ServerExe $vk -Model $m4 -Label "aliases" -OutDir (Join-Path $eval "runs\$Stamp-help-aliases") `
            -Aliases $aliases -GenAliases
    } elseif ($s -eq "alias") {
        & $cond -ServerExe $vk -Model $m4 -Label "4b-alias" -OutDir $aliasOut -Aliases $aliases `
            -Answers "base,strong" -Only $Only
    } elseif ($s -eq "alias8") {
        & $cond -ServerExe $vk -Model $m4 -Label "4b-alias8" -OutDir (Join-Path $eval "runs\$Stamp-help-4b-alias8") `
            -Aliases $aliases -AliasWeight 8 -TermsWeight 1 -Answers "base,strong" -Only $Only
    } elseif ($s -eq "think") {
        & $cond -ServerExe $vk -Model $m4 -Label "4b-think" -OutDir (Join-Path $eval "runs\$Stamp-help-4b-think") `
            -Aliases $aliases -Answers "base,strong" -Think -Reasoning "on" -ReasoningBudget 256 `
            -Reuse (Join-Path $aliasOut "results.jsonl") -Only $Only
    }
}
