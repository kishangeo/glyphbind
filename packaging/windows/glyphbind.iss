; Glyphbind installer for Windows (Inno Setup 6). Installs for the current user by default
; (no administrator rights), or for everyone when run as administrator; Start menu entry,
; "Open with" for PDF files, glyphbind:// links, and the command-line tool on PATH.
;
;   iscc /DAppVersion=0.1.0 /DArch=x64 /DSourceDir=..\..\dist\stage-x64 packaging\windows\glyphbind.iss
;
; SourceDir holds glyphbind-app.exe, glyphbind.exe, tesseract\ (packaging/tesseract), office\
; (packaging/office/build.ps1: the Office add-in and the LibreOffice extension), the manual PDF and LICENSE-Inter.txt.
; Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

#ifndef AppVersion
  #define AppVersion "0.6.0"
#endif
#ifndef Arch
  #define Arch "x64"
#endif
; Inno Setup's names: "x64compatible" (x64 and ARM64 Windows, which runs x64 programs) and
; "arm64" (ARM64 Windows only; there is no "arm64compatible").
#if Arch == "arm64"
  #define ArchId "arm64"
#else
  #define ArchId "x64compatible"
#endif
#ifndef SourceDir
  #define SourceDir "..\..\dist\stage-" + Arch
#endif

[Setup]
AppId={{7B0E6A57-4C1D-4C7E-9B7A-6C2B9E8F1D42}
AppName=Glyphbind
AppVersion={#AppVersion}
AppVerName=Glyphbind {#AppVersion}
AppPublisher=Kishan Tiwari
AppContact=kishantiwari@iitkgp.ac.in
AppPublisherURL=https://glyphbind.vercel.app/
AppSupportURL=https://github.com/kishangeo/glyphbind/issues
AppUpdatesURL=https://github.com/kishangeo/glyphbind/releases
DefaultDirName={autopf}\Glyphbind
DefaultGroupName=Glyphbind
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed={#ArchId}
ArchitecturesInstallIn64BitMode={#ArchId}
OutputDir=..\..\dist
OutputBaseFilename=Glyphbind-{#AppVersion}-{#Arch}-setup
SetupIconFile=..\..\assets\logo\glyphbind.ico
UninstallDisplayIcon={app}\glyphbind-app.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ChangesAssociations=yes
ChangesEnvironment=yes
; Word, Excel and PowerPoint hold the add-in open: they are never closed for an update (below).
CloseApplicationsFilter=*.exe
MinVersion=10.0.17763

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "openwith"; Description: "Add Glyphbind to ""Open with"" for PDF files"; GroupDescription: "Files:"
Name: "officetab"; Description: "Add the Glyphbind tab to Word, Excel and PowerPoint"; GroupDescription: "Office and printing:"
Name: "printer"; Description: "Add the ""Glyphbind PDF"" printer (Windows asks for an administrator's consent)"; GroupDescription: "Office and printing:"
Name: "path"; Description: "Add the glyphbind command-line tool to PATH"; GroupDescription: "Command line:"; Flags: unchecked

[Files]
Source: "{#SourceDir}\glyphbind-app.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\glyphbind.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\tesseract\*"; DestDir: "{app}\tesseract"; Flags: ignoreversion recursesubdirs
Source: "{#SourceDir}\office\GlyphbindOffice.dll"; DestDir: "{app}\office"; Flags: ignoreversion; BeforeInstall: SetAsideAddin
Source: "{#SourceDir}\office\Glyphbind.oxt"; DestDir: "{app}\office"; Flags: ignoreversion
Source: "{#SourceDir}\*.pdf"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\LICENSE-Inter.txt"; DestDir: "{app}\licences"; Flags: ignoreversion
Source: "{#SourceDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{autoprograms}\Glyphbind"; Filename: "{app}\glyphbind-app.exe"
Name: "{autodesktop}\Glyphbind"; Filename: "{app}\glyphbind-app.exe"; Tasks: desktopicon

[Registry]
; "Open with" (the same ProgID as Glyphbind's own Help menu item).
Root: HKA; Subkey: "Software\Classes\Applications\glyphbind-app.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Glyphbind"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Glyphbind.PDF"; ValueType: string; ValueData: "PDF document"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Glyphbind.PDF\DefaultIcon"; ValueType: string; ValueData: """{app}\glyphbind-app.exe"",0"; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Glyphbind.PDF\shell\open\command"; ValueType: string; ValueData: """{app}\glyphbind-app.exe"" ""%1"""; Tasks: openwith
; (An empty string value: Windows lists the ProgID only when the value exists.)
Root: HKA; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "Glyphbind.PDF"; ValueData: ""; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Glyphbind.PDF"; ValueType: string; ValueName: "FriendlyTypeName"; ValueData: "PDF document"; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\glyphbind-app.exe\shell\open\command"; ValueType: string; ValueData: """{app}\glyphbind-app.exe"" ""%1"""; Tasks: openwith
; Settings > Apps > Default apps: Glyphbind as a PDF program.
Root: HKA; Subkey: "Software\Glyphbind\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Glyphbind"; Flags: uninsdeletekey; Tasks: openwith
Root: HKA; Subkey: "Software\Glyphbind\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "PDF editor built for research"; Tasks: openwith
Root: HKA; Subkey: "Software\Glyphbind\Capabilities\FileAssociations"; ValueType: string; ValueName: ".pdf"; ValueData: "Glyphbind.PDF"; Tasks: openwith
Root: HKA; Subkey: "Software\Glyphbind\Capabilities\URLAssociations"; ValueType: string; ValueName: "glyphbind"; ValueData: "glyphbind"; Tasks: openwith
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Glyphbind"; ValueData: "Software\Glyphbind\Capabilities"; Flags: uninsdeletevalue; Tasks: openwith
Root: HKA; Subkey: "Software\Classes\Applications\glyphbind-app.exe\SupportedTypes"; ValueType: string; ValueName: ".pdf"; ValueData: ""; Flags: uninsdeletekey; Tasks: openwith
; glyphbind:// links.
Root: HKA; Subkey: "Software\Classes\glyphbind"; ValueType: string; ValueData: "URL:Glyphbind link"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\glyphbind"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\glyphbind\shell\open\command"; ValueType: string; ValueData: """{app}\glyphbind-app.exe"" ""%1"""
; PATH (current user, or machine when installed for everyone).
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: NeedsPath(False); Tasks: path
Root: HKLM; Subkey: "SYSTEM\CurrentControlSet\Control\Session Manager\Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: NeedsPath(True); Tasks: path

[Run]
Filename: "{app}\glyphbind.exe"; Parameters: "office-addin"; Flags: runhidden runasoriginaluser; Tasks: officetab
; Not in a silent installation (winget, an update), where nobody expects Windows' question.
Filename: "{app}\glyphbind.exe"; Parameters: "printer"; Flags: runhidden skipifsilent; Tasks: printer
Filename: "{app}\glyphbind-app.exe"; Description: "{cm:LaunchProgram,Glyphbind}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\glyphbind.exe"; Parameters: "office-addin --remove"; Flags: runhidden; RunOnceId: "OfficeTab"
Filename: "{app}\glyphbind.exe"; Parameters: "printer --remove"; Flags: runhidden; RunOnceId: "Printer"

[UninstallDelete]
Type: files; Name: "{app}\office\GlyphbindOffice.old*"

[Code]
{ An add-in in use cannot be overwritten, but it can be renamed: Office takes the new one at its
  next start. }
procedure SetAsideAddin;
var
  Dll, Aside: string;
  N: Integer;
begin
  Dll := ExpandConstant('{app}\office\GlyphbindOffice.dll');
  for N := 1 to 9 do begin
    Aside := ExpandConstant('{app}\office\GlyphbindOffice.old') + IntToStr(N);
    DeleteFile(Aside);
    if FileExists(Dll) and not FileExists(Aside) then RenameFile(Dll, Aside);
  end;
end;

function NeedsPath(Machine: Boolean): Boolean;
var
  Old: string;
  Root: Integer;
  Key: string;
begin
  Result := (Machine = IsAdminInstallMode);
  if not Result then exit;
  if Machine then begin
    Root := HKEY_LOCAL_MACHINE;
    Key := 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';
  end else begin
    Root := HKEY_CURRENT_USER;
    Key := 'Environment';
  end;
  if RegQueryStringValue(Root, Key, 'Path', Old) then
    Result := Pos(';' + Uppercase(ExpandConstant('{app}')) + ';', ';' + Uppercase(Old) + ';') = 0;
end;

{ Uninstall: take this folder out of PATH again (user or machine, as installed). }
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Old, Dir: string;
  Root: Integer;
  Key: string;
  P: Integer;
begin
  if CurUninstallStep <> usPostUninstall then exit;
  if IsAdminInstallMode then begin
    Root := HKEY_LOCAL_MACHINE;
    Key := 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';
  end else begin
    Root := HKEY_CURRENT_USER;
    Key := 'Environment';
  end;
  if not RegQueryStringValue(Root, Key, 'Path', Old) then exit;
  Dir := ';' + Uppercase(ExpandConstant('{app}')) + ';';
  Old := ';' + Old + ';';
  P := Pos(Dir, Uppercase(Old));
  if P = 0 then exit;
  Delete(Old, P, Length(Dir) - 1);
  Old := Copy(Old, 2, Length(Old) - 2);
  RegWriteExpandStringValue(Root, Key, 'Path', Old);
end;
