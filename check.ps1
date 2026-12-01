# Runs what CI runs: build, all tests, and a command-line smoke test.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
# Usage:  .\check.ps1        (from the glyphbind folder)
Set-Location $PSScriptRoot
# A running Glyphbind locks its .exe; Windows allows renaming it, so the build can write a new one.
$exe = 'target/release/glyphbind-app.exe'
if ((Get-Process glyphbind-app -ErrorAction SilentlyContinue) -and (Test-Path $exe)) {
    Remove-Item 'target/release/glyphbind-app.old.exe' -ErrorAction SilentlyContinue
    Rename-Item $exe 'glyphbind-app.old.exe'
}
# Release builds replace local folders in panic messages with neutral prefixes, so the
# executable carries no user name. (Kept here, not in .cargo/config.toml, which cannot read
# environment variables; the encoded form keeps paths with spaces whole.)
$env:CARGO_ENCODED_RUSTFLAGS = @("-C", "link-self-contained=yes", "--remap-path-prefix=$PSScriptRoot=/src", "--remap-path-prefix=$env:USERPROFILE\.cargo=/cargo", "--remap-path-prefix=$env:USERPROFILE\.rustup=/rustup") -join [char]0x1f
cargo build --workspace --release
if ($LASTEXITCODE) { exit $LASTEXITCODE }
cargo test --workspace
if ($LASTEXITCODE) { exit $LASTEXITCODE }
& ./target/release/glyphbind.exe inspect docs/USER_MANUAL.pdf | Out-Null
if ($LASTEXITCODE) { exit $LASTEXITCODE }
Write-Host "All checks passed." -ForegroundColor Green
