; Original flowpeer per-user Windows installer. Compile only a validated stage.
#ifndef StageDir
  #error StageDir is required
#endif
#ifndef OutputDirPath
  #error OutputDirPath is required
#endif
#ifndef PackageVersion
  #define PackageVersion "0.1.0-preview.8"
#endif
#ifndef FileVersion
  #define FileVersion "0.1.0.8"
#endif

[Setup]
AppId={{643A84A2-0696-40A9-94F3-47D13E379E72}
AppName=flowpeer
AppVersion={#PackageVersion}
AppVerName=flowpeer {#PackageVersion}
AppPublisher=BARIX
SetupArchitecture=x64
DefaultDirName={localappdata}\Programs\flowpeer
DefaultGroupName=flowpeer
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir={#OutputDirPath}
OutputBaseFilename=flowpeer-{#PackageVersion}-Setup-x64
SetupIconFile={#StageDir}\flowpeer.ico
UninstallDisplayIcon={app}\flowpeer.exe
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
DisableProgramGroupPage=yes
DisableWelcomePage=no
AllowNoIcons=yes
CloseApplications=yes
RestartApplications=no
CreateUninstallRegKey=not PortableCheck
UpdateUninstallLogAppName=yes
Uninstallable=yes
UsePreviousAppDir=not PortableCheck
InfoBeforeFile={#StageDir}\LEGGIMI.txt
SetupLogging=yes
VersionInfoVersion={#FileVersion}
VersionInfoDescription=flowpeer Windows Setup

[Languages]
Name: italian; MessagesFile: compiler:Languages\Italian.isl
Name: english; MessagesFile: compiler:Default.isl

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked; Check: not PortableCheck

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Dirs]
Name: "{app}\flowpeer-profile"; Check: NeedsPortableProfile; Flags: uninsneveruninstall

[Icons]
Name: "{autoprograms}\flowpeer"; Filename: "{app}\flowpeer.exe"; WorkingDir: "{app}"; Check: not PortableCheck
Name: "{autodesktop}\flowpeer"; Filename: "{app}\flowpeer.exe"; WorkingDir: "{app}"; Tasks: desktopicon; Check: not PortableCheck

[InstallDelete]
Type: files; Name: "{app}\BurstPeer.exe"
Type: files; Name: "{app}\burstpeer-cli.exe"
Type: files; Name: "{app}\BurstPeer.ico"
Type: files; Name: "{autoprograms}\BurstPeer.lnk"; Check: not PortableCheck
Type: files; Name: "{autodesktop}\BurstPeer.lnk"; Check: not PortableCheck

[Run]
Filename: "{app}\flowpeer.exe"; Description: "{cm:LaunchProgram,flowpeer}"; Flags: nowait postinstall skipifsilent unchecked

[UninstallDelete]
Type: files; Name: "{app}\setup-language.txt"

[Code]
procedure CurStepChanged(CurStep: TSetupStep);
var
  Language: String;
begin
  if CurStep = ssPostInstall then begin
    if ActiveLanguage = 'english' then Language := 'en' else Language := 'it';
    SaveStringToFile(ExpandConstant('{app}\setup-language.txt'), Language + '|' + GetDateTimeString('yyyymmddhhnnss', '-', ':'), False);
  end;
end;

function PortableCheck: Boolean;
begin
  { For isolated qualification: no shortcuts or uninstall registry writes. }
  Result := ExpandConstant('{param:portable|0}') = '1';
end;

function NeedsPortableProfile: Boolean;
begin
  Result := PortableCheck and not DirExists(ExpandConstant('{app}\BurstPeer-profile'));
end;
