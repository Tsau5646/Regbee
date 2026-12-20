; Regbee installer for Windows (Inno Setup 6.3 or later).
;   ISCC packaging\windows\regbee.iss
; Needs target\release\regbee-gui.exe and regbee.exe, and version.iss with the version number:
;   #define AppVersion "0.2.0"
; (the release workflow writes it from Cargo.toml).

#include "version.iss"

[Setup]
; Never change AppId: it lets a new version replace the installed one.
AppId={{E42911F2-DD35-4A8D-AB1C-21158B37A599}
AppName=Regbee
AppVersion={#AppVersion}
AppPublisher=Tsau5646
AppPublisherURL=https://github.com/Tsau5646/Regbee
AppSupportURL=https://github.com/Tsau5646/Regbee/issues
AppUpdatesURL=https://github.com/Tsau5646/Regbee/releases
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\Regbee
DefaultGroupName=Regbee
DisableProgramGroupPage=yes
; For the current user by default (no administrator rights); the user can choose all users.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=Regbee-{#AppVersion}-windows-x64-setup
SetupIconFile=..\..\assets\icon\regbee.ico
UninstallDisplayIcon={app}\regbee-gui.exe
UninstallDisplayName=Regbee
WizardStyle=modern
Compression=lzma2
SolidCompression=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "french"; MessagesFile: "compiler:Languages\French.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\..\target\release\regbee-gui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\regbee.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.fr.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Regbee"; Filename: "{app}\regbee-gui.exe"
Name: "{autodesktop}\Regbee"; Filename: "{app}\regbee-gui.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\regbee-gui.exe"; Description: "{cm:LaunchProgram,Regbee}"; Flags: nowait postinstall skipifsilent
