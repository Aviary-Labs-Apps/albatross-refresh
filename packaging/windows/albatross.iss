; Albatross - Inno Setup script (task 07)
; Per-user install: no admin / UAC prompt is required.
; The .ico (..\..\assets\packaging\albatross.ico) is the icon for
; the installer (SetupIconFile) and for the .exe (embed it with
; rcedit: rcedit target\release\albatross-app.exe --set-icon=assets\packaging\albatross.ico)

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif

[Setup]
AppName=Albatross
AppVersion={#AppVersion}
AppPublisher=Aviary Labs
DefaultDirName={userappdata}\Albatross
OutputBaseFilename=albatross-setup
SetupIconFile=..\..\assets\packaging\albatross.ico
LicenseFile=..\..\LICENSE
PrivilegesRequired=lowest
WizardStyle=modern

[Files]
Source: "..\..\target\release\albatross-app.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\packaging\albatross.ico"; DestDir: "{app}"
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"

[Icons]
Name: "{userappdata}\Albatross\Albatross"; Filename: "{app}\albatross-app.exe"
