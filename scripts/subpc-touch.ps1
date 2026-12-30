# Synthetic touch (InjectTouchInput) for a test mIV on a sub PC. ASCII only.
# Never run this on the main PC.
#   -Action Tap    -P x,y            one finger, -HoldMs (70 = tap, 1000 = long press)
#   -Action Swipe  -P x1,y1,x2,y2    one finger, -MoveMs long, then held -EndHoldMs before lifting
#   -Action Pinch  -P cx,cy -FromGap 120 -ToGap 400   two fingers, side by side
# Sends nothing unless the test mIV is in front and every start/end point is on its window.
param(
  [Parameter(Mandatory=$true)][int]$ProcessId,
  [Parameter(Mandatory=$true)][string]$ExpectedExe,
  [ValidateSet('Tap','Swipe','Pinch')][string]$Action='Tap',
  [Parameter(Mandatory=$true)][int[]]$P,
  [int]$HoldMs=70,[int]$MoveMs=400,[int]$EndHoldMs=100,[int]$FromGap=120,[int]$ToGap=400,
  [switch]$CheckOnly
)
$ErrorActionPreference='Stop'
if ($env:COMPUTERNAME -notin @('DESKTOP-4060TI') -and -not (Test-Path 'C:\miv-subpc-test')) { throw 'not a sub PC; nothing sent' }
if ((Get-Process -Id $ProcessId).Path -ne $ExpectedExe) { throw 'not the test mIV; nothing sent' }
Add-Type -TypeDefinition @"
using System; using System.Runtime.InteropServices;
public static class MivTouch {
 [StructLayout(LayoutKind.Sequential)] public struct PT { public int x,y; }
 [StructLayout(LayoutKind.Sequential)] public struct RC { public int l,t,r,b; }
 [StructLayout(LayoutKind.Sequential)] public struct PI { public uint type; public uint id; public uint frame; public uint flags; public IntPtr src; public IntPtr hwnd; public PT px; public PT hi; public PT pxr; public PT hir; public uint time; public uint hist; public int data; public uint keys; public ulong perf; public uint change; }
 [StructLayout(LayoutKind.Sequential)] public struct TI { public PI p; public uint tflags; public uint mask; public RC c; public RC cr; public uint orient; public uint press; }
 [DllImport("user32.dll",SetLastError=true)] public static extern bool InitializeTouchInjection(uint n,uint mode);
 [DllImport("user32.dll",SetLastError=true)] public static extern bool InjectTouchInput(uint n,[In] TI[] c);
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(PT p);
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);
 public static uint Own(int x,int y){ PT q; q.x=x;q.y=y; uint o; GetWindowThreadProcessId(WindowFromPoint(q),out o); return o; }
 public static uint Fg(){ uint o; GetWindowThreadProcessId(GetForegroundWindow(),out o); return o; }
 public static int Send(int[] xy,uint fl){ int n=xy.Length/2; var t=new TI[n]; for(int i=0;i<n;i++){ int x=xy[i*2],y=xy[i*2+1]; t[i].p.type=2; t[i].p.id=(uint)i; t[i].p.px.x=x; t[i].p.px.y=y; t[i].p.flags=fl; t[i].mask=7; t[i].c.l=x-3; t[i].c.r=x+3; t[i].c.t=y-3; t[i].c.b=y+3; t[i].orient=90; t[i].press=32000; } return InjectTouchInput((uint)n,t)?0:Marshal.GetLastWin32Error(); }
}
"@
[void][MivTouch]::SetProcessDPIAware()
switch ($Action) {
  'Tap'   { if ($P.Count -ne 2) { throw 'Tap needs x,y' }; $a=$P; $b=$P; $move=0; $hold=$HoldMs }
  'Swipe' { if ($P.Count -ne 4) { throw 'Swipe needs x1,y1,x2,y2' }; $a=$P[0,1]; $b=$P[2,3]; $move=$MoveMs; $hold=$EndHoldMs }
  'Pinch' { if ($P.Count -ne 2) { throw 'Pinch needs cx,cy' }
            $f=[int]($FromGap/2); $t=[int]($ToGap/2)
            $a=@(($P[0]-$f),$P[1],($P[0]+$f),$P[1]); $b=@(($P[0]-$t),$P[1],($P[0]+$t),$P[1]); $move=$MoveMs; $hold=$EndHoldMs }
}
if ([MivTouch]::Fg() -ne $ProcessId) { throw 'mIV is not in front; nothing sent' }
foreach ($set in @(,$a)+@(,$b)) { for ($i=0; $i -lt $set.Count; $i+=2) {
  if ([MivTouch]::Own($set[$i],$set[$i+1]) -ne $ProcessId) { throw "point $($set[$i]),$($set[$i+1]) is not on the test mIV; nothing sent" } } }
if ($CheckOnly) { "check ok: $Action from=$($a -join ',') to=$($b -join ',')"; return }
if (-not [MivTouch]::InitializeTouchInjection(2,1)) { throw "init failed $([Runtime.InteropServices.Marshal]::GetLastWin32Error())" }
$down=0; $upd=0; $up=0; $n=0; $cur=[int[]]$a
$sw=[Diagnostics.Stopwatch]::StartNew()
$down=[MivTouch]::Send($cur,0x10006)
try {
  if ($down -eq 0) {
    while ($sw.ElapsedMilliseconds -lt ($move+$hold)) {
      Start-Sleep -Milliseconds 10
      $k=if ($move -gt 0) { [Math]::Min(1.0,$sw.ElapsedMilliseconds/$move) } else { 1.0 }
      $cur=[int[]](0..($a.Count-1) | ForEach-Object { [int]($a[$_]+($b[$_]-$a[$_])*$k) })
      $r=[MivTouch]::Send($cur,0x20006); if ($r -ne 0) { $upd=$r }; $n++
    }
  }
} finally { if ($down -eq 0) { $up=[MivTouch]::Send($cur,0x40000) } }
"$(Get-Date -Format HH:mm:ss.fff) $Action from=$($a -join ',') to=$($cur -join ',') ms=$($sw.ElapsedMilliseconds) updates=$n down=$down upd=$upd up=$up"
