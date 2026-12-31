# Builds mCut and packs it for download: dist\mCut-<version>-win64.zip (+ .sha256).
# Run from the project folder:   powershell -ExecutionPolicy Bypass -File package.ps1 -Version 0.3.0
# -Version sets the new version number first (leave it out to build the current one again).
#
# mCut updates itself from the newest GitHub release: attach the zip this makes, with its
# name unchanged (the version is read from the name).
param([string]$Version)
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot

if ($Version) {
    if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw "The version has to look like 0.3.0" }
    $toml = [IO.File]::ReadAllText("$PSScriptRoot\Cargo.toml")
    $toml = ([regex]'(?m)^version\s*=\s*"[^"]+"').Replace($toml, "version = `"$Version`"", 1)
    [IO.File]::WriteAllText("$PSScriptRoot\Cargo.toml", $toml)
}

$ver = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$name = "mCut-$ver-win64"

Write-Host "Building mCut $ver (release)..."
# Static C runtime (no Visual C++ Redistributable needed), and no local folder names
# (user name, project path) in the program's error messages.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
$rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE ".rustup" }
$env:RUSTFLAGS = "-C target-feature=+crt-static " +
    "--remap-path-prefix=$(Join-Path $cargoHome 'registry\src')=crates " +
    "--remap-path-prefix=$cargoHome=cargo " +
    "--remap-path-prefix=$rustupHome=rustup " +
    "--remap-path-prefix=$PSScriptRoot=mcut " +
    "--remap-path-prefix=$env:USERPROFILE=home"
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "build failed" }
$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "target" }
$exe = Join-Path $target "release\mcut.exe"

$out = Join-Path "dist" $name
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item $exe (Join-Path $out "mcut.exe")
(Get-Content assets\README-download.txt -Raw).Replace("{VERSION}", $ver) | Set-Content (Join-Path $out "README.txt") -Encoding utf8
Copy-Item assets\THIRD-PARTY-NOTICES.txt (Join-Path $out "THIRD-PARTY-NOTICES.txt")

$zip = Join-Path "dist" "$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path (Join-Path $out "*") -DestinationPath $zip
$hash = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
"$hash  $name.zip" | Set-Content "$zip.sha256" -Encoding ascii

Write-Host ""
Write-Host "Done: $zip"
Write-Host "SHA-256: $hash"
