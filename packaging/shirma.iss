; Установщик: программа, модель и всё нужное для работы без интернета. Права администратора не нужны.
; Собирается packaging/build-installer.sh.
#ifndef Version
  #define Version "0.1.0"
#endif
#ifndef Stage
  #error Stage: папка с файлами программы
#endif

[Setup]
AppId={{7E1B2C64-52C8-4B1E-9A53-5C1B0F6D8A31}
AppName=Ширма
AppVersion={#Version}
AppVerName=Ширма {#Version}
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
UninstallDisplayName=Ширма
WizardStyle=modern
Compression=lzma2/fast
SolidCompression=no
CloseApplications=yes
RestartApplications=no
AppMutex=app.shirma.desktop-sim
OutputBaseFilename={#OutputName}

[Languages]
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[Messages]
ru.WelcomeLabel1=Установка программы «Ширма»
ru.WelcomeLabel2=Нажмите «Далее», и программа установится сама. Это займёт несколько минут.%n%nИнтернет не нужен.
ru.FinishedHeadingLabel=Готово
ru.FinishedLabelNoIcons=«Ширма» установлена. Её значок теперь на рабочем столе.
ru.FinishedLabel=«Ширма» установлена. Её значок теперь на рабочем столе.

[Files]
Source: "{#Stage}\shirma.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\WebView2Loader.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Stage}\llama\*"; DestDir: "{app}\llama"; Flags: ignoreversion
Source: "{#Stage}\licenses\*"; DestDir: "{app}\licenses"; Flags: ignoreversion recursesubdirs
#ifdef Model
Source: "{#Model}"; DestDir: "{localappdata}\app.shirma.desktop\models"; Flags: ignoreversion nocompression
#endif

[Icons]
Name: "{userdesktop}\Ширма"; Filename: "{app}\shirma.exe"
Name: "{userprograms}\Ширма"; Filename: "{app}\shirma.exe"

[Run]
Filename: "{app}\shirma.exe"; Description: "Открыть «Ширму»"; Flags: nowait postinstall skipifsilent
; Кнопка «Обновить» ставит молча и открывает программу снова.
Filename: "{app}\shirma.exe"; Flags: nowait; Check: Relaunch

[InstallDelete]
Type: filesandordirs; Name: "{app}\llama"

[Code]
function Relaunch: Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:RELAUNCH|0}') = '1');
end;

{ Программа запускает обновление и выходит: даём ей на это время. }
function InitializeSetup: Boolean;
var
  I: Integer;
begin
  for I := 1 to 100 do
    if CheckForMutexes('app.shirma.desktop-sim') then Sleep(200) else Break;
  Result := True;
end;
