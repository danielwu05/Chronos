; Chronos Windows Installer (Inno Setup 6) — Fase W4a
; Target: Windows 10 1809 (build 17763)+ and Windows 11 (x64)
;
; Build from repo root:
;   iscc /DMyAppVersion=1.3.0 windows\installer\chronos.iss

#ifndef MyAppName
  #define MyAppName "Chronos"
#endif
#ifndef MyAppVersion
  #define MyAppVersion "1.3.0"
#endif
#ifndef MyAppPublisher
  #define MyAppPublisher "Chronos"
#endif
#ifndef MyAppURL
  #define MyAppURL "https://github.com/danielwu05/Chronos"
#endif
#ifndef MyAppExeName
  #define MyAppExeName "chronos_app.exe"
#endif
#ifndef MyGuardExeName
  #define MyGuardExeName "chronos_guard_win.exe"
#endif
#ifndef MyGuardServiceName
  #define MyGuardServiceName "chronos-guard"
#endif
#ifndef MyAppAumid
  #define MyAppAumid "Chronos.Focus.App"
#endif
#ifndef MyReleaseDir
  #define MyReleaseDir "..\..\build\windows\x64\runner\Release"
#endif
#ifndef MyOutputDir
  #define MyOutputDir "..\..\dist"
#endif

[Setup]
AppId={{8D6E4A29-5C1F-4B9E-A3D8-7E2F901C4B5A}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}
AppUpdatesURL={#MyAppURL}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
MinVersion=10.0.17763
OutputDir={#MyOutputDir}
OutputBaseFilename=Chronos-Setup-{#MyAppVersion}
SetupIconFile=..\runner\resources\app_icon.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
UninstallDisplayName={#MyAppName}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=force

[Languages]
Name: "brazilianportuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Dirs]
; Service data directory (%ProgramData%\Chronos)
Name: "{commonappdata}\Chronos"; Permissions: admins-full system-full users-readexec

[Files]
; Flutter Windows release bundle -> %ProgramFiles%\Chronos
Source: "{#MyReleaseDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
; Mozilla-signed Firefox extension staged into %ProgramData%\Chronos
#ifdef RequireSignedXpi
  Source: "..\..\chronos_extension_firefox\signed.xpi"; DestDir: "{commonappdata}\Chronos"; DestName: "chronos-signed.xpi"; Flags: ignoreversion
#else
  Source: "..\..\chronos_extension_firefox\signed.xpi"; DestDir: "{commonappdata}\Chronos"; DestName: "chronos-signed.xpi"; Flags: ignoreversion skipifsourcedoesntexist
#endif

[Icons]
; Start Menu shortcut with AUMID required by WinRT ToastNotificationManager on Windows 10 1809+ / 11
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; WorkingDir: "{app}"; IconFilename: "{app}\{#MyAppExeName}"; AppUserModelID: "{#MyAppAumid}"

[Registry]
; Register AUMID for unpackaged Win32 WinRT ToastNotificationManager
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\{#MyAppAumid}"; ValueType: string; ValueName: "DisplayName"; ValueData: "{#MyAppName}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\{#MyAppAumid}"; ValueType: expandsz; ValueName: "IconUri"; ValueData: "{app}\{#MyAppExeName}"; Flags: uninsdeletekey
Root: HKLM; Subkey: "Software\Classes\AppUserModelId\{#MyAppAumid}"; ValueType: string; ValueName: "DisplayName"; ValueData: "{#MyAppName}"; Flags: uninsdeletekey
Root: HKLM; Subkey: "Software\Classes\AppUserModelId\{#MyAppAumid}"; ValueType: expandsz; ValueName: "IconUri"; ValueData: "{app}\{#MyAppExeName}"; Flags: uninsdeletekey

; App autostart in HKCU\Software\Microsoft\Windows\CurrentVersion\Run
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Chronos"; ValueData: """{app}\{#MyAppExeName}"" --background"; Flags: uninsdeletevalue

; SafeBoot service allowlist so chronos-guard starts in Windows Safe Mode (Minimal & Network)
Root: HKLM; Subkey: "SYSTEM\CurrentControlSet\Control\SafeBoot\Minimal\{#MyGuardServiceName}"; ValueType: string; ValueName: ""; ValueData: "Service"; Flags: uninsdeletekey
Root: HKLM; Subkey: "SYSTEM\CurrentControlSet\Control\SafeBoot\Network\{#MyGuardServiceName}"; ValueType: string; ValueName: ""; ValueData: "Service"; Flags: uninsdeletekey

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{commonappdata}\Chronos\guard.conf"
Type: files; Name: "{commonappdata}\Chronos\cloud_account.json"
Type: files; Name: "{commonappdata}\Chronos\cloud_account.json.tmp"
Type: files; Name: "{commonappdata}\Chronos\chronos-*.xpi"

[Code]
var
  GuardServiceStoppedForInstall: Boolean;
  InstallPostInstallReached: Boolean;

function IsValidSidString(const Candidate: String): Boolean;
var
  S: String;
  I: Integer;
  Ch: Char;
begin
  S := Trim(Candidate);
  Result := False;
  if (Length(S) < 6) or (Pos('S-1-', S) <> 1) then
    Exit;
  for I := 5 to Length(S) do
  begin
    Ch := S[I];
    if not (((Ch >= '0') and (Ch <= '9')) or (Ch = '-')) then
      Exit;
  end;
  Result := True;
end;

function ExtractSidFromOutput(const Raw: String): String;
var
  StartPos, I: Integer;
  Sub, Token: String;
  Ch: Char;
begin
  Result := '';
  StartPos := Pos('S-1-', Raw);
  if StartPos <= 0 then
    Exit;
  Sub := Copy(Raw, StartPos, Length(Raw) - StartPos + 1);
  Token := 'S-1-';
  for I := 5 to Length(Sub) do
  begin
    Ch := Sub[I];
    if ((Ch >= '0') and (Ch <= '9')) or (Ch = '-') then
      Token := Token + Ch
    else
      Break;
  end;
  if IsValidSidString(Token) then
    Result := Token;
end;

function QueryInstallingUserSid(): String;
var
  SidTempFile: String;
  ResultCode: Integer;
  RawAnsi: AnsiString;
begin
  Result := '';
  SidTempFile := ExpandConstant('{tmp}\chronos_user_sid.txt');
  DeleteFile(SidTempFile);

  if Exec(
    ExpandConstant('{cmd}'),
    '/S /C "whoami.exe /user /fo csv /nh > "' + SidTempFile + '" 2>nul"',
    '',
    SW_HIDE,
    ewWaitUntilTerminated,
    ResultCode
  ) then
  begin
    if LoadStringFromFile(SidTempFile, RawAnsi) then
      Result := ExtractSidFromOutput(String(RawAnsi));
  end;
  DeleteFile(SidTempFile);
end;

procedure StopGuardServiceAndWait();
var
  ResultCode, QueryCode, Attempt: Integer;
begin
  if Exec('sc.exe', 'stop {#MyGuardServiceName}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode) and (ResultCode = 0) then
  begin
    GuardServiceStoppedForInstall := True;
    for Attempt := 1 to 15 do
    begin
      if Exec(
        ExpandConstant('{cmd}'),
        '/S /C "sc.exe query {#MyGuardServiceName} | findstr /I /C:"STOPPED" >nul"',
        '',
        SW_HIDE,
        ewWaitUntilTerminated,
        QueryCode
      ) and (QueryCode = 0) then
        Break;
      Sleep(250);
    end;
  end;
end;

function IsProcessRunning(const ExeName: String): Boolean;
var
  QueryCode: Integer;
begin
  Result := Exec(
    ExpandConstant('{cmd}'),
    '/S /C "tasklist.exe /FI "IMAGENAME eq ' + ExeName + '" /NH | findstr /I /C:"' + ExeName + '" >nul"',
    '',
    SW_HIDE,
    ewWaitUntilTerminated,
    QueryCode
  ) and (QueryCode = 0);
end;

procedure WriteGuardConfAndRegisterService();
var
  GuardExe, StoreDir, ConfPath, DbPath, UserSid, ConfContent, BinPathArg: String;
  ResultCode: Integer;
begin
  GuardExe := ExpandConstant('{app}\{#MyGuardExeName}');
  StoreDir := ExpandConstant('{commonappdata}\Chronos');
  ConfPath := StoreDir + '\guard.conf';
  DbPath := ExpandConstant('{userdocs}\chronos.db');
  ForceDirectories(StoreDir);

  UserSid := QueryInstallingUserSid();

  { Delegate to chronos_guard_win.exe write-conf (prefers interactive desktop shell SID, falls back to --fallback-sid). }
  if FileExists(GuardExe) then
  begin
    if UserSid <> '' then
      Exec(
        GuardExe,
        'write-conf --fallback-sid "' + UserSid + '" --db-path "' + DbPath + '" --store-dir "' + StoreDir + '"',
        ExpandConstant('{app}'),
        SW_HIDE,
        ewWaitUntilTerminated,
        ResultCode
      )
    else
      Exec(
        GuardExe,
        'write-conf --db-path "' + DbPath + '" --store-dir "' + StoreDir + '"',
        ExpandConstant('{app}'),
        SW_HIDE,
        ewWaitUntilTerminated,
        ResultCode
      );
  end;

  { Fallback: write %ProgramData%\Chronos\guard.conf directly if write-conf did not create it. }
  if (not FileExists(ConfPath)) and (UserSid <> '') and (UserSid <> 'S-1-5-18') then
  begin
    ConfContent :=
      '# Chronos Guard Service Configuration' + #13#10 +
      'OWNER_SID="' + UserSid + '"' + #13#10 +
      'DB_PATH="' + DbPath + '"' + #13#10;
    SaveStringToFile(ConfPath, AnsiString(ConfContent), False);
  end;

  { Register and start the chronos-guard Windows Service (LocalSystem, automatic startup). }
  StopGuardServiceAndWait();

  BinPathArg := '\"' + GuardExe + '\" --service';
  Exec(
    'sc.exe',
    'create {#MyGuardServiceName} binPath= "' + BinPathArg + '" start= auto obj= LocalSystem DisplayName= "Chronos Guard"',
    '',
    SW_HIDE,
    ewWaitUntilTerminated,
    ResultCode
  );
  Exec(
    'sc.exe',
    'config {#MyGuardServiceName} binPath= "' + BinPathArg + '" start= auto obj= LocalSystem DisplayName= "Chronos Guard"',
    '',
    SW_HIDE,
    ewWaitUntilTerminated,
    ResultCode
  );
  Exec(
    'sc.exe',
    'description {#MyGuardServiceName} "Chronos Focus protection and system guard service"',
    '',
    SW_HIDE,
    ewWaitUntilTerminated,
    ResultCode
  );
  Exec(
    'sc.exe',
    'failure {#MyGuardServiceName} reset= 86400 actions= restart/5000/restart/5000/restart/5000',
    '',
    SW_HIDE,
    ewWaitUntilTerminated,
    ResultCode
  );
  if FileExists(GuardExe) then
    Exec(GuardExe, 'apply_safeboot', ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, ResultCode);
  Exec('sc.exe', 'start {#MyGuardServiceName}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  if FileExists(GuardExe) then
    Exec(GuardExe, 'apply_store_extensions', ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode, Attempt: Integer;
  AppStillRunning: Boolean;
begin
  Result := '';
  InstallPostInstallReached := False;
  GuardServiceStoppedForInstall := False;

  { Stop existing chronos-guard service before overwriting binaries on upgrade. }
  StopGuardServiceAndWait();

  { Terminate chronos_app.exe after stopping the guard so binaries can be replaced. }
  if IsProcessRunning('{#MyAppExeName}') then
  begin
    Exec('taskkill.exe', '/F /T /IM {#MyAppExeName}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    AppStillRunning := True;
    for Attempt := 1 to 20 do
    begin
      if not IsProcessRunning('{#MyAppExeName}') then
      begin
        AppStillRunning := False;
        Break;
      end;
      Sleep(250);
    end;

    if AppStillRunning then
    begin
      Result :=
        'Não foi possível encerrar o aplicativo {#MyAppName} ({#MyAppExeName}) em até 5 segundos.' + #13#10 +
        'Feche o aplicativo manualmente e tente executar a atualização novamente.';
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    InstallPostInstallReached := True;
    WriteGuardConfAndRegisterService();
  end;
end;

procedure DeinitializeSetup();
var
  ResultCode: Integer;
begin
  if GuardServiceStoppedForInstall and (not InstallPostInstallReached) then
  begin
    Exec('sc.exe', 'start {#MyGuardServiceName}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  end;
end;

function IsAntiCheatActiveInStatusJson(const StatusJson: String): Boolean;
var
  Compact: String;
begin
  Compact := LowerCase(StatusJson);
  StringChangeEx(Compact, ' ', '', True);
  StringChangeEx(Compact, #9, '', True);
  StringChangeEx(Compact, #13, '', True);
  StringChangeEx(Compact, #10, '', True);
  Result := (Pos('"anti_cheat_active":true', Compact) > 0) or
            (Pos('"anti_cheat_status":"active"', Compact) > 0);
end;

function IsUninstallExplicitlyInactive(const StatusJson: String): Boolean;
var
  Compact: String;
begin
  Compact := LowerCase(StatusJson);
  StringChangeEx(Compact, ' ', '', True);
  StringChangeEx(Compact, #9, '', True);
  StringChangeEx(Compact, #13, '', True);
  StringChangeEx(Compact, #10, '', True);
  Result := (Pos('"anti_cheat_status":"inactive"', Compact) > 0) or
            ((Pos('"anti_cheat_active":false', Compact) > 0) and (Pos('"uninstall_allowed":true', Compact) > 0));
end;

function InitializeUninstall(): Boolean;
var
  GuardExe, ConfPath, StatusFile, StatusOutput: String;
  ResultCode: Integer;
  RawAnsi: AnsiString;
  ExecOk: Boolean;
begin
  Result := False;
  GuardExe := ExpandConstant('{app}\{#MyGuardExeName}');
  ConfPath := ExpandConstant('{commonappdata}\Chronos\guard.conf');

  { If guard executable is missing but guard.conf is present, refuse uninstallation (prevent tamper/bypass). }
  if not FileExists(GuardExe) then
  begin
    if FileExists(ConfPath) then
    begin
      SuppressibleMsgBox(
        'O serviço de proteção (' + ExpandConstant('{#MyGuardExeName}') + ') não foi encontrado, mas o arquivo de configuração de proteção está presente.' + #13#10 +
        'Por segurança contra burla, a desinstalação não pode prosseguir.' + #13#10 +
        'Reinstale ou repare o Chronos antes de tentar desinstalar.',
        mbCriticalError,
        MB_OK,
        IDOK
      );
      Exit;
    end;
    { If guard.conf is also missing, Chronos was never configured or already cleaned up }
    Result := True;
    Exit;
  end;

  StatusFile := ExpandConstant('{tmp}\chronos_guard_status.json');
  DeleteFile(StatusFile);

  { Query Anti-Burla status directly without depending on the service running. }
  ExecOk := Exec(
    ExpandConstant('{cmd}'),
    '/S /C ""' + GuardExe + '" status --check-uninstall > "' + StatusFile + '" 2>&1"',
    ExpandConstant('{app}'),
    SW_HIDE,
    ewWaitUntilTerminated,
    ResultCode
  );

  if not ExecOk then
  begin
    SuppressibleMsgBox(
      'Não foi possível executar a verificação do Anti-Burla (' + ExpandConstant('{#MyGuardExeName}') + ').' + #13#10 +
      'A desinstalação foi cancelada por segurança. Verifique as permissões de administrador.',
      mbCriticalError,
      MB_OK,
      IDOK
    );
    Exit;
  end;

  StatusOutput := '';
  if LoadStringFromFile(StatusFile, RawAnsi) then
    StatusOutput := Trim(String(RawAnsi));
  DeleteFile(StatusFile);

  if StatusOutput = '' then
  begin
    SuppressibleMsgBox(
      'A verificação do Anti-Burla não retornou resposta (saída vazia).' + #13#10 +
      'A desinstalação foi cancelada por segurança. Repare a instalação do Chronos antes de tentar novamente.',
      mbCriticalError,
      MB_OK,
      IDOK
    );
    Exit;
  end;

  if (ResultCode = 10) or IsAntiCheatActiveInStatusJson(StatusOutput) then
  begin
    SuppressibleMsgBox(
      'O Anti-Burla do Chronos está ativo. Conclua o desafio ou aguarde o término do bloqueio antes de desinstalar.',
      mbCriticalError,
      MB_OK,
      IDOK
    );
    Exit;
  end;

  if ResultCode <> 0 then
  begin
    SuppressibleMsgBox(
      'Não foi possível verificar com segurança o estado do Anti-Burla (código de erro: ' + IntToStr(ResultCode) + ').' + #13#10 +
      'A desinstalação foi recusada por segurança.' + #13#10 +
      'Detalhes: ' + StatusOutput + #13#10 +
      'Inicie o serviço Chronos Guard ou repare a instalação antes de desinstalar.',
      mbCriticalError,
      MB_OK,
      IDOK
    );
    Exit;
  end;

  { Release SÓ com resposta explícita de "inativo". Qualquer outro caso -> recusar. }
  if not IsUninstallExplicitlyInactive(StatusOutput) then
  begin
    SuppressibleMsgBox(
      'O desinstalador não obteve confirmação explícita de que o Anti-Burla está inativo.' + #13#10 +
      'A desinstalação foi recusada por segurança.' + #13#10 +
      'Repare a instalação do Chronos ou aguarde a sincronização antes de desinstalar.',
      mbCriticalError,
      MB_OK,
      IDOK
    );
    Exit;
  end;

  Result := True;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  GuardExe: String;
  ResultCode: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    GuardExe := ExpandConstant('{app}\{#MyGuardExeName}');
    if FileExists(GuardExe) then
    begin
      { Remove managed hosts block, Firefox enterprise policies, Chrome/Edge store policies, and reconcile contract state before removing service. }
      Exec(GuardExe, 'contract_tick', ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, ResultCode);
      Exec(GuardExe, 'apply_hosts', ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, ResultCode);
      Exec(GuardExe, 'apply_firefox_policy --remove', ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, ResultCode);
      Exec(GuardExe, 'apply_store_extensions --remove', ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, ResultCode);
      Exec(GuardExe, 'apply_safeboot --remove', ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, ResultCode);
    end;
    StopGuardServiceAndWait();
    Exec('sc.exe', 'delete {#MyGuardServiceName}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Exec('taskkill.exe', '/F /IM {#MyGuardExeName}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
    Exec('taskkill.exe', '/F /IM {#MyAppExeName}', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  end;
end;
