# Builds the Office add-in (GlyphbindOffice.dll) into -OutDir, with the C# compiler that is part of
# Windows. The LibreOffice extension (packaging/libreoffice) is zipped beside it.
#   .\packaging\office\build.ps1 -OutDir dist\stage-x64\office
# Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>
param([Parameter(Mandatory)] [string] $OutDir)
$ErrorActionPreference = "Stop"
$root = Resolve-Path (Join-Path $PSScriptRoot "..\..")
New-Item -ItemType Directory -Force $OutDir | Out-Null
$out = (Resolve-Path $OutDir).Path
$csc = "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe", "$env:WINDIR\Microsoft.NET\FrameworkArm64\v4.0.30319\csc.exe", "$env:WINDIR\Microsoft.NET\Framework\v4.0.30319\csc.exe" | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $csc) { throw "The .NET Framework 4 compiler was not found" }
& $csc /nologo /target:library /platform:anycpu /optimize+ /warnaserror "/out:$out\GlyphbindOffice.dll" `
    "/resource:$PSScriptRoot\ribbon.xml,ribbon.xml" "/resource:$root\assets\logo\glyphbind-icon-64.png,icon.png" `
    /r:System.dll /r:System.Core.dll /r:Microsoft.CSharp.dll /r:System.Drawing.dll /r:System.Windows.Forms.dll "$PSScriptRoot\GlyphbindOffice.cs"
if ($LASTEXITCODE -ne 0) { throw "The Office add-in did not compile" }
Write-Host "Built $out\GlyphbindOffice.dll"
python "$root\packaging\libreoffice\build.py" $out
if ($LASTEXITCODE -ne 0) { throw "The LibreOffice extension was not made" }
