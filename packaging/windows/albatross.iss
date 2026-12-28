; Albatross - Inno Setup script (task 07)
; Installs under Program Files (requires administrator approval).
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
DefaultDirName={autopf}\Albatross
UsePreviousAppDir=no
OutputBaseFilename=albatross-setup
SetupIconFile=..\..\assets\packaging\albatross.ico
LicenseFile=..\..\LICENSE
PrivilegesRequired=admin
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern

[Files]
Source: "..\..\target\release\albatross-app.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\assets\packaging\albatross.ico"; DestDir: "{app}"
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional icons:"; Flags: unchecked

[Icons]
Name: "{autoprograms}\Albatross"; Filename: "{app}\albatross-app.exe"
Name: "{autodesktop}\Albatross"; Filename: "{app}\albatross-app.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\albatross-app.exe"; Description: "{cm:LaunchProgram,Albatross}"; Flags: nowait postinstall skipifsilent runasoriginaluser
