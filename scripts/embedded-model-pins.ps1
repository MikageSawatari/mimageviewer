# Read the shared Rust pins; never duplicate model sizes or hashes here.
function Assert-MivEmbeddedModelPins {
    param(
        [string] $PinsPath,
        [string] $ModelsDirectory,
        [string[]] $Models
    )
    $recovery = 'bash scripts/bootstrap-vendor.sh'
    try {
        $text = Get-Content -LiteralPath $PinsPath -Raw -Encoding UTF8 -ErrorAction Stop
        $rows = [regex]::Matches($text, 'filename:\s*"([^"]+)",\s*bytes:\s*([\d_]+),\s*sha256:\s*"([0-9a-f]{64})"')
        $pins = New-Object 'System.Collections.Generic.Dictionary[string,object]' ([System.StringComparer]::Ordinal)
        foreach ($row in $rows) {
            $pins.Add($row.Groups[1].Value, @{
                Bytes = [long] ($row.Groups[2].Value.Replace('_', ''))
                Hash = $row.Groups[3].Value
            })
        }
        if ($pins.Count -ne $Models.Count -or
            @($Models | Select-Object -Unique).Count -ne $Models.Count) {
            throw 'pin count differs from the bundled model list'
        }
        foreach ($name in $Models) {
            if (-not $pins.ContainsKey($name)) { throw "missing pin for $name" }
        }
    } catch {
        throw "[portable] Invalid model pins ${PinsPath}: $_. Recovery: $recovery"
    }
    foreach ($name in $Models) {
        $path = Join-Path $ModelsDirectory $name
        try {
            $file = Get-Item -LiteralPath $path -ErrorAction Stop
            if ($file.PSIsContainer -or $file.Length -ne $pins[$name].Bytes) {
                throw 'size does not match the pin'
            }
            $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256 -ErrorAction Stop).Hash
            if ($hash -ine $pins[$name].Hash) { throw 'SHA-256 does not match the pin' }
        } catch {
            throw "[portable] Invalid bundled model ${path}: $_. Recovery: $recovery"
        }
    }
}
