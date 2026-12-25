; Per-user Windows installer for Qurir (no admin privileges required).
; Built in CI via Inno Setup 6 (`ISCC.exe`):
;   ISCC /DMyAppVersion=0.1.1 /DMyExePath=target\release\qurir.exe /DMyOutputDir=dist /DMyOutputBaseFilename=qurir-v0.1.1-windows-x64-setup installer\qurir.iss

#ifndef MyAppVersion
  #define MyAppVersion "0.1.1"
#endif
#ifndef MyExePath
  #define MyExePath "..\target\release\qurir.exe"
#endif
#ifndef MyOutputDir
  #define MyOutputDir "..\dist"
#endif
#ifndef MyOutputBaseFilename
  #define MyOutputBaseFilename "qurir-windows-x64-setup"
#endif

[Setup]
AppId={{8E9D5C4F-2A61-4E53-9B3C-6F1C74A5D201}
AppName=Qurir
AppVersion={#MyAppVersion}
AppVerName=Qurir {#MyAppVersion}
AppPublisher=jateez
AppPublisherURL=https://github.com/jateez/qurir
AppSupportURL=https://github.com/jateez/qurir/issues
DefaultDirName={localappdata}\Programs\Qurir
DefaultGroupName=Qurir
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#MyOutputDir}
OutputBaseFilename={#MyOutputBaseFilename}
SetupIconFile=..\crates\app\assets\brand\qurir.ico
UninstallDisplayIcon={app}\qurir.exe
UninstallDisplayName=Qurir
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
CloseApplications=force
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#MyExePath}"; DestDir: "{app}"; DestName: "qurir.exe"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Qurir"; Filename: "{app}\qurir.exe"; WorkingDir: "{app}"; Comment: "Offline-first API client"
Name: "{autodesktop}\Qurir"; Filename: "{app}\qurir.exe"; WorkingDir: "{app}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\qurir.exe"; ValueType: string; ValueName: ""; ValueData: "{app}\qurir.exe"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\qurir.exe"; ValueType: string; ValueName: "Path"; ValueData: "{app}"; Flags: uninsdeletekey

[Run]
Filename: "{app}\qurir.exe"; Description: "{cm:LaunchProgram,Qurir}"; Flags: nowait postinstall skipifsilent
