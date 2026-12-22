# Builds Glyphbind's MSIX package (Microsoft Store upload, or sideloading when signed).
# Needs the Windows SDK (makeappx.exe, signtool.exe); GitHub's windows-latest runners have it.
#
#   .\packaging\msix\build-msix.ps1 -Exe target\x86_64-pc-windows-msvc\release\glyphbind-app.exe `
#       -Cli target\x86_64-pc-windows-msvc\release\glyphbind.exe `
#       -Tesseract dist\tesseract-windows-x64 -Arch x64
#
# For the Store: pass -IdentityName, -Publisher ("CN=..." exactly as Partner Center shows) and
# -PublisherDisplayName; upload the .msix (or the .msixbundle from -Bundle) unsigned: the Store
# signs it. For sideloading: also pass -Pfx (and -PfxPassword) whose subject equals -Publisher.
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
param(
    [Parameter(Mandatory)] [string] $Exe,
    [Parameter(Mandatory)] [string] $Cli,
    # The folder made by packaging/tesseract/build.sh for this processor.
    [Parameter(Mandatory)] [string] $Tesseract,
    [ValidateSet("x64", "arm64")] [string] $Arch = "x64",
    [string] $IdentityName = "KishanTiwari.Glyphbind",
    [string] $Publisher = "CN=Kishan Tiwari",
    [string] $PublisherDisplayName = "Kishan Tiwari",
    [string] $OutDir = "dist",
    [string] $Pfx = "",
    [string] $PfxPassword = "",
    # A folder with makeappx.exe / makepri.exe when the Windows SDK is not installed, e.g. the
    # x64 folder of Microsoft's "Microsoft.Windows.SDK.BuildTools" NuGet package.
    [string] $SdkBin = $env:WINDOWS_SDK_BIN
)
$ErrorActionPreference = "Stop"
$root = Resolve-Path (Join-Path $PSScriptRoot "..\..")
Set-Location $root

function Find-SdkTool([string] $name) {
    if ($SdkBin -and (Test-Path (Join-Path $SdkBin $name))) { return (Join-Path $SdkBin $name) }
    $kits = "${env:ProgramFiles(x86)}\Windows Kits\10\bin"
    $hit = Get-ChildItem $kits -Directory -Filter "10.*" -ErrorAction SilentlyContinue | Sort-Object Name -Descending |
        ForEach-Object { Join-Path $_.FullName "x64\$name" } | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $hit) { throw "$name not found: install the Windows 10/11 SDK" }
    $hit
}

# Package version: four numbers, the last 0 (the Store reserves it).
$v = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"(\d+)\.(\d+)\.(\d+)').Matches[0].Groups
$version = "$($v[1].Value).$($v[2].Value).$($v[3].Value).0"

$layout = Join-Path $OutDir "msix-$Arch"
if (Test-Path $layout) { Remove-Item -Recurse -Force $layout }
New-Item -ItemType Directory -Force $layout | Out-Null
Copy-Item $Exe (Join-Path $layout "glyphbind-app.exe")
Copy-Item $Cli (Join-Path $layout "glyphbind.exe")
Copy-Item -Recurse $Tesseract (Join-Path $layout "tesseract")
Copy-Item -Recurse packaging\msix\Assets (Join-Path $layout "Assets")
Copy-Item assets\fonts\LICENSE-Inter.txt $layout
# (No separate copy of the manual: it is built into the app; Help → Save the user manual as PDF.)

$manifest = Get-Content packaging\msix\AppxManifest.xml -Raw
$esc = { param($s) [System.Security.SecurityElement]::Escape($s) }
$manifest = $manifest.Replace("@IDENTITY_NAME@", (& $esc $IdentityName)).Replace("@PUBLISHER@", (& $esc $Publisher)).
    Replace("@PUBLISHER_DISPLAY@", (& $esc $PublisherDisplayName)).Replace("@VERSION@", $version).Replace("@ARCH@", $Arch)
[System.IO.File]::WriteAllText((Join-Path $layout "AppxManifest.xml"), $manifest, (New-Object System.Text.UTF8Encoding $false))

# Scaled images are looked up through a resource index.
$makepri = Find-SdkTool "makepri.exe"
Push-Location $layout
& $makepri createconfig /cf priconfig.xml /dq en-US /o | Out-Null
& $makepri new /pr . /cf priconfig.xml /of resources.pri /o | Out-Null
Remove-Item priconfig.xml
Pop-Location

$msix = Join-Path $OutDir "Glyphbind-$version-$Arch.msix"
& (Find-SdkTool "makeappx.exe") pack /o /d $layout /p $msix
if ($LASTEXITCODE -ne 0) { throw "makeappx failed" }

if ($Pfx) {
    $signArgs = @("sign", "/fd", "SHA256", "/f", $Pfx, "/tr", "http://timestamp.digicert.com", "/td", "SHA256")
    if ($PfxPassword) { $signArgs += @("/p", $PfxPassword) }
    & (Find-SdkTool "signtool.exe") @signArgs $msix
    if ($LASTEXITCODE -ne 0) { throw "signtool failed" }
}
Write-Host "Built $msix"
