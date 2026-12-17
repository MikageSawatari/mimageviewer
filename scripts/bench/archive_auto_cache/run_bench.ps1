# Run the 1.1078 / 1.1068 archive conversion measurement. ASCII only (PowerShell 5.1).
#   .\scripts\bench\archive_auto_cache\run_bench.ps1 -Fixtures G:\home\mimageviewer-archive1078-bench -OutDir <dir for out.zip>
# Builds the standalone bench (not a workspace member), then runs every mode on every archive
# twice (the first run warms the OS file cache; both lines are kept).
param(
    [Parameter(Mandatory = $true)][string]$Fixtures,
    [Parameter(Mandatory = $true)][string]$OutDir,
    [string]$TargetDir = 'G:\home\mimageviewer-tmp\bench1078-target',
    [int]$Repeat = 2
)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$manifest = Join-Path $here 'bench\Cargo.toml'
cargo build --release --manifest-path $manifest --target-dir $TargetDir
if ($LASTEXITCODE -ne 0) { throw 'bench build failed' }
$exe = Join-Path $TargetDir 'release\archive-auto-cache-bench.exe'
New-Item -ItemType Directory -Force $OutDir | Out-Null
$result = Join-Path $Fixtures 'results.txt'
$archives = Get-ChildItem -LiteralPath $Fixtures -File | Where-Object { $_.Extension -in '.rar', '.7z' } | Sort-Object Name
foreach ($a in $archives) {
    foreach ($mode in 'scan', 'random', 'convert-disk', 'convert-ram', 'pages-ram') {
        for ($i = 1; $i -le $Repeat; $i++) {
            $line = & $exe $a.FullName $mode $OutDir
            if ($LASTEXITCODE -ne 0) { $line = "archive=$($a.Name) mode=$mode FAILED exit=$LASTEXITCODE" }
            "run=$i $line" | Tee-Object -FilePath $result -Append
        }
    }
}
