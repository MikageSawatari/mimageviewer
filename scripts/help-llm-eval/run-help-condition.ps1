# Run one help LLM condition: start llama-server (text only), sample GPU memory,
# run run_help_eval.py over the questions, then stop the server.
# Used by docs/local-llm-help-1124-research.md. ASCII only (Windows PowerShell 5.1).
# The server listens on 127.0.0.1 only and only while this script runs.
param(
    [Parameter(Mandatory = $true)][string]$ServerExe,
    [Parameter(Mandatory = $true)][string]$Model,
    [Parameter(Mandatory = $true)][string]$Label,
    [Parameter(Mandatory = $true)][string]$OutDir,
    [string]$Device = "Vulkan0",
    [int]$Ngl = 999,
    [int]$CtxSize = 8192,
    [string]$Only = "",
    [switch]$Pages,
    [string]$Reasoning = "off",
    [int]$ReasoningBudget = -1,
    [string]$Aliases = "",
    [string]$Answers = "base",
    [int]$AliasWeight = 2,
    [int]$TermsWeight = 2,
    [switch]$Think,
    [string]$Reuse = "",
    [switch]$GenAliases,
    [string]$Python = "python",
    [string]$LlmJp4 = "",
    [string]$Index = "G:\home\vlm-eval\help\index.json",
    [string[]]$Extra = @()
)

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$sampleScript = Join-Path (Split-Path -Parent $here) "vlm-eval\gpu-sample.ps1"
$index = $Index
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$port = Get-Random -Minimum 20000 -Maximum 40000

$srvArgs = @("-m", $Model, "-ngl", "$Ngl", "-c", "$CtxSize", "-np", "1",
    "--host", "127.0.0.1", "--port", "$port", "--no-webui", "--reasoning", $Reasoning, "--fit", "off",
    "--device", $Device)
if ($ReasoningBudget -ge 0) { $srvArgs += @("--reasoning-budget", "$ReasoningBudget") }
if ($Extra.Count -gt 0) { $srvArgs += $Extra }

$base = Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUAdapterMemory |
    Measure-Object -Property DedicatedUsage -Maximum
"baseline_adapter_dedicated=$($base.Maximum)" | Out-File -FilePath (Join-Path $OutDir "baseline.txt") -Encoding ascii
($srvArgs -join " ") | Out-File -FilePath (Join-Path $OutDir "server-args.txt") -Encoding ascii

$t0 = Get-Date
$srv = Start-Process -FilePath $ServerExe -ArgumentList $srvArgs -PassThru -WindowStyle Hidden `
    -RedirectStandardOutput (Join-Path $OutDir "server.out.log") `
    -RedirectStandardError (Join-Path $OutDir "server.err.log")
$sampler = Start-Process -FilePath "powershell.exe" -PassThru -WindowStyle Hidden -ArgumentList @(
    "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", $sampleScript,
    "-ProcessId", "$($srv.Id)", "-OutCsv", (Join-Path $OutDir "gpu.csv"))

try {
    $ready = $false
    for ($i = 0; $i -lt 1200; $i++) {
        if ($srv.HasExited) { throw "llama-server exited early (code $($srv.ExitCode))" }
        try {
            $h = Invoke-RestMethod -Uri "http://127.0.0.1:$port/health" -TimeoutSec 2
            if ($h.status -eq "ok") { $ready = $true; break }
        } catch { }
        Start-Sleep -Milliseconds 500
    }
    if (-not $ready) { throw "llama-server did not become ready" }
    $loadSec = ((Get-Date) - $t0).TotalSeconds
    "load_seconds=$([Math]::Round($loadSec, 1))" | Out-File -FilePath (Join-Path $OutDir "load.txt") -Encoding ascii

    # -I drops a venv's packages (the venv launcher passes them by environment); use -s with the venv.
    $iso = if ($Python -eq "python") { "-I" } else { "-s" }
    $pyArgs = @($iso, "-X", "utf8", (Join-Path $here "run_help_eval.py"), "--server", "http://127.0.0.1:$port",
        "--index", $index, "--questions", (Join-Path $here "questions.json"),
        "--out", (Join-Path $OutDir "results.jsonl"), "--label", $Label)
    if ("$Only" -ne "") { $pyArgs += @("--only", ("$Only" -replace " ", ",")) }
    if ($Pages) { $pyArgs += @("--pages") }
    if ($Aliases -ne "") { $pyArgs += @("--aliases", $Aliases) }
    if ($LlmJp4 -ne "") { $pyArgs += @("--llmjp4", $LlmJp4) }
    $pyArgs += @("--alias-weight", "$AliasWeight", "--terms-weight", "$TermsWeight")
    if ($Answers -ne "base") { $pyArgs += @("--answers", $Answers) }
    if ($Think) { $pyArgs += @("--think") }
    if ($Reasoning -ne "off") { $pyArgs += @("--think-off-terms") }
    if ($Reuse -ne "") { $pyArgs += @("--reuse", $Reuse) }
    if ($GenAliases) {
        $pyArgs = @("-I", (Join-Path $here "gen_aliases.py"), "--server", "http://127.0.0.1:$port",
            "--index", $index, "--out", $Aliases)
    }
    $py = Start-Process -FilePath $Python -ArgumentList $pyArgs -NoNewWindow -Wait -PassThru `
        -RedirectStandardOutput (Join-Path $OutDir "eval.log") `
        -RedirectStandardError (Join-Path $OutDir "eval.err.log")
    Get-Content (Join-Path $OutDir "eval.log")
    if ($py.ExitCode -ne 0) { throw "run_help_eval.py failed (code $($py.ExitCode))" }
} finally {
    if (-not $srv.HasExited) { Stop-Process -Id $srv.Id -Force }
    $sampler.WaitForExit(10000) | Out-Null
}
