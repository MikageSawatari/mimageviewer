# Speaks a few lines with the voices that come with Windows (offline). ASCII only: the lines are in speech-lines.txt.
param([string]$Out = 'G:\home\miv-stem-fission\audio\speech')
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null = [Windows.Media.SpeechSynthesis.SpeechSynthesizer, Windows.Media.SpeechSynthesis, ContentType = WindowsRuntime]
$wait = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' })[0].MakeGenericMethod([Windows.Media.SpeechSynthesis.SpeechSynthesisStream])
$lines = [IO.File]::ReadAllLines("$PSScriptRoot\speech-lines.txt", [Text.Encoding]::UTF8)
foreach ($name in 'Microsoft Ichiro', 'Microsoft Haruka') {
    $s = New-Object Windows.Media.SpeechSynthesis.SpeechSynthesizer
    $s.Voice = [Windows.Media.SpeechSynthesis.SpeechSynthesizer]::AllVoices | Where-Object DisplayName -eq $name
    for ($i = 0; $i -lt $lines.Count; $i++) {
        $task = $wait.Invoke($null, @($s.SynthesizeTextToStreamAsync($lines[$i])))
        $task.Wait()
        $stream = [System.IO.WindowsRuntimeStreamExtensions]::AsStreamForRead($task.Result)
        $file = [IO.File]::Create("$Out\$($name.Split(' ')[1])-$i.wav"); $stream.CopyTo($file); $file.Dispose() } }
