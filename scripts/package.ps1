# Build a portable Windows x64 release folder and zip under .\dist
#
# The release folder is updated in place: its TypoRust-data\ (your settings and
# index when you run the portable copy) is never deleted or packaged. The zip
# is built from a clean staging folder. Older lowercase names (typorust-...,
# typorust.exe, typorust-data) are renamed to the TypoRust spelling in place.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
cargo build --release
$ver = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$name = "TypoRust-$ver-windows-x64"
$dist = Join-Path $root "dist"
$out = Join-Path $dist $name
$stage = Join-Path $dist "_stage\$name"
$files = "target\release\TypoRust.exe", "README.md", "LICENSE", "THIRD_PARTY.md"

if (Get-Process typorust -ErrorAction SilentlyContinue | Where-Object { $_.Path -and $_.Path.StartsWith($out, [StringComparison]::OrdinalIgnoreCase) }) {
    throw "Close the running portable TypoRust in $out first."
}

# Windows names are case-insensitive: fix the spelling with a two-step rename.
function Set-NameCase([string]$path, [string]$want) {
    if (-not (Test-Path -LiteralPath $path)) { return }
    $item = Get-Item -LiteralPath $path -Force
    if ($item.Name -ceq $want) { return }
    $tmp = "$want.renaming"
    Rename-Item -LiteralPath $item.FullName -NewName $tmp
    Rename-Item -LiteralPath (Join-Path $item.Parent.FullName $tmp) -NewName $want
}
Set-NameCase $out $name
Set-NameCase (Join-Path $out "typorust-data") "TypoRust-data"
if (Test-Path -LiteralPath "$out.zip") { Remove-Item -LiteralPath "$out.zip" }   # rebuilt below
$oldExe = Get-ChildItem -LiteralPath $out -Filter "typorust.exe" -ErrorAction SilentlyContinue | Where-Object { $_.Name -cne "TypoRust.exe" }
if ($oldExe) { Remove-Item -LiteralPath $oldExe.FullName }   # replaced by TypoRust.exe below

# Clean staging copy -> zip
if (Test-Path (Join-Path $dist "_stage")) { Remove-Item -Recurse -Force (Join-Path $dist "_stage") }
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item $files $stage
New-Item -ItemType File (Join-Path $stage "portable") | Out-Null   # portable-mode marker
Compress-Archive -Path "$stage\*" -DestinationPath "$out.zip" -Force
Remove-Item -Recurse -Force (Join-Path $dist "_stage")

# Release folder: overwrite program files only; keep TypoRust-data\
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item $files $out -Force
if (-not (Test-Path (Join-Path $out "portable"))) { New-Item -ItemType File (Join-Path $out "portable") | Out-Null }

Get-FileHash "$out.zip" -Algorithm SHA256 | Format-List
