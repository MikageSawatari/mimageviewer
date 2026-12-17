# LLM-jp-4 8B instruct on the help questions (docs/local-llm-help-1124-research.md section 11).
# Same pipeline as 4B: round-1 retrieval (no aliases) and alias weight 8 / terms weight 1.
# Call through run-heavy.ps1 -Gpu. ASCII only.
param(
    [string]$Stamp = (Get-Date -Format "yyyyMMdd-HHmm"),
    [string[]]$Steps = @("plain", "alias8"),
    [string]$Only = ""
)
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$eval = "G:\home\vlm-eval"
$vk = Join-Path $eval "bin\llama-b12032-vulkan\app\llama-server.exe"
$dir = Join-Path $eval "models\llm-jp__llm-jp-4-8b-instruct"
$m = Join-Path $eval "models\llm-jp__llm-jp-4-8b-instruct-gguf\llm-jp-4-8b-instruct-Q4_K_M.gguf"
$py = Join-Path $eval "convert-venv\Scripts\python.exe"
$aliases = Join-Path $eval "help\aliases-4b.json"
$cond = Join-Path $here "run-help-condition.ps1"
foreach ($s in $Steps) {
    Write-Host "=== $s"
    $out = Join-Path $eval "runs\$Stamp-help-llmjp4-$s"
    if ($s -eq "plain") {
        & $cond -ServerExe $vk -Model $m -Label "llmjp4-plain" -OutDir $out -Python $py -LlmJp4 $dir -Only $Only
    } elseif ($s -eq "alias8") {
        & $cond -ServerExe $vk -Model $m -Label "llmjp4-alias8" -OutDir $out -Python $py -LlmJp4 $dir `
            -Aliases $aliases -AliasWeight 8 -TermsWeight 1 -Answers "base,strong" -Only $Only
    }
}
