; OxidBit Windows installer (Inno Setup 6).
;
; Built on GitHub Actions by .github/workflows/windows-build.yml:
;   ISCC.exe /DAppVersion=<version> /DAppVersion4=<a.b.c.d> installer\oxidbit.iss
;
; Per-user install into %LOCALAPPDATA%\Programs\OxidBit. No admin rights are
; needed. The in-app updater starts this installer through a hidden helper that
; waits for the old OxidBit process to exit first (releasing the single-instance
; mutex and executable lock), then runs:
;   OxidBit-Setup-<version>.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS
; In silent mode the [Run] entry starts the new version again unless /launch=0
; is passed (the CI installer smoke test uses /launch=0). For a manual install
; while OxidBit is running, CloseApplications=force lets the Windows Restart
; Manager close it before files are replaced.
; Do NOT add AppMutex: Setup checks AppMutex before Restart Manager, and
; /SUPPRESSMSGBOXES answers its prompt with Cancel, which would abort silent
; updates while the old app is still exiting.

#ifndef AppVersion
  #define AppVersion "0.5.1"
#endif
#ifndef AppVersion4
  #define AppVersion4 "0.5.1.0"
#endif

#define AppName "OxidBit"
#define AppExeName "oxidbit.exe"
#define AppPublisher "Co2Noss"
#define AppURL "https://github.com/Co2Noss/oxidbit"

[Setup]
; Stable application identity for upgrades and Add/Remove Programs.
AppId={{8D2F6B7A-4C1E-4E8B-9F42-6A7D0C3B5E91}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases/latest
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=OxidBit-Setup-{#AppVersion}
SetupIconFile=..\assets\oxidbit.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName} {#AppVersion}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=force
CloseApplicationsFilter=*.exe,*.dll
RestartApplications=no
VersionInfoVersion={#AppVersion4}
VersionInfoProductVersion={#AppVersion}
VersionInfoProductName={#AppName}
VersionInfoCompany={#AppPublisher}
VersionInfoDescription={#AppName} Setup
VersionInfoCopyright=Copyright (c) 2026 Co2Noss

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"; Comment: "OxidBit BitTorrent client"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
; No skipifsilent: interactive users get the Launch checkbox, and silent
; updates relaunch the new version automatically after the old app exits.
; /launch=0 suppresses the relaunch (used by the CI install smoke test).
Filename: "{app}\{#AppExeName}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall; Check: AllowLaunch

[Code]
function AllowLaunch: Boolean;
begin
  Result := ExpandConstant('{param:launch|1}') <> '0';
end;
