# Convert LLM-jp-4 8B instruct to GGUF BF16 and quantize to Q4_K_M (no imatrix).
# docs/local-llm-help-1124-research.md section 11. Call through run-heavy.ps1. ASCII only.
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$eval = "G:\home\vlm-eval"
$py = Join-Path $eval "convert-venv\Scripts\python.exe"
$src = Join-Path $eval "models\llm-jp__llm-jp-4-8b-instruct"
$dst = Join-Path $eval "models\llm-jp__llm-jp-4-8b-instruct-gguf"
$llama = Join-Path $eval "src-dl\llama.cpp-b12032"
$quant = Join-Path $eval "bin\llama-b12032-vulkan\app\llama-quantize.exe"
New-Item -ItemType Directory -Force -Path $dst | Out-Null
$bf16 = Join-Path $dst "llm-jp-4-8b-instruct-BF16.gguf"
$q4 = Join-Path $dst "llm-jp-4-8b-instruct-Q4_K_M.gguf"
if (-not (Test-Path $bf16)) {
    $p = Start-Process -FilePath $py -ArgumentList @((Join-Path $here "convert_llmjp4.py"), $llama, $src,
        "--outfile", $bf16, "--outtype", "bf16") -NoNewWindow -Wait -PassThru `
        -RedirectStandardOutput (Join-Path $dst "convert.out.log") -RedirectStandardError (Join-Path $dst "convert.err.log")
    if ($p.ExitCode -ne 0) { throw "convert failed ($($p.ExitCode))" }
}
$p = Start-Process -FilePath $quant -ArgumentList @($bf16, $q4, "Q4_K_M") -NoNewWindow -Wait -PassThru `
    -RedirectStandardOutput (Join-Path $dst "quantize.out.log") -RedirectStandardError (Join-Path $dst "quantize.err.log")
if ($p.ExitCode -ne 0) { throw "quantize failed ($($p.ExitCode))" }
Get-ChildItem $dst -Filter *.gguf | Select-Object Name, Length
