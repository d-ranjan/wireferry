; LANShare installer (Inno Setup 7). Built by tools\build-installer.ps1, which
; passes AppVersion, X64Exe, X86Exe, IconFile and OutputDir.
;
; One installer for every PC: the 64-bit build on 64-bit Windows 10 and 11,
; the 32-bit Windows 7 build everywhere else. Installs for all users, adds the
; Windows Firewall rules while it has administrator rights, and quits a
; running LANShare (it lives on in the tray) before replacing or removing it.

#define AppName "LANShare"
; Messages LANShare's tray window understands (see src/tray.rs).
#define TrayClass "LANShare.Tray"
#define WM_QUIT_APP "$8003"

[Setup]
AppId={{6E2F4C1A-9B7D-4E35-A8C2-3F51D0B7E964}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
; The update master checks both when publishing (src/update/master.rs).
VersionInfoVersion={#AppVersion}
VersionInfoDescription={#AppName} Setup
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=6.1
OutputDir={#OutputDir}
OutputBaseFilename=LANShare-Setup-{#AppVersion}
SetupIconFile={#IconFile}
UninstallDisplayIcon={app}\lanshare.exe
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; LANShare is closed by [Code] below; the Restart Manager can't close a
; program that hides to the tray.
CloseApplications=no
; Makes Explorer refresh its icons, so shortcuts show a new icon at once.
ChangesAssociations=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#X64Exe}"; DestDir: "{app}"; DestName: "lanshare.exe"; Check: UseX64Build; Flags: ignoreversion
Source: "{#X86Exe}"; DestDir: "{app}"; DestName: "lanshare.exe"; Check: not UseX64Build; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\lanshare.exe"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\lanshare.exe"; Tasks: desktopicon

[Registry]
; Start at sign-in (on by default). Same entry LANShare itself writes
; (src/autostart.rs); only added on a first install, or updated if present,
; so an upgrade doesn't undo the user turning it off.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "LANShare"; ValueData: """{app}\lanshare.exe"" --minimized"; Check: ShouldStartAtSignIn

[Run]
Filename: "{app}\lanshare.exe"; Parameters: "--firewall allow"; StatusMsg: "Allowing LANShare through Windows Firewall..."; Flags: runhidden waituntilterminated
Filename: "{app}\lanshare.exe"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent runasoriginaluser
; LANShare updating itself runs Setup with /SILENT /RELAUNCH=1 (src/update/updater.rs):
; start the new version again.
Filename: "{app}\lanshare.exe"; Flags: nowait runasoriginaluser; Check: Relaunch

[UninstallRun]
Filename: "{app}\lanshare.exe"; Parameters: "--firewall remove"; RunOnceId: "RemoveFirewallRules"; Flags: runhidden waituntilterminated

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

function Relaunch: Boolean;
begin
  Result := ExpandConstant('{param:relaunch|0}') = '1';
end;

function ShouldStartAtSignIn: Boolean;
begin
  Result := (not WasInstalled) or RegValueExists(HKCU, RunKey, 'LANShare');
end;

// Ask a running LANShare to quit (it saves its history first) and wait for it.
procedure QuitLANShare;
var
  Wnd: HWND;
  Waited: Integer;
begin
  Wnd := FindWindowByClassName('{#TrayClass}');
  if Wnd = 0 then
    Exit;
  PostMessage(Wnd, {#WM_QUIT_APP}, 0, 0);
  Waited := 0;
  while (FindWindowByClassName('{#TrayClass}') <> 0) and (Waited < 15000) do
  begin
    Sleep(100);
    Waited := Waited + 100;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  WasInstalled := FileExists(ExpandConstant('{app}\lanshare.exe'));
  QuitLANShare;
  Result := '';
end;

function InitializeUninstall: Boolean;
begin
  QuitLANShare;
  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Entry: String;
begin
  if CurUninstallStep <> usPostUninstall then
    Exit;
  // The logs only matter while LANShare is installed.
  DelTree(ExpandConstant('{userappdata}\lanshare\logs'), True, True, True);
  // Remove start-at-sign-in if it points at this installation.
  if RegQueryStringValue(HKCU, RunKey, 'LANShare', Entry) and
     (Pos(Lowercase(ExpandConstant('{app}')), Lowercase(Entry)) > 0) then
    RegDeleteValue(HKCU, RunKey, 'LANShare');
  if not UninstallSilent and
     (MsgBox('Also delete your LANShare settings and conversation history?' + #13#10#13#10 +
             'Files you received are kept either way.',
             mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES) then
    DelTree(ExpandConstant('{userappdata}\lanshare'), True, True, True);
end;
