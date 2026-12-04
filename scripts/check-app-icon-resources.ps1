# Inspect completed EXEs without executing them or loading their dependencies.
# Example:
#   .\scripts\check-app-icon-resources.ps1 -InputPaths @(
#       '.\target\release\mimageviewer-core.exe',
#       '.\target\release\mimageviewer.exe',
#       '.\dist\mImageViewer_portable_v5.12.0\mimageviewer.exe')
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [ValidateNotNullOrEmpty()]
    [string[]] $InputPaths
)

$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$palettePath = Join-Path $repoRoot 'src\app_icon_palette.rs'
$paletteSource = Get-Content -LiteralPath $palettePath -Encoding UTF8 -Raw
# The dependency-free Rust palette is also used by both build scripts. Keep the
# resource ID mapping there; do not maintain another color/ID table in this gate.
$palette = [regex]::Match($paletteSource, '(?s)\bpub\s+const\s+APP_ICON_PALETTE\b[^=]*=\s*\[(?<entries>.*?)\];')
if (-not $palette.Success) {
    throw "[app-icon-pe] cannot read the Rust icon palette: $palettePath"
}
$entries = $palette.Groups['entries'].Value
$entryCount = [regex]::Matches($entries, '\bAppIconEntry\s*\{').Count
$idMatches = [regex]::Matches($entries, '\bresource_id\s*:\s*(?<id>[0-9]+)\s*,')
$resourceIds = @($idMatches | ForEach-Object { [int] $_.Groups['id'].Value })
if ($entryCount -ne $resourceIds.Count) {
    throw "[app-icon-pe] each palette entry must have a decimal resource_id: $palettePath"
}
if ($resourceIds.Count -eq 0 -or $resourceIds[0] -ne 1) {
    throw "[app-icon-pe] palette must start with the primary icon ID 1: $palettePath"
}
if (@($resourceIds | Sort-Object -Unique).Count -ne $resourceIds.Count) {
    throw "[app-icon-pe] duplicate resource ID in palette: $palettePath"
}
foreach ($resourceId in $resourceIds) {
    if ($resourceId -lt 1 -or $resourceId -gt 65535) {
        throw "[app-icon-pe] resource ID out of range: $resourceId"
    }
}

if (-not ('MivAppIconResourceInspection' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class MivAppIconResourceInspection
{
    private const uint LOAD_LIBRARY_AS_IMAGE_RESOURCE = 0x00000020;
    private static readonly IntPtr RT_GROUP_ICON = new IntPtr(14);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true,
        SetLastError = true)]
    private static extern IntPtr LoadLibraryExW(string fileName, IntPtr file,
        uint flags);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true,
        SetLastError = true)]
    private static extern IntPtr FindResourceW(IntPtr module, IntPtr name,
        IntPtr type);

    [DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true)]
    private static extern uint SizeofResource(IntPtr module, IntPtr resource);

    [DllImport("kernel32.dll", ExactSpelling = true, SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static extern bool FreeLibrary(IntPtr module);

    public static void AssertIconGroups(string path, int[] resourceIds)
    {
        // This flag maps the image for resource access. It does not execute the
        // program, run DLL entry points, or resolve the EXE's imported DLLs.
        IntPtr module = LoadLibraryExW(path, IntPtr.Zero,
            LOAD_LIBRARY_AS_IMAGE_RESOURCE);
        if (module == IntPtr.Zero)
            throw new Win32Exception(Marshal.GetLastWin32Error(),
                "Cannot map PE resources: " + path);
        try
        {
            foreach (int resourceId in resourceIds)
            {
                IntPtr resource = FindResourceW(module, new IntPtr(resourceId),
                    RT_GROUP_ICON);
                if (resource == IntPtr.Zero)
                    throw new Win32Exception(Marshal.GetLastWin32Error(),
                        "Missing RT_GROUP_ICON ID " + resourceId + ": " + path);
                if (SizeofResource(module, resource) == 0)
                    throw new Win32Exception(Marshal.GetLastWin32Error(),
                        "Empty RT_GROUP_ICON ID " + resourceId + ": " + path);
            }
        }
        finally
        {
            FreeLibrary(module);
        }
    }
}
'@
}

foreach ($inputPath in $InputPaths) {
    $file = Get-Item -LiteralPath $inputPath -Force
    if ($file.PSIsContainer -or $file.Extension -ine '.exe') {
        throw "[app-icon-pe] expected an EXE file: $inputPath"
    }
    [MivAppIconResourceInspection]::AssertIconGroups($file.FullName, [int[]] $resourceIds)
    Write-Host ("[app-icon-pe] PASS {0}: RT_GROUP_ICON IDs {1}" -f $file.FullName, ($resourceIds -join ', '))
}
