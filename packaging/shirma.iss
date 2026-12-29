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

[Files]
Source: "{#Stage}\shirma.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\llama\*"; DestDir: "{app}\llama"; Flags: ignoreversion
Source: "{#Stage}\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion recursesubdirs
#ifdef Model
Source: "{#Model}"; DestDir: "{localappdata}\app.shirma.desktop\models"; Flags: ignoreversion nocompression
#endif

[Icons]
Name: "{userdesktop}\{cm:App}"; Filename: "{app}\shirma.exe"
Name: "{userprograms}\{cm:App}"; Filename: "{app}\shirma.exe"

[Run]
Filename: "{app}\shirma.exe"; Description: "{cm:Open}"; Flags: nowait postinstall skipifsilent
; The update button installs silently and opens the program again.
Filename: "{app}\shirma.exe"; Flags: nowait; Check: Relaunch

[InstallDelete]
Type: filesandordirs; Name: "{app}\llama"

[Code]
function Relaunch: Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:RELAUNCH|0}') = '1');
end;

{ The program starts the update and exits: give it time to do so. }
function InitializeSetup: Boolean;
var
  I: Integer;
begin
  for I := 1 to 100 do
    if CheckForMutexes('app.shirma.desktop-sim') then Sleep(200) else Break;
  Result := True;
end;
