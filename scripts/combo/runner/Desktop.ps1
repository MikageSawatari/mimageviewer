# Read-only ui-smoke input-desktop preflight, retaining partial observations.
function Test-ComboDesktopFacts {
    param($Facts)
    return (@($Facts.errors).Count -eq 0 -and $Facts.foreground_pid -gt 0 -and
        $Facts.session -eq $Facts.foreground_session -and $Facts.thread_desktop -and
        $Facts.thread_desktop -eq $Facts.input_desktop -and $Facts.thread_desktop -eq $Facts.foreground_desktop)
}

function Get-ComboDesktopPreflight {
    if (-not ('ComboDesktop' -as [type])) {
        Add-Type @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class ComboDesktop {
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern IntPtr GetThreadDesktop(uint id);
    [DllImport("user32.dll", SetLastError=true)] public static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
    [DllImport("user32.dll")] public static extern bool CloseDesktop(IntPtr h);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    public static extern bool GetUserObjectInformation(IntPtr h, int index, StringBuilder buffer, int length, out int needed);
    [DllImport("user32.dll")] public static extern uint GetDpiForSystem();
    public static string Name(IntPtr h) {
        if (h == IntPtr.Zero) throw new Exception("desktop handle unavailable; Win32=" + Marshal.GetLastWin32Error());
        var buffer = new StringBuilder(256); int needed;
        if (!GetUserObjectInformation(h, 2, buffer, buffer.Capacity * 2, out needed))
            throw new Exception("desktop name unavailable; Win32=" + Marshal.GetLastWin32Error());
        return buffer.ToString();
    }
}
'@
    }
    $facts = [pscustomobject][ordered]@{
        session = [Diagnostics.Process]::GetCurrentProcess().SessionId
        thread_desktop = $null; input_desktop = $null; foreground_desktop = $null
        foreground_pid = 0; foreground_session = $null; errors = @(); ok = $false
    }
    try { $facts.thread_desktop = [ComboDesktop]::Name([ComboDesktop]::GetThreadDesktop([ComboDesktop]::GetCurrentThreadId())) }
    catch { $facts.errors += "thread: $($_.Exception.Message)" }
    $inputHandle = [ComboDesktop]::OpenInputDesktop(0, $false, 1)
    try { $facts.input_desktop = [ComboDesktop]::Name($inputHandle) }
    catch { $facts.errors += "input: $($_.Exception.Message)" }
    finally { if ($inputHandle -ne [IntPtr]::Zero) { $null = [ComboDesktop]::CloseDesktop($inputHandle) } }
    try {
        $foreground = [ComboDesktop]::GetForegroundWindow()
        if ($foreground -eq [IntPtr]::Zero) { throw 'No foreground window.' }
        [uint32]$foregroundId = 0
        $thread = [ComboDesktop]::GetWindowThreadProcessId($foreground, [ref]$foregroundId)
        $facts.foreground_pid = $foregroundId
        if (-not $thread -or -not $foregroundId) { throw 'Foreground identity unavailable.' }
        $facts.foreground_session = [Diagnostics.Process]::GetProcessById([int]$foregroundId).SessionId
        $facts.foreground_desktop = [ComboDesktop]::Name([ComboDesktop]::GetThreadDesktop($thread))
    } catch { $facts.errors += "foreground: $($_.Exception.Message)" }
    $facts.ok = [bool](Test-ComboDesktopFacts $facts)
    return $facts
}
