; The installer: the program, the model and everything needed to work offline. No administrator rights.
; Built by packaging/build-installer.sh. User-facing texts are in ru.isl.
#ifndef Version
  #define Version "0.1.0"
#endif
#ifndef Stage
  #error Stage: the folder with program files
#endif

[Setup]
AppId={{7E1B2C64-52C8-4B1E-9A53-5C1B0F6D8A31}
AppName={cm:App}
AppVersion={#Version}
AppVerName={cm:App} {#Version}
VersionInfoVersion={#Version}
DefaultDirName={localappdata}\Programs\Shirma
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
DisableWelcomePage=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
SetupIconFile={#Stage}\icon.ico
UninstallDisplayIcon={app}\shirma.exe
UninstallDisplayName={cm:App}
WizardStyle=modern
Compression=lzma2/fast
SolidCompression=no
CloseApplications=yes
RestartApplications=no
AppMutex=app.shirma.desktop-sim
OutputBaseFilename={#OutputName}

[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl,ru.isl"

; The program itself goes last. If the copying is cut short, the earlier program is still there with its own
; version number, so it starts and the Update button offers the new version again.
[Files]
Source: "{#Stage}\llama\*"; DestDir: "{app}\llama"; Flags: ignoreversion; AfterInstall: Keep
Source: "{#Stage}\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion recursesubdirs
#ifdef Model
Source: "{#Model}"; DestDir: "{localappdata}\app.shirma.desktop\models"; Flags: ignoreversion nocompression
#endif
Source: "{#Stage}\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\shirma.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userdesktop}\{cm:App}"; Filename: "{app}\shirma.exe"
; Windows shows notifications only from a program whose shortcut here has the name the program uses for them.
Name: "{userprograms}\{cm:App}"; Filename: "{app}\shirma.exe"; AppUserModelID: "app.shirma.desktop"

[Run]
Filename: "{app}\shirma.exe"; Description: "{cm:Open}"; Flags: nowait postinstall skipifsilent

; Only what can be made again. The person's documents in app.shirma.desktop\cases and their key stay: ru.isl says so.
[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\app.shirma.desktop\EBWebView"
Type: filesandordirs; Name: "{localappdata}\app.shirma.desktop\update"

[Code]
var
  Kept: TStringList;
  Relaunch, Installed: Boolean;

procedure Keep;
begin
  Kept.Add(Lowercase(ExtractFileName(CurrentFileName)));
end;

{ Files of earlier versions go only after all the new ones are in place. One that is in use stays: it does no harm. }
procedure RemoveStale;
var
  F: TFindRec;
  Folder: String;
begin
  Folder := ExpandConstant('{app}\llama\');
  if FindFirst(Folder + '*', F) then
  try
    repeat
      if (F.Attributes and FILE_ATTRIBUTE_DIRECTORY = 0) and (Kept.IndexOf(Lowercase(F.Name)) < 0) then
        DeleteFile(Folder + F.Name);
    until not FindNext(F);
  finally
    FindClose(F);
  end;
end;

procedure CurStepChanged(Step: TSetupStep);
begin
  if Step = ssPostInstall then
  begin
    RemoveStale;
    Installed := True;
  end;
end;

{ The program starts the update and exits: give it time to do so. }
function InitializeSetup: Boolean;
var
  I: Integer;
begin
  Kept := TStringList.Create;
  Relaunch := ExpandConstant('{param:RELAUNCH|0}') = '1';
  for I := 1 to 100 do
    if CheckForMutexes('app.shirma.desktop-sim') then Sleep(200) else Break;
  Result := True;
end;

{ The update button installs silently. Whatever came of it, the program opens again, and only from here: exactly once. }
procedure DeinitializeSetup;
var
  Code: Integer;
begin
  if not Relaunch then Exit;
  if not Installed then
    MsgBox(ExpandConstant('{cm:NotUpdated}'), mbError, MB_OK);
  Exec(ExpandConstant('{localappdata}\Programs\Shirma\shirma.exe'), '', '', SW_SHOWNORMAL, ewNoWait, Code);
end;
