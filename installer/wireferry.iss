; WireFerry installer (Inno Setup 7). Built by tools\build-installer.ps1, which
; passes AppVersion, Exe, IconFile and OutputDir, and AppName when the app is
; built under another name (docs/building.md#another-name).
;
; Compiled twice, so nobody downloads a program their PC doesn't use: with X64
; defined for the 64-bit build (64-bit Windows 10 and 11), without it for the
; 32-bit Windows 7 build, which works on every PC. Both are the same app to
; Windows (AppId, folder), so either one updates the other. Installs for all
; users, adds the Windows Firewall rules while it has administrator rights, and
; quits a running WireFerry (it lives on in the tray) before replacing or
; removing it.

#ifndef AppName
  #define AppName "WireFerry"
#endif
; Messages WireFerry's tray window understands (see src/tray.rs).
#define TrayClass "WireFerry.Tray"
#define WM_QUIT_APP "$8003"
#define OldPcSetup AppName + "-Setup-" + AppVersion + "-win7-x86"

[Setup]
AppId={{6E2F4C1A-9B7D-4E35-A8C2-3F51D0B7E964}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
; Shown in Windows' list of installed apps; winget compares it with its own.
AppPublisher=D. Ranjan
AppPublisherURL=https://wireferry.drhost.in/
AppSupportURL=https://github.com/d-ranjan/wireferry/issues
; Shown in the Setup file's Properties > Details.
VersionInfoVersion={#AppVersion}
VersionInfoDescription={#AppName} Setup
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=6.1
OutputDir={#OutputDir}
#ifdef X64
OutputBaseFilename={#AppName}-Setup-{#AppVersion}
#else
OutputBaseFilename={#OldPcSetup}
#endif
SetupIconFile={#IconFile}
UninstallDisplayIcon={app}\wireferry.exe
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; WireFerry is closed by [Code] below; the Restart Manager can't close a
; program that hides to the tray.
CloseApplications=no
; Makes Explorer refresh its icons, so shortcuts show a new icon at once.
ChangesAssociations=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#Exe}"; DestDir: "{app}"; DestName: "wireferry.exe"; Flags: ignoreversion
; The GNU GPL v3, WireFerry's licence, goes with the program.
Source: "{#SourcePath}..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\wireferry.exe"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\wireferry.exe"; Tasks: desktopicon

[Registry]
; Start at sign-in (on by default). Same entry WireFerry itself writes
; (src/autostart.rs); only added on a first install, or updated if present,
; so an upgrade doesn't undo the user turning it off.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "WireFerry"; ValueData: """{app}\wireferry.exe"" --minimized"; Check: ShouldStartAtSignIn

[Run]
Filename: "{app}\wireferry.exe"; Parameters: "--firewall allow"; StatusMsg: "Allowing {#AppName} through Windows Firewall..."; Flags: runhidden waituntilterminated
Filename: "{app}\wireferry.exe"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent runasoriginaluser
; A silent update (winget) has no last page to start it from: put a WireFerry
; that was running back in the tray.
Filename: "{app}\wireferry.exe"; Parameters: "--minimized"; Flags: nowait skipifnotsilent runasoriginaluser; Check: WasRunningBefore

[UninstallRun]
Filename: "{app}\wireferry.exe"; Parameters: "--firewall remove"; RunOnceId: "RemoveFirewallRules"; Flags: runhidden waituntilterminated

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

var
  WasInstalled, WasRunning: Boolean;

#ifdef X64
// The 64-bit build needs Windows 10 or later. Setup's own messages (MinVersion,
// ArchitecturesAllowed) wouldn't say which file to get instead.
function InitializeSetup: Boolean;
begin
  Result := IsX64Compatible and (GetWindowsVersion >= $0A000000);
  if not Result then
    SuppressibleMsgBox('This installer is for 64-bit Windows 10 and 11.' + #13#10#13#10 +
                       'For this PC, download {#OldPcSetup}.exe instead.',
                       mbInformation, MB_OK, IDOK);
end;
#endif

function ShouldStartAtSignIn: Boolean;
begin
  Result := (not WasInstalled) or RegValueExists(HKCU, RunKey, 'WireFerry');
end;

function WasRunningBefore: Boolean;
begin
  Result := WasRunning;
end;

// Ask a running WireFerry to quit (it saves its history first) and wait for it.
procedure QuitClass(TrayClass: String);
var
  Wnd: HWND;
  Waited: Integer;
begin
  Wnd := FindWindowByClassName(TrayClass);
  if Wnd = 0 then
    Exit;
  PostMessage(Wnd, {#WM_QUIT_APP}, 0, 0);
  Waited := 0;
  while (FindWindowByClassName(TrayClass) <> 0) and (Waited < 15000) do
  begin
    Sleep(100);
    Waited := Waited + 100;
  end;
end;

procedure QuitApp;
begin
  QuitClass('{#TrayClass}');
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  WasInstalled := FileExists(ExpandConstant('{app}\wireferry.exe'));
  WasRunning := FindWindowByClassName('{#TrayClass}') <> 0;
  QuitApp;
  Result := '';
end;

function InitializeUninstall: Boolean;
begin
  QuitApp;
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Entry: String;
begin
  if CurUninstallStep <> usPostUninstall then
    Exit;
  // The logs only matter while WireFerry is installed.
  DelTree(ExpandConstant('{userappdata}\WireFerry\logs'), True, True, True);
  // Remove start-at-sign-in if it points at this installation.
  if RegQueryStringValue(HKCU, RunKey, 'WireFerry', Entry) and
     (Pos(Lowercase(ExpandConstant('{app}')), Lowercase(Entry)) > 0) then
    RegDeleteValue(HKCU, RunKey, 'WireFerry');
  if not UninstallSilent and
     (MsgBox('Also delete your WireFerry settings and conversation history?' + #13#10#13#10 +
             'Files you received are kept either way.',
             mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES) then
  begin
    DelTree(ExpandConstant('{userappdata}\WireFerry'), True, True, True);
  end;
end;
