; Haven — Windows 11 Branded Installer & Uninstaller (Inno Setup 6)
; Copyright (C) 2026 TomateMozzarella — GNU GPL v3.0

#define MyAppName "Haven"
#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif
#define MyAppPublisher "TomateMozzarella"
#define MyAppURL "https://github.com/TomateMozzarella/haven"
#define MyAppExeName "haven-ui.exe"
#define MyDaemonExeName "havend.exe"
#define MyTrayExeName "haven-tray.exe"

[Setup]
AppId={{7E8B4D29-4A61-4F3C-9C84-HAVEN0000001}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
LicenseFile=..\..\LICENSE
OutputDir=Output
OutputBaseFilename=Haven-Setup-{#MyAppVersion}-x64
SetupIconFile=assets\haven.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName} — Encrypted Backup
WizardStyle=modern
WizardSizePercent=110
WizardImageFile=assets\wizard-sidebar.bmp
WizardSmallImageFile=assets\wizard-small.bmp
Compression=lzma2/ultra64
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
DisableProgramGroupPage=yes
CloseApplications=yes

[Languages]
Name: "german"; MessagesFile: "compiler:Languages\German.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
german.TaskAutostart=Haven Hintergrund-Daemon & System-Tray beim Windows-Start automatisch starten (empfohlen)
english.TaskAutostart=Start Haven background daemon & system tray automatically with Windows (recommended)
german.TaskDesktop=Desktop-Verknüpfung erstellen
english.TaskDesktop=Create a desktop shortcut
german.KeepConfigPrompt=Möchtest du deine Haven Backup-Konfiguration und lokalen Protokolle behalten?%n%nKlicke „Ja“, um deine Einstellungen zu behalten (empfohlen für Neuinstallation), oder „Nein“, um alle Daten vollständig zu entfernen.
english.KeepConfigPrompt=Do you want to keep your Haven backup configuration and local logs?%n%nClick Yes to keep your settings (recommended for reinstalls), or No to remove all local data.

[Tasks]
Name: "autostart"; Description: "{cm:TaskAutostart}"; GroupDescription: "Autostart:"; Flags: checkedonce
Name: "desktopicon"; Description: "{cm:TaskDesktop}"; GroupDescription: "Verknüpfungen:"; Flags: unchecked

[Files]
Source: "..\..\target\release\havend.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\haven-tray.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\target\release\haven.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\apps\haven-ui\src-tauri\target\release\haven-ui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "assets\haven.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\haven.ico"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\haven.ico"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "HavenDaemon"; ValueData: """{app}\{#MyDaemonExeName}"""; Flags: uninsdeletevalue; Tasks: autostart
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "HavenTray"; ValueData: """{app}\{#MyTrayExeName}"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\{#MyDaemonExeName}"; Flags: nowait runhidden skipifsilent
Filename: "{app}\{#MyTrayExeName}"; Flags: nowait skipifsilent
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[Code]
procedure StopHavenProcesses();
var
  ResultCode: Integer;
begin
  Exec('taskkill.exe', '/F /IM haven-ui.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec('taskkill.exe', '/F /IM haven-tray.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec('taskkill.exe', '/F /IM havend.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopHavenProcesses();
  Result := '';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: String;
begin
  if CurUninstallStep = usUninstall then
  begin
    StopHavenProcesses();
  end;
  if CurUninstallStep = usPostUninstall then
  begin
    DataDir := ExpandConstant('{localappdata}\TomateMozzarella\haven');
    if DirExists(DataDir) then
    begin
      if MsgBox(CustomMessage('KeepConfigPrompt'), mbConfirmation, MB_YESNO or MB_DEFBUTTON1) = IDNO then
      begin
        DelTree(DataDir, True, True, True);
      end;
    end;
  end;
end;
