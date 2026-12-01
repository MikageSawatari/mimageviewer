# S0 runner inside Windows Sandbox (expected to run WITHOUT elevation). ASCII only.
# Checks the environment facts the nightly design depends on:
#   token / integrity / session / desktop of the runner and of mIV,
#   exit codes 0 / 1 / 2 / runner timeout kill reaching the runner,
#   the exit-record.json evidence, and a WER dump for a crashing mimageviewer.exe.
# Every case uses a fresh data and evidence directory. Results go to Desktop\out.
$ErrorActionPreference = 'Continue'
$in = Join-Path $env:USERPROFILE 'Desktop\in'
$out = Join-Path $env:USERPROFILE 'Desktop\out'
$runRoot = 'C:\combo-run'
$log = Join-Path $out 'runner.txt'
function Note([string]$m) { Add-Content -LiteralPath $log -Value ("{0}  {1}" -f (Get-Date -Format 'HH:mm:ss.fff'), $m) -Encoding UTF8 }
function Finish([string]$state) {
    Set-Content -LiteralPath (Join-Path $out 'done.txt') -Value $state -Encoding UTF8
    Start-Sleep -Seconds 3
    shutdown.exe /s /t 2
    exit 0
}

# --- the runner refuses to run anywhere but the disposable Sandbox ---------
$reasons = @()
if ($env:USERNAME -ne 'WDAGUtilityAccount') { $reasons += "user=$env:USERNAME" }
if (-not (Test-Path -LiteralPath (Join-Path $in 'combo-kit.marker'))) { $reasons += 'kit marker missing' }
if ($PSCommandPath -notlike (Join-Path $in 's0\*')) { $reasons += "script path=$PSCommandPath" }
foreach ($p in @($runRoot, $in, $out)) {
    $item = Get-Item -LiteralPath $p -Force -ErrorAction SilentlyContinue
    if ($null -eq $item) { $reasons += "missing $p" }
    elseif ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { $reasons += "reparse point $p" }
}
if ($reasons.Count -gt 0) {
    Note ("REFUSED: not inside the disposable Sandbox: {0}" -f ($reasons -join '; '))
    Set-Content -LiteralPath (Join-Path $out 'done.txt') -Value 'refused' -Encoding UTF8
    exit 3
}

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class S0Win {
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h, StringBuilder sb, int n);
    [DllImport("user32.dll", SetLastError=true)] public static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, SetLastError=true)] public static extern bool GetUserObjectInformation(IntPtr h, int index, StringBuilder sb, int len, out int needed);
    public static string InputDesktop() { IntPtr h = OpenInputDesktop(0, false, 1); if (h == IntPtr.Zero) return "<null err=" + Marshal.GetLastWin32Error() + ">"; var sb = new StringBuilder(256); int n; return GetUserObjectInformation(h, 2, sb, 512, out n) ? sb.ToString() : "<err>"; }
    public static string Foreground() { IntPtr h = GetForegroundWindow(); uint pid; GetWindowThreadProcessId(h, out pid); var sb = new StringBuilder(256); GetWindowText(h, sb, 256); return "pid=" + pid + " title=[" + sb + "]"; }
}
'@

function Integrity {
    # The label from whoami can be missing in the filtered token, so also record elevation directly.
    $label = (whoami /groups /fo csv | ConvertFrom-Csv | Where-Object { $_.'Group Name' -like 'Mandatory Label*' } | Select-Object -ExpandProperty 'Group Name') -join ','
    $principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
    $admin = $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    return ('label=[{0}] elevatedAdmin={1}' -f $label, $admin)
}
function ProcessIntegrity([int]$processId) {
    try {
        $owner = Get-CimInstance Win32_Process -Filter "ProcessId=$processId" | Invoke-CimMethod -MethodName GetOwner
        return ("owner={0}\{1}" -f $owner.Domain, $owner.User)
    } catch { return 'owner=?' }
}
Note ("runner user={0} pid={1} session={2} integrity={3} inputDesktop={4}" -f $env:USERNAME, $PID, (Get-Process -Id $PID).SessionId, (Integrity), [S0Win]::InputDesktop())

. (Join-Path $in 'scripts\combo\Judge.ps1')

# --- build: verify against the manifest, copy to a local disposable path --
$buildIn = Join-Path $in 'build'
$manifest = Get-Content -LiteralPath (Join-Path $buildIn '.test-script-build.json') -Raw | ConvertFrom-Json
$exeHash = (Get-FileHash -LiteralPath (Join-Path $buildIn 'mimageviewer.exe') -Algorithm SHA256).Hash.ToLowerInvariant()
Note ("build head={0} features={1} core_sha256 match={2}" -f $manifest.source_head, ($manifest.features -join ','), ($exeHash -eq $manifest.core_sha256))
if ($exeHash -ne $manifest.core_sha256) { Note 'REFUSED: build hash does not match its manifest'; Finish 'bad-build' }
$build = Join-Path $runRoot 'build'
& robocopy.exe $buildIn $build /E /NFL /NDL /NJH /NJS /NP | Out-Null
$exe = Join-Path $build 'mimageviewer.exe'

# --- fixture: 4 small PNGs ---------------------------------------------------
Add-Type -AssemblyName System.Drawing
$fixture = Join-Path $runRoot 'fixture\stills'
New-Item -ItemType Directory -Force -Path $fixture | Out-Null
$colors = @([Drawing.Color]::SteelBlue, [Drawing.Color]::IndianRed, [Drawing.Color]::SeaGreen, [Drawing.Color]::Goldenrod)
for ($i = 0; $i -lt 4; $i++) {
    $bmp = New-Object Drawing.Bitmap 800, 600
    $g = [Drawing.Graphics]::FromImage($bmp)
    $g.Clear($colors[$i])
    $g.DrawString(("page {0}" -f ($i + 1)), (New-Object Drawing.Font 'Arial', 48), [Drawing.Brushes]::White, 40, 40)
    $bmp.Save((Join-Path $fixture ("p{0:D2}.png" -f ($i + 1))), [Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
}

$dumpRoot = 'C:\combo-dumps'
$repoRoot = (Get-Content -LiteralPath (Join-Path $in 'build-repo-root.txt') -Encoding ASCII | Select-Object -First 1).Trim()
$repoDrive = Split-Path -Qualifier $repoRoot
if (-not (Test-Path -LiteralPath ($repoDrive + '\'))) {
    # The build was made in a worktree on a drive the Sandbox does not have (e.g. G:).
    # subst gives the same path inside the disposable Sandbox; it is not a reparse point.
    $backing = 'C:\combo-drive-' + $repoDrive.TrimEnd(':')
    New-Item -ItemType Directory -Force -Path $backing | Out-Null
    & subst.exe $repoDrive $backing
    Note ("subst {0} -> {1} exit={2}" -f $repoDrive, $backing, $LASTEXITCODE)
}
$evidenceRoot = Join-Path $repoRoot 'target\ui-smoke-runs'
New-Item -ItemType Directory -Force -Path $evidenceRoot | Out-Null
Note ("evidence root {0}" -f $evidenceRoot)
$results = @()
function RunCase([string]$name, [string]$script, [string]$override, [int]$timeoutSec, [string]$expected) {
    $caseDir = Join-Path $runRoot $name
    $data = Join-Path $caseDir 'data'
    # The app only accepts evidence directly below <build repository>\target\ui-smoke-runs
    # (compile-time CARGO_MANIFEST_DIR), so the same path is created inside the Sandbox.
    $evidence = Join-Path $evidenceRoot ("s0-" + $name)
    $caseDumps = Join-Path $caseDir 'dumps'
    New-Item -ItemType Directory -Force -Path $data, $evidence, $caseDumps | Out-Null
    Set-Content -LiteralPath (Join-Path $data '.disposable-smoke-data') -Value 'mimageviewer-disposable-smoke-v1;test-script=true' -Encoding ASCII
    $before = @(Get-ChildItem -LiteralPath $dumpRoot -File -ErrorAction SilentlyContinue | ForEach-Object FullName)
    $appArgs = @('--perf-log', '--data-dir', $data, '--test-script', (Join-Path $in "s0\cases\$script"), '--test-evidence-dir', $evidence)
    if ($override) {
        # A file path, not inline JSON: Start-Process joins arguments and would break the quotes.
        $overrideFile = Join-Path $caseDir 'settings-override.json'
        [IO.File]::WriteAllText($overrideFile, $override, (New-Object Text.UTF8Encoding($false)))
        $appArgs += @('--settings-override', $overrideFile)
    }
    $appArgs += $fixture
    $p = Start-Process -FilePath $exe -ArgumentList $appArgs -PassThru
    $null = $p.Handle
    Note ("[{0}] started pid={1} {2}" -f $name, $p.Id, (ProcessIntegrity $p.Id))
    if ($name -eq 'ok') {
        # The ok case can finish in a few seconds, so sample the foreground every second while it runs.
        for ($i = 0; $i -lt 12 -and -not $p.HasExited; $i++) {
            Start-Sleep -Seconds 1
            if (-not $p.HasExited) { Note ("[{0}] t+{1}s foreground {2} inputDesktop={3}" -f $name, ($i + 1), [S0Win]::Foreground(), [S0Win]::InputDesktop()) }
        }
    }
    $killed = $false
    if (-not $p.WaitForExit($timeoutSec * 1000)) { $killed = $true; try { $p.Kill() } catch {}; $p.WaitForExit(10000) | Out-Null }
    $code = [int64]$p.ExitCode
    Start-Sleep -Seconds 3
    Get-ChildItem -LiteralPath $dumpRoot -File -ErrorAction SilentlyContinue | Where-Object { $before -notcontains $_.FullName } | Copy-Item -Destination $caseDumps
    $facts = Get-ComboRunFacts -DataDir $data -EvidenceDir $evidence -ExitCode $code -KilledByRunner $killed -DumpDir $caseDumps
    $verdict = Get-ComboVerdict -Facts $facts
    $record = Join-Path $evidence 'exit-record.json'
    $recordText = if (Test-Path -LiteralPath $record) { (Get-Content -LiteralPath $record -Raw) } else { '<none>' }
    Note ("[{0}] exit={1} (0x{1:X8}) killed={2} expected={3} verdict={4}" -f $name, $code, $killed, $expected, ($verdict | ConvertTo-Json -Compress -Depth 4))
    Note ("[{0}] exit-record {1}" -f $name, ($recordText -replace '\s+', ' '))
    & robocopy.exe $caseDir (Join-Path $out $name) /E /NFL /NDL /NJH /NJS /NP | Out-Null
    & robocopy.exe $evidence (Join-Path $out "$name\evidence") /E /NFL /NDL /NJH /NJS /NP | Out-Null
    $script:results += [pscustomobject]@{ case = $name; exit_code = $code; killed = $killed; expected = $expected; verdict = $verdict }
}

RunCase 'ok' 'ok.rhai' '' 180 'Success'
RunCase 'fail' 'fail.rhai' '' 180 'Failure'
RunCase 'env' 'ok.rhai' '{"s0_unknown_setting_for_exit_2":true}' 120 'Environment'
RunCase 'timeout' 'timeout.rhai' '' 45 'Failure'

# --- crash: a stand-in mimageviewer.exe that crashes, to check WER LocalDumps
$crashDir = Join-Path $runRoot 'crash'
New-Item -ItemType Directory -Force -Path $crashDir | Out-Null
$csc = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
# One string for /out: - PowerShell would split '/out:(expr)' into two arguments.
$crashExe = Join-Path $crashDir 'mimageviewer.exe'
$cscOut = & $csc /nologo "/out:$crashExe" (Join-Path $in 's0\crasher.cs') 2>&1
if ($LASTEXITCODE -ne 0) { Note ("crash: csc output {0}" -f (($cscOut | Out-String) -replace '\s+', ' ')) }
Note ("crash: compiled exit={0} exists={1}" -f $LASTEXITCODE, (Test-Path (Join-Path $crashDir 'mimageviewer.exe')))
$before = @(Get-ChildItem -LiteralPath $dumpRoot -File -ErrorAction SilentlyContinue | ForEach-Object FullName)
$cp = Start-Process -FilePath (Join-Path $crashDir 'mimageviewer.exe') -PassThru -WindowStyle Hidden
$null = $cp.Handle
$cp.WaitForExit(60000) | Out-Null
Start-Sleep -Seconds 10
$caseDumps = Join-Path $crashDir 'dumps'
New-Item -ItemType Directory -Force -Path $caseDumps | Out-Null
Get-ChildItem -LiteralPath $dumpRoot -File -ErrorAction SilentlyContinue | Where-Object { $before -notcontains $_.FullName } | Copy-Item -Destination $caseDumps
$dumpFiles = @(Get-ChildItem -LiteralPath $caseDumps -File)
$crashFacts = Get-ComboRunFacts -DataDir (Join-Path $crashDir 'no-data') -EvidenceDir (Join-Path $crashDir 'no-evidence') -ExitCode ([int64]$cp.ExitCode) -KilledByRunner $false -DumpDir $caseDumps
$crashVerdict = Get-ComboVerdict -Facts $crashFacts
Note ("[crash] exit={0} (0x{0:X8}) dumps={1} sizes={2} verdict={3}" -f [int64]$cp.ExitCode, $dumpFiles.Count, (($dumpFiles | ForEach-Object Length) -join ','), ($crashVerdict | ConvertTo-Json -Compress -Depth 4))
$results += [pscustomobject]@{ case = 'crash'; exit_code = [int64]$cp.ExitCode; killed = $false; expected = 'Crash'; verdict = $crashVerdict }
& robocopy.exe $crashDir (Join-Path $out 'crash') /E /NFL /NDL /NJH /NJS /NP /XF mimageviewer.exe | Out-Null

$results | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $out 'summary.json') -Encoding UTF8
Note 'all cases done'
Finish 'done'
