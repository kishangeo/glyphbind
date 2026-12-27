# Builds a portable zip of Glyphbind: the app, the command-line tool, the manual and licences.
# Run after check.ps1 (which builds the release). Output: dist\Glyphbind-<version>-windows-x64.zip
# and its SHA-256 (for the winget manifest).
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$name = "Glyphbind-$version-windows-x64"
$stage = Join-Path "dist" $name
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage | Out-Null
foreach ($f in "target\release\glyphbind-app.exe", "target\release\glyphbind.exe") {
    if (-not (Test-Path $f)) { throw "$f is missing: run check.ps1 first" }
}
Copy-Item target\release\glyphbind-app.exe (Join-Path $stage "glyphbind-app.exe")
Copy-Item target\release\glyphbind.exe (Join-Path $stage "glyphbind.exe")
Copy-Item README.md, LICENSE $stage
& "$PSScriptRoot\packaging\office\build.ps1" -OutDir (Join-Path $stage "office")
Get-ChildItem docs -Filter *.pdf | Copy-Item -Destination $stage
New-Item -ItemType Directory -Force (Join-Path $stage "licences") | Out-Null
Copy-Item assets\fonts\LICENSE-Inter.txt (Join-Path $stage "licences")
$zip = "dist\$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path "$stage\*" -DestinationPath $zip
$hash = (Get-FileHash $zip -Algorithm SHA256).Hash
Set-Content -Encoding ascii "$zip.sha256" "$hash  $name.zip"
Write-Host "Built $zip ($([math]::Round((Get-Item $zip).Length / 1MB, 1)) MB), SHA-256 $hash"

# The installer too, when Inno Setup 6 is installed (per user or for everyone).
$iscc = @("$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if ($iscc) {
    # The layout glyphbind.iss expects (the same as the release workflow's).
    $inst = "dist\stage-x64"
    if (Test-Path $inst) { Remove-Item -Recurse -Force $inst }
    New-Item -ItemType Directory -Force $inst | Out-Null
    Copy-Item target\release\glyphbind-app.exe, target\release\glyphbind.exe, assets\fonts\LICENSE-Inter.txt, LICENSE $inst
    Get-ChildItem docs -Filter *.pdf | Copy-Item -Destination $inst
    Copy-Item -Recurse (Join-Path $stage "office") $inst
    & $iscc /Q "/DAppVersion=$version" "/DArch=x64" packaging\windows\glyphbind.iss
    if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }
    $setup = "dist\Glyphbind-$version-x64-setup.exe"
    Write-Host "Built $setup ($([math]::Round((Get-Item $setup).Length / 1MB, 1)) MB)"
} else {
    Write-Host "Inno Setup 6 not found: no installer (the release workflow makes one)"
}
