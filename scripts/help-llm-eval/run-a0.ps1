# Product stage A0 of 1.1124 (docs/help-llm-1124-product-plan.md section 4.2, 12):
#   aliases: regenerate every section's aliases with llama-server's json_schema (5 strings, 40 chars each)
#            into help\aliases-ja-v1.json (a new file, so every section is made again)
#   alias8:  retrieval with the new aliases (alias 8, terms 1), answers with the base instructions
#   b0:      same terms and excerpts as alias8 (reused), answers greedy: base_g (free wording),
#            (-AliasesFile / -ReuseRun pick the alias set and the run whose terms and excerpts are reused)
#            line ("nashi" marker + [n] line, GBNF) and json (found/answer/cited, json_schema)
# Call through run-heavy.ps1 -Gpu. ASCII only.
param(
    [string]$Stamp = (Get-Date -Format "yyyyMMdd-HHmm"),
    [string[]]$Steps = @("aliases", "alias8"),
    [string]$Only = "",
    [string]$AliasesFile = "",
    [string]$ReuseRun = ""
)
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$eval = "G:\home\vlm-eval"
$vk = Join-Path $eval "bin\llama-b12032-vulkan\app\llama-server.exe"
$m4 = Join-Path $eval "models\miv-qwen3.5-4b\Qwen3.5-4B-Q4_K_M.gguf"
$idx = Join-Path $eval "help\index-20261218.json"
$aliases = Join-Path $eval "help\aliases-ja-v1.json"
if ($AliasesFile -ne "") { $aliases = $AliasesFile }
$cond = Join-Path $here "run-help-condition.ps1"
foreach ($s in $Steps) {
    Write-Host "=== $s"
    if ($s -eq "aliases") {
        & $cond -ServerExe $vk -Model $m4 -Label "aliases-v1" -OutDir (Join-Path $eval "runs\$Stamp-help-aliases-v1") `
            -Index $idx -Aliases $aliases -GenAliases
    } elseif ($s -eq "alias8") {
        & $cond -ServerExe $vk -Model $m4 -Label "4b-alias8-v1" -OutDir (Join-Path $eval "runs\$Stamp-help-4b-alias8-v1") `
            -Index $idx -Aliases $aliases -AliasWeight 8 -TermsWeight 1 -Answers "base" -Only $Only
    } elseif ($s -eq "b0") {
        $reuse = Join-Path $eval "runs\$Stamp-help-4b-alias8-v1\results.jsonl"
        if ($ReuseRun -ne "") { $reuse = Join-Path $eval "runs\$ReuseRun\results.jsonl" }
        & $cond -ServerExe $vk -Model $m4 -Label "4b-b0" -OutDir (Join-Path $eval "runs\$Stamp-help-4b-b0") `
            -Index $idx -Aliases $aliases -AliasWeight 8 -TermsWeight 1 -Answers "base_g,line,json" -Reuse $reuse -Only $Only
    }
}
