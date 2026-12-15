# Package a clean, portable Windows x64 release ZIP (no game files, keys, or recompiled game DLLs).
[CmdletBinding()]
param([string]$Launcher, [string]$Output)
$ErrorActionPreference = 'Stop'
$project = Split-Path $PSScriptRoot

$cargoToml = Get-Content -LiteralPath (Join-Path $project 'Cargo.toml') -Raw
$version = if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') { $Matches[1] } else { '0.0.0' }

if (!$Launcher) {
    $cargo = Get-Command cargo -ErrorAction SilentlyContinue
    if ($cargo) {
        $manifest = Join-Path $project 'Cargo.toml'
        $metadata = & $cargo.Source metadata --locked --format-version 1 --no-deps --manifest-path $manifest | ConvertFrom-Json
        if ($metadata) { $Launcher = Join-Path $metadata.target_directory 'release/tantei.exe' }
    }
    if (!$Launcher -or !(Test-Path -LiteralPath $Launcher -PathType Leaf)) { $Launcher = Join-Path $project 'Tantei.exe' }
}
if (!(Test-Path -LiteralPath $Launcher -PathType Leaf)) {
    throw "Launcher executable not found at $Launcher. Run 'cargo build --release --locked' first."
}
if (!$Output) { $Output = Join-Path $project "build/Tantei-Recomp-v$version-Windows-x64.zip" }
$Output = [IO.Path]::GetFullPath($Output)
[IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($Output)) | Out-Null

Add-Type -AssemblyName System.IO.Compression
Add-Type -AssemblyName System.IO.Compression.FileSystem

function Add-File([string]$diskPath, [string]$entry) {
    if (!(Test-Path -LiteralPath $diskPath -PathType Leaf)) {
        throw "Required release file is missing: $diskPath"
    }
    [IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $diskPath, "Tantei/$entry",
        [IO.Compression.CompressionLevel]::Optimal) | Out-Null
}

$temp = "$Output.$([guid]::NewGuid()).tmp"
try {
    $zip = [IO.Compression.ZipFile]::Open($temp, [IO.Compression.ZipArchiveMode]::Create)
    try {
        Add-File $Launcher 'Tantei.exe'
        foreach ($name in 'recomplauncher.json', 'README.md', 'Tantei.cmd', 'native/LICENSE.txt', 'native/NOTICE.txt') {
            Add-File (Join-Path $project $name) $name
        }
    } finally { $zip.Dispose() }
    if ([IO.File]::Exists($Output)) { [IO.File]::Replace($temp, $Output, [NullString]::Value) }
    else { [IO.File]::Move($temp, $Output) }
    Get-Item -LiteralPath $Output | Select-Object FullName, Length
} finally {
    if ([IO.File]::Exists($temp)) { [IO.File]::Delete($temp) }
}
