; Installs Lokalschrift to Program Files, where only administrators can add files. That stops a DLL placed
; beside the exe, for example in a Downloads folder, from being loaded into it.
; Built by packaging/build.ps1, which passes AppVersion and DistDir.

#ifndef Privileges
  #define Privileges "admin"
#endif

[Setup]
AppId={{ABC4B006-2967-45B0-AD1A-5EFF1B575FB0}
AppName=Lokalschrift
AppVersion={#AppVersion}
AppPublisher=Lokalschrift
DefaultDirName={autopf}\Lokalschrift
DefaultGroupName=Lokalschrift
DisableProgramGroupPage=yes
PrivilegesRequired={#Privileges}
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputBaseFilename=lokalschrift-setup-{#AppVersion}
Compression=lzma2/fast
SolidCompression=no
SetupIconFile=..\assets\lokalschrift.ico
UninstallDisplayIcon={app}\lokalschrift.exe
CloseApplications=yes
; Always the default folder and start menu folder, and close a running copy first.
UsePreviousAppDir=no
UsePreviousGroup=no
AppMutex=Local\lokalschrift-single-instance
WizardStyle=modern

[Languages]
Name: "german"; MessagesFile: "compiler:Languages\German.isl"

[Files]
Source: "{#DistDir}\lokalschrift.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#DistDir}\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\NOTICE"; DestDir: "{app}"; DestName: "NOTICE.txt"; Flags: ignoreversion
Source: "{#DistDir}\runtime\*"; DestDir: "{app}\runtime"; Flags: ignoreversion recursesubdirs createallsubdirs

[InstallDelete]
; Everything the earlier Python versions installed.
Type: filesandordirs; Name: "{app}\_internal"

[Registry]
; Set from Lokalschrift's Settings, per user. Only removed here, so uninstalling leaves no entry behind.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Lokalschrift"; Flags: dontcreatekey uninsdeletevalue
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"; ValueType: none; ValueName: "Lokalschrift"; Flags: dontcreatekey uninsdeletevalue

[Icons]
Name: "{group}\Lokalschrift"; Filename: "{app}\lokalschrift.exe"

[Run]
Filename: "{app}\lokalschrift.exe"; Description: "Lokalschrift starten"; Flags: nowait postinstall skipifsilent runasoriginaluser
