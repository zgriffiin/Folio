; The Folio setup wizard, built by scripts/build-installer.ps1 with Inno Setup 6.
; It first asks whether to install for all users (C:\Program Files, needs admin rights) or for
; the current user only (no admin rights), and registers Folio as an app that can open PDFs.
; Windows does not let an app make itself the default, so the last page offers to open
; Settings, where the user picks Folio for .pdf.

#ifndef AppVersion
  #error Run scripts/build-installer.ps1, which passes the version from Cargo.toml.
#endif

[Setup]
AppId={{8BD2F298-2A74-4069-AEF1-F3F1CAA03D60}
AppName=Folio
AppVersion={#AppVersion}
AppPublisher=Folio
VersionInfoVersion={#AppVersion}
SourceDir=..
OutputDir=target\installer
OutputBaseFilename=Folio-setup-{#AppVersion}
SetupIconFile=assets\folio.ico
UninstallDisplayIcon={app}\folio.exe
UninstallDisplayName=Folio
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=dialog
DefaultDirName={autopf}\Folio
; The folder follows the choice above. A free choice let a "me only" install pick
; C:\Program Files, which fails with "access denied".
DisableDirPage=yes
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
ChangesAssociations=yes
CloseApplications=yes
WizardStyle=modern
Compression=lzma2
SolidCompression=yes

[Tasks]
Name: desktopicon; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "target\release\folio.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "deps\pdfium\bin\pdfium.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"
Source: "deps\pdfium\LICENSE"; DestDir: "{app}"; DestName: "PDFium-LICENSE.txt"
Source: "target\THIRD-PARTY-LICENSES.txt"; DestDir: "{app}"

[Icons]
Name: "{autoprograms}\Folio"; Filename: "{app}\folio.exe"
Name: "{autodesktop}\Folio"; Filename: "{app}\folio.exe"; Tasks: desktopicon

[Registry]
; How Windows opens a PDF with Folio, and the icon it shows for those files.
Root: HKA; Subkey: "Software\Classes\Folio.PDF"; ValueType: string; ValueData: "PDF Document"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Folio.PDF\DefaultIcon"; ValueType: string; ValueData: "{app}\folio.exe,0"
Root: HKA; Subkey: "Software\Classes\Folio.PDF\shell\open\command"; ValueType: string; ValueData: """{app}\folio.exe"" ""%1"""
; Folio in the "Open with" list for .pdf files.
Root: HKA; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "Folio.PDF"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\Applications\folio.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Folio"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\folio.exe\SupportedTypes"; ValueType: string; ValueName: ".pdf"; ValueData: ""
; Folio on the Settings > Apps > Default apps page.
Root: HKA; Subkey: "Software\Folio"; Flags: uninsdeletekeyifempty
Root: HKA; Subkey: "Software\Folio\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Folio"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Folio\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "View PDFs and organize their pages."
Root: HKA; Subkey: "Software\Folio\Capabilities\FileAssociations"; ValueType: string; ValueName: ".pdf"; ValueData: "Folio.PDF"
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Folio"; ValueData: "Software\Folio\Capabilities"; Flags: uninsdeletevalue

[Run]
; runasoriginaluser: Settings and Folio open as the signed-in user, not as the admin that installed.
Filename: "ms-settings:defaultapps?registeredAppMachine=Folio"; Description: "Make Folio the default app for PDFs (opens Windows Settings)"; Flags: postinstall shellexec skipifsilent runasoriginaluser; Check: IsAdminInstallMode
Filename: "ms-settings:defaultapps?registeredAppUser=Folio"; Description: "Make Folio the default app for PDFs (opens Windows Settings)"; Flags: postinstall shellexec skipifsilent runasoriginaluser; Check: not IsAdminInstallMode
Filename: "{app}\folio.exe"; Description: "Start Folio"; Flags: postinstall nowait skipifsilent unchecked runasoriginaluser
; "Update now" in Folio closes Folio and runs the setup with /SILENT /RESTARTFOLIO (src/update.rs),
; so Folio starts again when the update is done.
Filename: "{app}\folio.exe"; Flags: nowait runasoriginaluser; Check: RestartFolio

[Code]
function RestartFolio: Boolean;
var
  I: Integer;
begin
  Result := False;
  if not WizardSilent then
    Exit;
  for I := 1 to ParamCount do
    if CompareText(ParamStr(I), '/RESTARTFOLIO') = 0 then
      Result := True;
end;
