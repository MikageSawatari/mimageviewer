# Refresh the help aliases whose manual section changed (1.1124, docs/help-llm-1124-product-plan.md 4.2).
# Exports the current manual, regenerates only the stale/missing sections with the caption pack's
# imat model (llama-server, json_schema), and merges them into crates/help-index/data/aliases-ja.json.
# Development PC only. Call through run-heavy.ps1 -Gpu. Review the printed old/new aliases, then commit.
# -CheckOnly: export and report the stale/missing counts (no GPU); exit 1 when not 0. ASCII only.
param(
    [string]$Eval = "G:\home\vlm-eval",
    [string]$Stamp = (Get-Date -Format "yyyyMMdd-HHmm"),
    [switch]$CheckOnly
)
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$root = Split-Path -Parent (Split-Path -Parent $here)
$work = Join-Path $Eval "help\regen-$Stamp"
New-Item -ItemType Directory -Force -Path $work | Out-Null
$index = Join-Path $work "index.json"
$flat = Join-Path $work "aliases-flat.json"
$aliases = Join-Path $root "crates\help-index\data\aliases-ja.json"
$tool = Join-Path $here "alias_diff.py"

Push-Location $root
try {
    cargo run -q -p help-index --features build --bin export-help-index -- htdocs\mimageviewer\manual $index
    if ($LASTEXITCODE -ne 0) { throw "export-help-index failed ($LASTEXITCODE)" }
} finally { Pop-Location }

python -I $tool check $index $aliases
$stale = $LASTEXITCODE
if ($CheckOnly -or $stale -eq 0) { exit $stale }

python -I $tool prep $index $aliases $flat
if ($LASTEXITCODE -ne 0) { throw "alias_diff prep failed" }
& (Join-Path $here "run-help-condition.ps1") `
    -ServerExe (Join-Path $Eval "bin\llama-b12032-vulkan\app\llama-server.exe") `
    -Model (Join-Path $Eval "models\miv-qwen3.5-4b\Qwen3.5-4B-Q4_K_M-imat.gguf") `
    -Label "aliases-diff" -OutDir (Join-Path $Eval "runs\$Stamp-help-aliases-diff") `
    -Index $index -Aliases $flat -GenAliases
$date = Get-Date -Format "yyyy-MM-dd"
python -I $tool merge $index $aliases $flat "${date}: stale/missing sections regenerated (gen_aliases.py json_schema, imat pack model)"
if ($LASTEXITCODE -ne 0) { throw "alias_diff merge failed" }
python -I $tool check $index $aliases
exit $LASTEXITCODE
