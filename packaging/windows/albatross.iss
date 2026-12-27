; Albatross - Inno Setup script (task 07)
; Per-user install: no admin / UAC prompt is required.
; The .ico (..\..\assets\packaging\albatross.ico) is the icon for
; the installer (SetupIconFile) and for the .exe (embed it with
; rcedit: rcedit target\release\albatross-app.exe --set-icon=assets\packaging\albatross.ico)

[Setup]
AppName=Albatross
AppVersion=0.1.0
AppPublisher=Aviary Labs
DefaultDirName={userappdata}\Albatross
OutputBaseFilename=albatross-setup
SetupIconFile=..\..\assets\packaging\albatross.ico
PrivilegesRequired=lowest
WizardStyle=modern

[Files]
Source: "..\..\target\release\albatross-app.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\packaging\albatross.ico"; DestDir: "{app}"

[Icons]
Name: "{userappdata}\Albatross\Albatross"; Filename: "{app}\albatross-app.exe"
