; WireFerry installer (Inno Setup 7). Built by tools\build-installer.ps1, which
; passes AppVersion, X64Exe, X86Exe, IconFile and OutputDir, and AppName when
; the app is built under another name (docs/building.md#another-name).
;
; One installer for every PC: the 64-bit build on 64-bit Windows 10 and 11,
; the 32-bit Windows 7 build everywhere else. Installs for all users, adds the
; Windows Firewall rules while it has administrator rights, and quits a
; running WireFerry (it lives on in the tray) before replacing or removing it.

#ifndef AppName
  #define AppName "WireFerry"
#endif
; Messages WireFerry's tray window understands (see src/tray.rs).
#define TrayClass "WireFerry.Tray"
#define WM_QUIT_APP "$8003"

[Setup]
AppId={{6E2F4C1A-9B7D-4E35-A8C2-3F51D0B7E964}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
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
OutputBaseFilename={#AppName}-Setup-{#AppVersion}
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
Source: "{#X64Exe}"; DestDir: "{app}"; DestName: "wireferry.exe"; Check: UseX64Build; Flags: ignoreversion
Source: "{#X86Exe}"; DestDir: "{app}"; DestName: "wireferry.exe"; Check: not UseX64Build; Flags: ignoreversion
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

[UninstallRun]
Filename: "{app}\wireferry.exe"; Parameters: "--firewall remove"; RunOnceId: "RemoveFirewallRules"; Flags: runhidden waituntilterminated

[Code]
const
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';

var
  WasInstalled: Boolean;

// The 64-bit build needs Windows 10 or later.
function UseX64Build: Boolean;
begin
  Result := IsX64Compatible and (GetWindowsVersion >= $0A000000);
end;

function ShouldStartAtSignIn: Boolean;
begin
  Result := (not WasInstalled) or RegValueExists(HKCU, RunKey, 'WireFerry');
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
