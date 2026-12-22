; Nova.iss — Professional Windows installer for Nova (per-user, no admin).
;
; Build (via packaging\build-installer.ps1):
;   iscc /DMyAppVersion=<ver> /DSourceDir=<stage> /O<out> Nova.iss
;
; Produces Nova-Setup-x64.exe — a single setup wizard. Installation is native
; Inno Setup (registry/PATH via Pascal, shortcuts via COM). The only PowerShell
; usage is a one-shot Authenticode check of the downloaded WebView2 bootstrapper
; before it is executed. No setup scripts are generated at runtime.

#ifndef MyAppVersion
  #define MyAppVersion "0.1.0"
#endif

#ifndef SourceDir
  #define SourceDir "..\dist\stage"
#endif

#define MyAppName "Nova"
#define MyAppPublisher "Nova contributors"
#define MyAppExeName "nova.exe"
#define MyAppUpdaterExeName "nova-updater.exe"
#define DefaultDirName "{localappdata}\Programs\Nova"
#define DefaultGroupName "Nova"
#define AppId "{{8F3B2A61-5C7D-4E29-9A1B-6D0C4E8F2A33}"
; Official Microsoft WebView2 Runtime installer (evergreen standalone, large).
#define WebView2Url "https://go.microsoft.com/fwlink/?linkid=2124701"

[Setup]
AppId={#AppId}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={#DefaultDirName}
DefaultGroupName={#DefaultGroupName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputBaseFilename=Nova-Setup-x64
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
UsePreviousAppDir=yes
DisableDirPage=no
LicenseFile=..\LICENSE
ChangesAssociations=yes
MinVersion=10.0
VersionInfoVersion={#MyAppVersion}
VersionInfoCompany={#MyAppPublisher}
VersionInfoDescription={#MyAppName} Setup
VersionInfoProductName={#MyAppName}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "{#SourceDir}\{#MyAppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\{#MyAppUpdaterExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Code]
var
  OptsPage: TWizardPage;
  SummaryMemo: TMemo;
  DonePage: TWizardPage;
  DoneMemo: TMemo;
  ChkPath, ChkAssoc, ChkStartMenu, ChkDesktop, ChkWebview, ChkLaunch: TNewCheckBox;
  SetupDone: Boolean;
  PathStatus, AssocStatus, StartMenuStatus, DesktopStatus: String;

const
  WebView2ClientId = '{56EB30CF-63A0-491e-B245-C6C79E1E9F4C}';
  WebView2RegKey = 'SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\' + WebView2ClientId;
  PathMarkerKey = 'Software\Nova\Installer';
  PathMarkerValue = 'PathDir';
  BackupKey = 'Software\Nova\Installer\AssocBackup';
  { Unique, Nova-owned ProgID (never assume a pre-existing ProgID is ours). }
  ProgID = 'NovaSourceFile.8F3B2A61-5C7D-4E29-9A1B-6D0C4E8F2A33';
  UserChoiceKey = 'Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.nova\UserChoice';

{ ---------- tiny helpers ---------- }

function MessageBox(hWnd: Integer; lpText, lpCaption: String; uType: Cardinal): Integer;
  external 'MessageBoxW@user32.dll stdcall';

procedure ShowInfo(msg: String);
begin
  MessageBox(0, msg, 'Nova Setup', MB_OK);
end;

function SendMessageTimeout(hWnd: Integer; Msg: Cardinal; wParam, lParam: Cardinal;
  fuFlags: Cardinal; uTimeout: Cardinal; out lpdwResult: Cardinal): Cardinal;
  external 'SendMessageTimeoutW@user32.dll stdcall';

procedure BroadcastEnvChange;
var
  dummy: Cardinal;
begin
  SendMessageTimeout($FFFF, $1A, 0, 0, 2, 5000, dummy);
end;

function BoolToStr(b: Boolean): String;
begin
  if b then Result := '1' else Result := '0';
end;

{ Run a hidden PowerShell snippet from a temp file; returns its exit code.
  Used ONLY for the one-shot Authenticode check of the WebView2 bootstrapper. }
function RunPsText(script: String): Integer;
var
  psPath: String;
  code: Integer;
begin
  psPath := ExpandConstant('{tmp}\nova_verify.ps1');
  if FileExists(psPath) then
    DeleteFile(psPath);
  if not SaveStringToFile(psPath, script + #13#10, True) then
  begin
    Result := -1;
    Exit;
  end;
  if Exec('powershell.exe', '-NoProfile -File "' + psPath + '"', '',
    SW_HIDE, ewWaitUntilTerminated, code) then
    Result := code
  else
    Result := -1;
end;

{ Quote a string for a single-quoted PowerShell literal ('' -> '''' ). }
function PsQuote(const s: String): String;
var
  i: Integer;
  tmp: String;
begin
  tmp := '';
  for i := 1 to Length(s) do
  begin
    tmp := tmp + s[i];
    if s[i] = '''' then
      tmp := tmp + '''';
  end;
  Result := '''' + tmp + '''';
end;

{ ---------- WebView2 ---------- }

function WebView2Present: Boolean;
begin
  Result := RegKeyExists(HKEY_LOCAL_MACHINE, WebView2RegKey) or
            RegKeyExists(HKEY_CURRENT_USER, WebView2RegKey);
end;

function WebView2Status: String;
begin
  if WebView2Present then
    Result := 'installed'
  else
    Result := 'not installed (CLI works; GUI programs need WebView2)';
end;

{ Verify Authenticode: valid signature AND a Microsoft publisher. }
function VerifyMsSigner(const file: String): Boolean;
var
  ps: String;
  code: Integer;
begin
  ps := 'try { $s = Get-AuthenticodeSignature -LiteralPath ' + PsQuote(file)
    + ' | where-Object { $_.Status -eq "Valid" -and $_.SignerCertificate.Subject -match "Microsoft" } | Out-Null; if ($?) { exit 0 } else { exit 1 } } catch { exit 2 }';
  code := RunPsText(ps);
  Result := (code = 0);
end;

function InstallWebView2: Boolean;
var
  exe: String;
  code: Integer;
begin
  Result := False;
  if WebView2Present then
  begin
    Result := True;
    Exit;
  end;
  exe := ExpandConstant('{tmp}\WebView2Setup.exe');
  if not Exec('curl.exe', '-L -o "' + exe + '" "https://go.microsoft.com/fwlink/?linkid=2124701"', '',
    SW_HIDE, ewWaitUntilTerminated, code) then
    Exit;
  if code <> 0 then
    Exit;
  { Never execute an unverified downloaded installer. }
  if not VerifyMsSigner(exe) then
    Exit;
  if not Exec(exe, '/silent /install', '', SW_HIDE, ewWaitUntilTerminated, code) then
    Exit;
  Result := (code = 0) and WebView2Present;
end;

{ ---------- PATH (native registry, no PowerShell) ---------- }

function NormalizeDir(const d: String): String;
begin
  Result := Trim(d);
  while (Length(Result) > 0) and (Result[Length(Result)] = '\') do
    Delete(Result, Length(Result), 1);
  if Result = '' then
    Result := '\';
end;

function EntryEquals(const a, b: String): Boolean;
begin
  Result := UpperCase(NormalizeDir(a)) = UpperCase(NormalizeDir(b));
end;

function PathContains(path, dir: String): Boolean;
var
  parts: TStringList;
  i: Integer;
begin
  Result := False;
  parts := TStringList.Create;
  try
    parts.Delimiter := ';';
    parts.StrictDelimiter := True;
    parts.DelimitedText := path;
    for i := 0 to parts.Count - 1 do
      if (Trim(parts[i]) <> '') and EntryEquals(Trim(parts[i]), dir) then
      begin
        Result := True;
        Exit;
      end;
  finally
    parts.Free;
  end;
end;

function ReadPath: String;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Result) then
    Result := '';
end;

procedure WritePath(const path: String);
begin
  RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', path);
end;

{ Returns 'added', 'already present (Nova)', 'already present (pre-existing)',
  or 'failed'. Only returns 'added' when this call actually appended the entry. }
function AddToPathStatus: String;
var
  path, dir, newPath, managed, oldDir: String;
  parts: TStringList;
  i: Integer;
begin
  Result := 'failed';
  dir := ExpandConstant('{app}');
  path := ReadPath;
  parts := TStringList.Create;
  try
    parts.Delimiter := ';';
    parts.StrictDelimiter := True;
    parts.DelimitedText := path;
    for i := parts.Count - 1 downto 0 do
      if Trim(parts[i]) = '' then
        parts.Delete(i);

    if RegQueryStringValue(HKEY_CURRENT_USER, PathMarkerKey, PathMarkerValue, managed) then
    begin
      { nothing }
    end
    else
      managed := '';

    if PathContains(path, dir) then
    begin
      if (managed <> '') and EntryEquals(managed, dir) then
        Result := 'already present (Nova)'
      else
        Result := 'already present (pre-existing)';
      Exit;
    end;

    { Upgrade from a previous Nova location: the old managed dir is ours, so
      remove it before adding the new one (only if it is still present). }
    if (managed <> '') and not EntryEquals(managed, dir) then
    begin
      for i := parts.Count - 1 downto 0 do
        if EntryEquals(parts[i], managed) then
          parts.Delete(i);
    end;

    parts.Add(dir);
    newPath := '';
    for i := 0 to parts.Count - 1 do
    begin
      if i > 0 then
        newPath := newPath + ';';
      newPath := newPath + parts[i];
    end;
    WritePath(newPath);
    RegWriteStringValue(HKEY_CURRENT_USER, PathMarkerKey, PathMarkerValue, dir);
    Result := 'added';
  finally
    parts.Free;
  end;
  BroadcastEnvChange;
end;

{ Returns 'removed', 'not managed', or 'failed'. Removes only the dir this
  Nova installation added (tracked by the marker). }
function RemoveFromPathStatus: String;
var
  path, dir, managed, newPath: String;
  parts: TStringList;
  i: Integer;
  removed: Boolean;
begin
  Result := 'not managed';
  dir := ExpandConstant('{app}');
  if not RegQueryStringValue(HKEY_CURRENT_USER, PathMarkerKey, PathMarkerValue, managed) then
    Exit;
  if not EntryEquals(managed, dir) then
    Exit;

  path := ReadPath;
  parts := TStringList.Create;
  removed := False;
  try
    parts.Delimiter := ';';
    parts.StrictDelimiter := True;
    parts.DelimitedText := path;
    for i := parts.Count - 1 downto 0 do
      if (Trim(parts[i]) <> '') and EntryEquals(parts[i], dir) then
      begin
        parts.Delete(i);
        removed := True;
      end;
    if removed then
    begin
      if parts.Count > 0 then
      begin
        newPath := '';
        for i := 0 to parts.Count - 1 do
        begin
          if i > 0 then
            newPath := newPath + ';';
          newPath := newPath + parts[i];
        end;
        WritePath(newPath);
      end
      else
        RegDeleteValue(HKEY_CURRENT_USER, 'Environment', 'Path');
      Result := 'removed';
      BroadcastEnvChange;
    end;
  finally
    parts.Free;
  end;
  RegDeleteKeyIfEmpty(HKEY_CURRENT_USER, PathMarkerKey);
end;

{ ---------- File association (native registry, no PowerShell) ---------- }

function ReadProgCommand(const prog: String; out command, icon: String): Boolean;
begin
  command := '';
  icon := '';
  if not RegKeyExists(HKEY_CURRENT_USER, 'Software\Classes\' + prog + '\shell\open\command') then
  begin
    Result := False;
    Exit;
  end;
  RegQueryStringValue(HKEY_CURRENT_USER, 'Software\Classes\' + prog + '\shell\open\command', '', command);
  if RegKeyExists(HKEY_CURRENT_USER, 'Software\Classes\' + prog + '\shell\open\command') then
    RegQueryStringValue(HKEY_CURRENT_USER, 'Software\Classes\' + prog + '\shell\open\command', 'Icon', icon);
  Result := True;
end;

function PointsToNova(const command: String): Boolean;
begin
  Result := Pos('NOVA.EXE', UpperCase(command)) > 0;
end;

{ Backup of the pre-Nova association. Written only once (BackupReady) so an
  upgrade never overwrites the original pre-Nova snapshot with Nova's own. }
function InstallAssoc: String;
var
  exe, oldDot, oldProg, oldCmd, oldIcon: String;
  hadDot, hadOldProg: Boolean;
  backupReady: String;
begin
  exe := ExpandConstant('{app}\nova.exe');
  hadDot := RegKeyExists(HKEY_CURRENT_USER, 'Software\Classes\.nova');
  if hadDot then
    RegQueryStringValue(HKEY_CURRENT_USER, 'Software\Classes\.nova', '', oldDot)
  else
    oldDot := '';

  oldProg := oldDot;
  hadOldProg := (oldProg <> '') and RegKeyExists(HKEY_CURRENT_USER, 'Software\Classes\' + oldProg);
  if hadOldProg then
    ReadProgCommand(oldProg, oldCmd, oldIcon)
  else
  begin
    oldCmd := '';
    oldIcon := '';
  end;

  RegQueryStringValue(HKEY_CURRENT_USER, BackupKey, 'BackupReady', backupReady);

  if (backupReady = '1') and ((UpperCase(oldDot) = UpperCase(ProgID)) or
      (hadOldProg and PointsToNova(oldCmd))) then
  begin
    { Reinstall/upgrade over Nova's own association: keep the original backup
      and just (re)register the current ProgID. }
  end
  else
  begin
    { Snapshot the pre-Nova state (only if not already snapshotted). }
    if backupReady <> '1' then
    begin
      RegWriteStringValue(HKEY_CURRENT_USER, BackupKey, 'BackupReady', '1');
      RegWriteStringValue(HKEY_CURRENT_USER, BackupKey, 'HadDotNova', BoolToStr(hadDot));
      RegWriteStringValue(HKEY_CURRENT_USER, BackupKey, 'OldDotNova', oldDot);
      RegWriteStringValue(HKEY_CURRENT_USER, BackupKey, 'HadOldProg', BoolToStr(hadOldProg));
      RegWriteStringValue(HKEY_CURRENT_USER, BackupKey, 'OldProg', oldProg);
      RegWriteStringValue(HKEY_CURRENT_USER, BackupKey, 'OldProgDefault', oldCmd);
      RegWriteStringValue(HKEY_CURRENT_USER, BackupKey, 'OldProgIcon', oldIcon);
    end;
  end;

  { Register the unique Nova ProgID and point .nova at it. }
  RegWriteStringValue(HKEY_CURRENT_USER, 'Software\Classes\' + ProgID, '', 'Nova source file');
  RegWriteStringValue(HKEY_CURRENT_USER, 'Software\Classes\' + ProgID + '\shell\open\command', '',
    '"' + exe + '" "%1"');
  RegWriteStringValue(HKEY_CURRENT_USER, 'Software\Classes\' + ProgID + '\shell\open\command', 'Icon',
    '"' + exe + '",0');
  RegWriteStringValue(HKEY_CURRENT_USER, 'Software\Classes\.nova', '', ProgID);

  if RegKeyExists(HKEY_CURRENT_USER, UserChoiceKey) then
    Result := 'registered (Windows has a UserChoice default; use Open With > Choose another app > Nova, or Settings > Default apps, to make Nova default)'
  else
    Result := 'registered (Windows may require Open With > Choose another app > Nova to make it the default)';
end;

function RemoveAssoc: String;
var
  oldDot, oldProg, backupReady: String;
  hadDot, hadOldProg: Boolean;
  restore: Boolean;
begin
  Result := 'not registered';
  if not RegKeyExists(HKEY_CURRENT_USER, BackupKey) then
  begin
    { No backup: only remove if .nova currently points at Nova's ProgID. }
    if RegKeyExists(HKEY_CURRENT_USER, 'Software\Classes\.nova') then
    begin
      RegQueryStringValue(HKEY_CURRENT_USER, 'Software\Classes\.nova', '', oldDot);
      if UpperCase(oldDot) = UpperCase(ProgID) then
      begin
        RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\.nova');
        RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\' + ProgID);
        Result := 'removed';
      end;
    end;
    Exit;
  end;

  RegQueryStringValue(HKEY_CURRENT_USER, BackupKey, 'BackupReady', backupReady);
  if backupReady <> '1' then
    Exit;

  RegQueryStringValue(HKEY_CURRENT_USER, BackupKey, 'HadDotNova', oldDot);
  hadDot := oldDot = '1';
  if hadDot then
  begin
    RegQueryStringValue(HKEY_CURRENT_USER, BackupKey, 'OldDotNova', oldDot);
    RegWriteStringValue(HKEY_CURRENT_USER, 'Software\Classes\.nova', '', oldDot);
  end
  else if RegKeyExists(HKEY_CURRENT_USER, 'Software\Classes\.nova') then
  begin
    RegQueryStringValue(HKEY_CURRENT_USER, 'Software\Classes\.nova', '', oldDot);
    if UpperCase(oldDot) = UpperCase(ProgID) then
      RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\.nova');
  end;

  { Remove only the ProgID we created. The previous ProgID (if any) is left
    untouched — it may belong to another application or be Nova's old entry. }
  RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\' + ProgID);
  RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, BackupKey);
  if hadDot then
    Result := 'removed (previous association restored)'
  else
    Result := 'removed';
end;

{ ---------- Shortcuts (known folders, COM; no PowerShell) ---------- }

function MakeShortcut(const link, target, workdir: String): Boolean;
var
  shell, linkObj: Variant;
begin
  Result := False;
  shell := CreateOleObject('WScript.Shell');
  if VarIsNull(shell) then
    Exit;
  try
    linkObj := shell.CreateShortcut(link);
    linkObj.TargetPath := target;
    linkObj.WorkingDirectory := workdir;
    linkObj.Description := 'Nova';
    linkObj.Save;
    Result := True;
  finally
    linkObj := Null;
    shell := Null;
  end;
end;

function CreateStartMenuShortcuts: Boolean;
var
  dir: String;
begin
  Result := False;
  dir := ExpandConstant('{userprograms}\Nova');
  if not DirExists(dir) then
    if not CreateDir(dir) then
      Exit;
  Result := MakeShortcut(dir + '\Nova.lnk', ExpandConstant('{app}\nova.exe'), ExpandConstant('{app}'))
    and MakeShortcut(dir + '\Uninstall Nova.lnk', ExpandConstant('{uninstallexe}'), '');
end;

function CreateDesktopShortcut: Boolean;
begin
  Result := MakeShortcut(ExpandConstant('{userdesktop}\Nova.lnk'),
    ExpandConstant('{app}\nova.exe'), ExpandConstant('{app}'));
end;

procedure RemoveShortcuts;
begin
  DeleteFile(ExpandConstant('{userdesktop}\Nova.lnk'));
  DeleteFile(ExpandConstant('{userprograms}\Nova\Nova.lnk'));
  DeleteFile(ExpandConstant('{userprograms}\Nova\Uninstall Nova.lnk'));
  { Leave the folder in place if it contains unrelated files; never delete
    anything other than Nova's own shortcuts. }
end;

{ ---------- Completion / summary ---------- }

function CompletionMessage: String;
begin
  Result := 'Nova ' + '{#MyAppVersion}' + ' has been installed.' + #13#10 + #13#10 +
    'Location: ' + ExpandConstant('{app}') + #13#10 +
    'Add to PATH: ' + PathStatus + #13#10 +
    '.nova association: ' + AssocStatus + #13#10 +
    'Start Menu shortcuts: ' + StartMenuStatus + #13#10 +
    'Desktop shortcut: ' + DesktopStatus + #13#10 +
    'WebView2: ' + WebView2Status() + #13#10 + #13#10 +
    'Next steps:' + #13#10 +
    '  - Close and reopen your terminal if you added Nova to PATH.' + #13#10 +
    '  - nova --version' + #13#10 +
    '  - nova hello.nova' + #13#10 + #13#10 +
    'Note: writing HKCU\Software\Classes registers the file type, but Windows 10/11' + #13#10 +
    'may still require Open With > Choose another app > Nova (or Settings > Default apps)' + #13#10 +
    'before .nova files open with Nova by default.';
end;

procedure UpdateSummary;
var
  pathOpt, assocOpt, smOpt, deskOpt, webOpt, launchOpt: String;
begin
  if not Assigned(SummaryMemo) then
    Exit;
  if ChkPath.Checked then pathOpt := 'add to PATH' else pathOpt := 'do not add to PATH';
  if ChkAssoc.Checked then assocOpt := 'associate' else assocOpt := 'do not associate';
  if ChkStartMenu.Checked then smOpt := 'create' else smOpt := 'do not create';
  if ChkDesktop.Checked then deskOpt := 'create' else deskOpt := 'do not create';
  if ChkWebview.Checked then webOpt := 'install if missing' else webOpt := 'skip (optional)';
  if ChkLaunch.Checked then launchOpt := 'yes' else launchOpt := 'no';
  SummaryMemo.Text :=
    'Installation directory: ' + ExpandConstant('{app}') + #13#10 + #13#10 +
    'PATH: ' + pathOpt + #13#10 +
    '.nova association: ' + assocOpt + #13#10 +
    'Start Menu shortcuts: ' + smOpt + #13#10 +
    'Desktop shortcut: ' + deskOpt + #13#10 +
    'WebView2: ' + webOpt + #13#10 +
    'Launch Nova after install: ' + launchOpt;
end;

procedure LaunchNova;
var
  code: Integer;
begin
  Exec(ExpandConstant('{app}\nova.exe'), '', ExpandConstant('{app}'), SW_SHOWNORMAL, ewNoWait, code);
end;

procedure ApplyOptions;
begin
  SetupDone := True;

  if ChkPath.Checked then
    PathStatus := AddToPathStatus()
  else
    PathStatus := 'skipped';

  if ChkAssoc.Checked then
    AssocStatus := InstallAssoc()
  else
    AssocStatus := 'skipped';

  if ChkStartMenu.Checked then
  begin
    if CreateStartMenuShortcuts then StartMenuStatus := 'created' else StartMenuStatus := 'failed';
  end
  else
    StartMenuStatus := 'skipped';

  if ChkDesktop.Checked then
  begin
    if CreateDesktopShortcut then DesktopStatus := 'created' else DesktopStatus := 'failed';
  end
  else
    DesktopStatus := 'skipped';

  if Assigned(DoneMemo) then
    DoneMemo.Text := CompletionMessage();

  { Honor "Launch Nova after installation" (the completion page also has a
    Launch Nova button). }
  if ChkLaunch.Checked then
    LaunchNova();
end;

procedure InitializeWizard();
begin
  OptsPage := CreateCustomPage(wpSelectDir, 'Options', 'Installation Options & Dependencies');

  ChkPath := TNewCheckBox.Create(OptsPage);
  ChkPath.Parent := OptsPage.Surface;
  ChkPath.Left := 16;
  ChkPath.Top := 12;
  ChkPath.Caption := 'Add Nova to my PATH (so "nova" works in any terminal)';
  ChkPath.Checked := True;

  ChkAssoc := TNewCheckBox.Create(OptsPage);
  ChkAssoc.Parent := OptsPage.Surface;
  ChkAssoc.Left := 16;
  ChkAssoc.Top := 56;
  ChkAssoc.Caption := 'Associate .nova files with Nova';
  ChkAssoc.Checked := True;

  ChkStartMenu := TNewCheckBox.Create(OptsPage);
  ChkStartMenu.Parent := OptsPage.Surface;
  ChkStartMenu.Left := 16;
  ChkStartMenu.Top := 100;
  ChkStartMenu.Caption := 'Create Start Menu shortcuts';
  ChkStartMenu.Checked := True;

  ChkDesktop := TNewCheckBox.Create(OptsPage);
  ChkDesktop.Parent := OptsPage.Surface;
  ChkDesktop.Left := 16;
  ChkDesktop.Top := 144;
  ChkDesktop.Caption := 'Create a desktop shortcut';
  ChkDesktop.Checked := False;

  ChkWebview := TNewCheckBox.Create(OptsPage);
  ChkWebview.Parent := OptsPage.Surface;
  ChkWebview.Left := 16;
  ChkWebview.Top := 188;
  ChkWebview.Caption := 'Install Microsoft WebView2 Runtime (required for Nova GUI programs; large download ~280 MB)';
  ChkWebview.Checked := False;

  ChkLaunch := TNewCheckBox.Create(OptsPage);
  ChkLaunch.Parent := OptsPage.Surface;
  ChkLaunch.Left := 16;
  ChkLaunch.Top := 232;
  ChkLaunch.Caption := 'Launch Nova after installation';
  ChkLaunch.Checked := False;

  SummaryMemo := TMemo.Create(OptsPage);
  SummaryMemo.Parent := OptsPage.Surface;
  SummaryMemo.ReadOnly := True;
  SummaryMemo.ScrollBars := ssBoth;
  SummaryMemo.WordWrap := True;
  SummaryMemo.Left := 16;
  SummaryMemo.Top := 280;
  SummaryMemo.Width := 470;
  SummaryMemo.Height := 120;
  { The app install-dir constant is not valid during InitializeWizard; fill the summary in ssPrepare. }
  SummaryMemo.Text := 'Options will be summarized on the next page.';

  DonePage := CreateCustomPage(wpInfoAfter, 'Done', 'Installation Complete');
  DoneMemo := TMemo.Create(DonePage);
  DoneMemo.Parent := DonePage.Surface;
  DoneMemo.ReadOnly := True;
  DoneMemo.ScrollBars := ssBoth;
  DoneMemo.WordWrap := True;
  DoneMemo.Align := alClient;
  DoneMemo.Text := 'Installation complete.';
end;

procedure InstallFinalize();
begin
  { Safety net: if the post-install hook somehow did not run, apply options.
    The completion page itself shows the real results; never show a fake
    success message here. }
  if not SetupDone then
    ApplyOptions();
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPreInstall) and ChkWebview.Checked and not WebView2Present then
  begin
    WizardForm.StatusLabel.Caption := 'Installing Microsoft WebView2 Runtime (this can take a while)...';
    if not InstallWebView2() then
      ShowInfo('Could not install or verify WebView2 automatically.' + #13#10 + #13#10 +
        'Nova CLI, compiler, and VM work without it. GUI/UI programs require the WebView2 Runtime;' + #13#10 +
        'install it later from Microsoft''s official site or rerun this installer.');
  end
  else if CurStep = ssInstall then
    UpdateSummary()
  else if CurStep = ssPostInstall then
    ApplyOptions();
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
  begin
    RemoveFromPathStatus;
    RemoveAssoc;
    RemoveShortcuts;
  end;
end;

begin
end.