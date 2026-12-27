#define MyAppName "Bullet"
#ifndef MyAppVersion
  #define MyAppVersion "0.0.0-manual"
#endif
#if Pos("-", MyAppVersion) > 0
  #define MyAppNumericVersion Copy(MyAppVersion, 1, Pos("-", MyAppVersion) - 1)
#else
  #define MyAppNumericVersion MyAppVersion
#endif
#define MyAppPublisher "Isllan Toso"
#define MyAppDescription "League of Legends skin changer, chroma selector, and custom mod manager for Windows"
#define MyAppCopyright "Copyright (c) 2026 Isllan Toso. MIT License."
#define MyAppURL "https://github.com/Isllanrx/Bullet"
#define MyPublisherURL "https://isllan.dev/"
#define MyAppExeName "bullet.exe"

[Setup]
AppId={{D387A5B1-8C56-4D2A-94B8-975DE11C6B45}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyPublisherURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
AppCopyright={#MyAppCopyright}
AppComments={#MyAppDescription}
VersionInfoVersion={#MyAppNumericVersion}
VersionInfoTextVersion={#MyAppVersion}
VersionInfoProductName={#MyAppName}
VersionInfoProductVersion={#MyAppNumericVersion}
VersionInfoProductTextVersion={#MyAppVersion}
VersionInfoCompany={#MyAppPublisher}
VersionInfoDescription={#MyAppName} Setup - {#MyAppDescription}
VersionInfoCopyright={#MyAppCopyright}
VersionInfoOriginalFileName=Bullet-Setup-{#MyAppVersion}-x64.exe
UninstallDisplayName={#MyAppName} {#MyAppVersion}
DefaultDirName={commonpf}\{#MyAppName}
UsePreviousAppDir=no
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
OutputDir=..\dist\installer
OutputBaseFilename=Bullet-Setup-{#MyAppVersion}-x64
SetupIconFile=..\assets\bullet.ico
LicenseFile=..\LICENSE
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
MinVersion=10.0
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
AppMutex=Local\Bullet_SingleInstance_bullet
CloseApplications=yes
RestartApplications=no
ShowLanguageDialog=yes
UsePreviousLanguage=no
SetupLogging=yes
UninstallDisplayIcon={app}\{#MyAppExeName}

[Languages]
Name: "brazilianportuguese"; MessagesFile: "compiler:Languages\BrazilianPortuguese.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"
Name: "italian"; MessagesFile: "compiler:Languages\Italian.isl"
Name: "polish"; MessagesFile: "compiler:Languages\Polish.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"
Name: "turkish"; MessagesFile: "compiler:Languages\Turkish.isl"
Name: "korean"; MessagesFile: "compiler:Languages\Korean.isl"
Name: "japanese"; MessagesFile: "compiler:Languages\Japanese.isl"
Name: "chinesesimplified"; MessagesFile: "Languages\ChineseSimplified.isl"
Name: "chinesetraditional"; MessagesFile: "Languages\ChineseTraditional.isl"
Name: "thai"; MessagesFile: "compiler:Languages\Thai.isl"
Name: "arabic"; MessagesFile: "compiler:Languages\Arabic.isl"
Name: "dutch"; MessagesFile: "compiler:Languages\Dutch.isl"
Name: "swedish"; MessagesFile: "compiler:Languages\Swedish.isl"
Name: "czech"; MessagesFile: "compiler:Languages\Czech.isl"
Name: "hungarian"; MessagesFile: "compiler:Languages\Hungarian.isl"
Name: "romanian"; MessagesFile: "Languages\Romanian.isl"
Name: "greek"; MessagesFile: "Languages\Greek.isl"
Name: "ukrainian"; MessagesFile: "compiler:Languages\Ukrainian.isl"
Name: "vietnamese"; MessagesFile: "Languages\Vietnamese.isl"
Name: "indonesian"; MessagesFile: "Languages\Indonesian.isl"
Name: "hindi"; MessagesFile: "Languages\Hindi.islu"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "autostart"; Description: "{cm:AutoStartProgram,{#MyAppName}}"; GroupDescription: "{cm:AutoStartProgramGroupDescription}"; Flags: unchecked

[InstallDelete]
Type: filesandordirs; Name: "{localappdata}\Programs\Bullet"
Type: filesandordirs; Name: "{app}\tools\*"
Type: filesandordirs; Name: "{localappdata}\Bullet\webview2"

[Dirs]
Name: "{app}\tools"

[Files]
Source: "..\dist\bullet.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\tools\bullet_launcher.exe"; DestDir: "{app}\tools"; Flags: ignoreversion
Source: "..\dist\tools\bullet_bridge.dll"; DestDir: "{app}\tools"; Flags: ignoreversion
Source: "..\assets\bullet.ico"; DestDir: "{app}\assets"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\THIRD-PARTY-NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\dist\party.json"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\assets\bullet.ico"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; IconFilename: "{app}\assets\bullet.ico"; Tasks: desktopicon

[Registry]
Root: HKLM; Subkey: "SOFTWARE\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers"; ValueType: none; ValueName: "{app}\{#MyAppExeName}"; Flags: deletevalue uninsdeletevalue
Root: HKCU; Subkey: "Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers"; ValueType: none; ValueName: "{app}\{#MyAppExeName}"; Flags: deletevalue uninsdeletevalue
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Bullet"; ValueData: """{app}\{#MyAppExeName}"""; Flags: uninsdeletevalue; Tasks: autostart
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "Bullet"; Flags: uninsdeletevalue

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent runascurrentuser
Filename: "{app}\{#MyAppExeName}"; Flags: nowait; Check: ShouldRelaunch

[UninstallDelete]
Type: filesandordirs; Name: "{localappdata}\Bullet\cache"
Type: filesandordirs; Name: "{localappdata}\Bullet\overlay_base"
Type: files; Name: "{localappdata}\Bullet\overlay_manifest.json"
Type: filesandordirs; Name: "{localappdata}\Bullet\webview2"
Type: filesandordirs; Name: "{localappdata}\Bullet\overlay"
Type: filesandordirs; Name: "{localappdata}\Bullet\mods"
Type: filesandordirs; Name: "{localappdata}\Bullet\tools"
Type: files; Name: "{app}\tools\bullet_launcher.exe"
Type: files; Name: "{app}\tools\bullet_bridge.dll"
Type: files; Name: "{app}\tools\bullet-br.exe"
Type: files; Name: "{app}\tools\bullet-br.dll"
Type: dirifempty; Name: "{app}\tools"
Type: dirifempty; Name: "{app}\assets"
Type: dirifempty; Name: "{app}"

[CustomMessages]
brazilianportuguese.DeleteUserContent=Remover também as skins e os mods personalizados salvos pelo Bullet?%n%n%1%n%nEscolha "Não" para mantê-los.
english.DeleteUserContent=Also remove the skins and custom mods saved by Bullet?%n%n%1%n%nChoose "No" to keep them.
spanish.DeleteUserContent=¿Quitar también los aspectos y los mods personalizados guardados por Bullet?%n%n%1%n%nElige "No" para conservarlos.
french.DeleteUserContent=Supprimer aussi les skins et les mods personnalisés enregistrés par Bullet ?%n%n%1%n%nChoisissez « Non » pour les conserver.
german.DeleteUserContent=Auch die von Bullet gespeicherten Skins und eigenen Mods entfernen?%n%n%1%n%nWählen Sie „Nein“, um sie zu behalten.
italian.DeleteUserContent=Rimuovere anche le skin e le mod personalizzate salvate da Bullet?%n%n%1%n%nScegli "No" per conservarle.
polish.DeleteUserContent=Usunąć także skórki i własne mody zapisane przez Bullet?%n%n%1%n%nWybierz „Nie”, aby je zachować.
russian.DeleteUserContent=Также удалить скины и пользовательские моды, сохранённые Bullet?%n%n%1%n%nВыберите «Нет», чтобы сохранить их.
turkish.DeleteUserContent=Bullet tarafından kaydedilen kostümler ve özel modlar da kaldırılsın mı?%n%n%1%n%nSaklamak için "Hayır" seçin.
korean.DeleteUserContent=Bullet이 저장한 스킨과 사용자 지정 모드도 삭제할까요?%n%n%1%n%n유지하려면 "아니요"를 선택하세요.
japanese.DeleteUserContent=Bullet が保存したスキンとカスタム MOD も削除しますか？%n%n%1%n%n残す場合は「いいえ」を選んでください。
chinesesimplified.DeleteUserContent=同时删除 Bullet 保存的皮肤和自定义模组吗？%n%n%1%n%n选择“否”可保留它们。
chinesetraditional.DeleteUserContent=同時刪除 Bullet 儲存的造型與自訂模組嗎？%n%n%1%n%n選擇「否」可保留它們。
thai.DeleteUserContent=ลบสกินและม็อดที่กำหนดเองที่ Bullet บันทึกไว้ด้วยหรือไม่?%n%n%1%n%nเลือก "ไม่" เพื่อเก็บไว้
arabic.DeleteUserContent=هل تريد أيضًا إزالة المظاهر والتعديلات المخصصة التي حفظها Bullet؟%n%n%1%n%nاختر "لا" للاحتفاظ بها.
dutch.DeleteUserContent=Ook de skins en aangepaste mods verwijderen die Bullet heeft opgeslagen?%n%n%1%n%nKies "Nee" om ze te bewaren.
swedish.DeleteUserContent=Ta även bort skins och egna moddar som Bullet har sparat?%n%n%1%n%nVälj "Nej" för att behålla dem.
czech.DeleteUserContent=Odstranit také skiny a vlastní mody uložené aplikací Bullet?%n%n%1%n%nZvolte „Ne“, chcete-li je ponechat.
hungarian.DeleteUserContent=Az Bullet által mentett skineket és egyéni modokat is eltávolítja?%n%n%1%n%nA megtartáshoz válassza a „Nem” lehetőséget.
romanian.DeleteUserContent=Eliminați și skin-urile și modurile personalizate salvate de Bullet?%n%n%1%n%nAlegeți „Nu” pentru a le păstra.
greek.DeleteUserContent=Να αφαιρεθούν και τα skins και τα προσαρμοσμένα mods που αποθήκευσε το Bullet;%n%n%1%n%nΕπιλέξτε «Όχι» για να τα κρατήσετε.
ukrainian.DeleteUserContent=Також видалити скіни та власні моди, збережені Bullet?%n%n%1%n%nОберіть «Ні», щоб зберегти їх.
vietnamese.DeleteUserContent=Xóa luôn các trang phục và mod tùy chỉnh mà Bullet đã lưu?%n%n%1%n%nChọn "Không" để giữ lại.
indonesian.DeleteUserContent=Hapus juga skin dan mod kustom yang disimpan oleh Bullet?%n%n%1%n%nPilih "Tidak" untuk menyimpannya.
hindi.DeleteUserContent=Bullet द्वारा सहेजी गई स्किन और कस्टम मॉड भी हटाएँ?%n%n%1%n%nउन्हें रखने के लिए "नहीं" चुनें।
brazilianportuguese.AppLanguageCode=PT
english.AppLanguageCode=EN
spanish.AppLanguageCode=ES
french.AppLanguageCode=FR
german.AppLanguageCode=DE
italian.AppLanguageCode=IT
polish.AppLanguageCode=PL
russian.AppLanguageCode=RU
turkish.AppLanguageCode=TR
korean.AppLanguageCode=KO
japanese.AppLanguageCode=JA
chinesesimplified.AppLanguageCode=ZH
chinesetraditional.AppLanguageCode=TW
thai.AppLanguageCode=TH
arabic.AppLanguageCode=AR
dutch.AppLanguageCode=NL
swedish.AppLanguageCode=SV
czech.AppLanguageCode=CS
hungarian.AppLanguageCode=HU
romanian.AppLanguageCode=RO
greek.AppLanguageCode=EL
ukrainian.AppLanguageCode=UK
vietnamese.AppLanguageCode=VI
indonesian.AppLanguageCode=ID
hindi.AppLanguageCode=HI

#include "uninstall.iss"

[Code]
var
  SetupInitialized, InstallSucceeded: Boolean;

function YesNo(Value: Boolean): String;
begin
  if Value then
    Result := 'yes'
  else
    Result := 'no';
end;

function ShouldRelaunch: Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:relaunch|0}') = '1');
  Log('Bullet: relaunch after install=' + YesNo(Result));
end;

function InitializeSetup: Boolean;
var
  Previous: String;
begin
  if not RegQueryStringValue(HKLM64, 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{D387A5B1-8C56-4D2A-94B8-975DE11C6B45}_is1', 'DisplayVersion', Previous) then
    Previous := 'none';
  Log(Format('Bullet: setup %s starting; previous version=%s silent=%s language=%s relaunch param=%s', ['{#MyAppVersion}', Previous, YesNo(WizardSilent), ActiveLanguage, ExpandConstant('{param:relaunch|0}')]));
  SetupInitialized := True;
  Result := True;
end;

function PreviousAppDir: String;
begin
  Result := ExpandConstant('{param:dir|}');
  if Result = '' then
    if not RegQueryStringValue(HKLM64, 'SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{D387A5B1-8C56-4D2A-94B8-975DE11C6B45}_is1', 'Inno Setup: App Path', Result) then
      Result := '';
end;

procedure RelaunchAfterFailedUpdate;
var
  AppDir, AppExe: String;
  ResultCode: Integer;
begin
  if not SetupInitialized or InstallSucceeded or not WizardSilent or (ExpandConstant('{param:relaunch|0}') <> '1') then
    Exit;
  AppDir := PreviousAppDir;
  AppExe := AppDir + '\{#MyAppExeName}';
  if (AppDir = '') or not FileExists(AppExe) then
    Log('Bullet: update not installed; Bullet not reopened because no installed copy was found in ' + AppDir)
  else if Exec(AppExe, '', AppDir, SW_SHOWNORMAL, ewNoWait, ResultCode) then
    Log('Bullet: update not installed; the previous Bullet was reopened from ' + AppExe)
  else
    Log('Bullet: update not installed; Bullet could not be reopened: ' + SysErrorMessage(ResultCode));
end;

procedure DeinitializeSetup;
begin
  RelaunchAfterFailedUpdate;
end;

procedure LogLanguageChoice;
var
  StateDir, LanguageFile: String;
begin
  StateDir := ExpandConstant('{localappdata}\Bullet\state');
  LanguageFile := StateDir + '\language.json';
  if WizardSilent then
    Log('Bullet: language.json skipped (silent install keeps the language Bullet already uses)')
  else if FileExists(LanguageFile) then
    Log('Bullet: language.json kept (already present): ' + LanguageFile)
  else if not ForceDirectories(StateDir) then
    Log('Bullet: language.json not written; folder could not be created: ' + StateDir)
  else if SaveStringToFile(LanguageFile, '{"code": "' + CustomMessage('AppLanguageCode') + '"}', False) then
    Log('Bullet: language.json written with code ' + CustomMessage('AppLanguageCode') + ': ' + LanguageFile)
  else
    Log('Bullet: language.json could not be written: ' + LanguageFile);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then
    TurnDeveloperModeOn;
  if CurStep = ssPostInstall then
  begin
    InstallSucceeded := True;
    LogLanguageChoice;
    Log(Format('Bullet: installed in %s; tools folder %s exists=%s; desktop icon=%s autostart=%s', [ExpandConstant('{app}'), ExpandConstant('{app}\tools'), YesNo(DirExists(ExpandConstant('{app}\tools'))), YesNo(WizardIsTaskSelected('desktopicon')), YesNo(WizardIsTaskSelected('autostart'))]));
  end;
end;

procedure RemoveUxShim;
var
  Launcher: String;
  ResultCode: Integer;
begin
  Launcher := ExpandConstant('{app}\tools\bullet_launcher.exe');
  if not FileExists(Launcher) then
    Log('Bullet: client hook removal skipped; launcher not found: ' + Launcher)
  else if Exec(Launcher, '--quiet --remove-ux-shim', ExpandConstant('{app}\tools'), SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    Log(Format('Bullet: client hook removal finished with exit code %d', [ResultCode]))
  else
    Log('Bullet: client hook removal could not run: ' + SysErrorMessage(ResultCode));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir, Listing: String;
begin
  if CurUninstallStep = usUninstall then
  begin
    RemoveUxShim;
    PutGameFilesBack;
  end;
  if CurUninstallStep = usPostUninstall then
  begin
    DataDir := ExpandConstant('{localappdata}\Bullet');
    if DirExists(DataDir + '\library') or DirExists(DataDir + '\skins') or DirExists(DataDir + '\custom_mods') then
    begin
      Listing := DataDir + '\library' + #13#10 + DataDir + '\skins' + #13#10 + DataDir + '\custom_mods';
      if SuppressibleMsgBox(FmtMessage(CustomMessage('DeleteUserContent'), [Listing]), mbConfirmation, MB_YESNO, IDNO) = IDYES then
      begin
        DelTree(DataDir + '\library', True, True, True);
        DelTree(DataDir + '\skins', True, True, True);
        DelTree(DataDir + '\custom_mods', True, True, True);
      end;
    end;
    RemoveRecord;
    RestoreDeveloperMode;
    RemoveDir(DataDir);
  end;
end;

