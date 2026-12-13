# Single-threaded 7z comparison for 1.1078 (ASCII only). Run after run_bench.ps1 built the bench.
param([Parameter(Mandatory = $true)][string]$Fixtures, [Parameter(Mandatory = $true)][string]$OutDir,
      [string]$TargetDir = 'G:\home\mimageviewer-tmp\bench1078-target')
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
cargo build --release --manifest-path (Join-Path $here 'bench\Cargo.toml') --target-dir $TargetDir
if ($LASTEXITCODE -ne 0) { throw 'bench build failed' }
$exe = Join-Path $TargetDir 'release\archive-auto-cache-bench.exe'
New-Item -ItemType Directory -Force $OutDir | Out-Null
$result = Join-Path $Fixtures 'results-threads.txt'
foreach ($name in 'A-solid.7z', 'B-solid.7z') {
    foreach ($t in '1', '4') {
        $env:BENCH_7Z_THREADS = $t
        for ($i = 1; $i -le 2; $i++) {
            $line = & $exe (Join-Path $Fixtures $name) 'convert-disk' $OutDir
            "run=$i threads=$t $line" | Tee-Object -FilePath $result -Append
        }
    }
}
