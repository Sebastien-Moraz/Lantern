; Windows installer of Lantern (Inno Setup 6.3 or later), per user: no administrator
; rights. Packages target\windows-dist\Lantern\ (scripts/build-windows.sh, which runs
; this script when `iscc` is on the PATH).
;
;   iscc /DAppVersion=0.2.0 packaging\windows\lantern.iss

#ifndef AppVersion
  #error Pass the version: iscc /DAppVersion=x.y.z lantern.iss
#endif

[Setup]
AppId={{6F1C9A52-3B7E-4D0A-9C41-8E2B5D7A1F36}
AppName=Lantern
AppVersion={#AppVersion}
AppPublisher=Lantern
AppPublisherURL=https://github.com/Sebastien-Moraz/Lantern
PrivilegesRequired=lowest
DefaultDirName={autopf}\Lantern
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SetupIconFile=..\..\assets\windows\lantern.ico
UninstallDisplayIcon={app}\lantern.exe
OutputDir=..\..\target\windows-dist
OutputBaseFilename=Lantern-{#AppVersion}-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern

[Languages]
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\..\target\windows-dist\Lantern\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Lantern"; Filename: "{app}\lantern.exe"
Name: "{autodesktop}\Lantern"; Filename: "{app}\lantern.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\lantern.exe"; Description: "{cm:LaunchProgram,Lantern}"; Flags: nowait postinstall skipifsilent
