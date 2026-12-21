param([Parameter(Mandatory=$true)][string]$Worker)
$ErrorActionPreference = 'Stop'
$marker = 'CHAT_PRIVATE_MARKER_1124'
$info = New-Object System.Diagnostics.ProcessStartInfo
$info.FileName = $Worker
$info.Arguments = '--chat-serve'
$info.UseShellExecute = $false
$info.CreateNoWindow = $true
$info.RedirectStandardInput = $true
$info.RedirectStandardOutput = $true
$info.RedirectStandardError = $true
$process = New-Object System.Diagnostics.Process
$process.StartInfo = $info
try {
    [void]$process.Start()
    $stdout = $process.StandardOutput.ReadToEndAsync()
    $stderr = $process.StandardError.ReadToEndAsync()
    # Invalid lifecycle request: rejected before loading any model.
    $header = [System.Text.Encoding]::UTF8.GetBytes('{"type":"complete","seq":1,"kind":"answer","system":"' + $marker + '","user":"' + $marker + '"}')
    $pipe = $process.StandardInput.BaseStream
    $prefix = [BitConverter]::GetBytes([uint32]($header.Length + 4))
    $inner = [BitConverter]::GetBytes([uint32]$header.Length)
    $pipe.Write($prefix,0,4)
    $pipe.Write($inner,0,4)
    $pipe.Write($header,0,$header.Length)
    $pipe.Flush()
    $process.StandardInput.Close()
    if (-not $process.WaitForExit(10000)) { throw 'Chat privacy peer timed out' }
    $outText = $stdout.GetAwaiter().GetResult()
    $errText = $stderr.GetAwaiter().GetResult()
    if ($process.ExitCode -eq 0) { throw 'Chat invalid lifecycle was accepted' }
    if ($outText.Contains($marker) -or $errText.Contains($marker)) { throw 'Chat private marker leaked' }
} finally {
    if (-not $process.HasExited) { $process.Kill() }
    $process.Dispose()
}
