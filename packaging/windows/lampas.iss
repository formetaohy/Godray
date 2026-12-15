#define AppName "Lampas"
#define AppPublisher "Lampas"
#define AppURL "https://github.com/formetaohy/Lampas"

#ifndef AppVersion
  #error AppVersion must be defined
#endif
#ifndef StageDir
  #error StageDir must be defined
#endif
#ifndef RepoRoot
  #error RepoRoot must be defined
#endif
#ifndef OutputDir
  #define OutputDir "dist"
#endif

[Setup]
AppId={{7E0D5B4C-6D7E-4F62-9A4B-2A8D1E6F3C91}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}
AppUpdatesURL={#AppURL}
DefaultDirName={localappdata}\Programs\Lampas
DisableProgramGroupPage=yes
DisableWelcomePage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename=Lampas-{#AppVersion}-windows-x64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes
LicenseFile={#RepoRoot}\LICENSE
UninstallDisplayIcon={app}\lampas.exe

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "{#StageDir}\lampas.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\lampas_capture.dll"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\lampas_direct3d.dll"; DestDir: "{app}"; Flags: ignoreversion

[Code]
function SendMessageTimeout(hWnd: Integer; Msg: Integer; wParam: Integer; lParam: String; fuFlags: Integer; uTimeout: Integer; var lpdwResult: DWORD): Integer; external 'SendMessageTimeoutW@user32.dll stdcall';

procedure NotifyEnvironment();
var
  ResultCode: DWORD;
begin
  SendMessageTimeout(65535, 26, 0, 'Environment', 2, 5000, ResultCode);
end;

function HasPathEntry(const Path, Entry: string): Boolean;
begin
  Result := Pos(';' + Uppercase(Entry) + ';', ';' + Uppercase(Path) + ';') > 0;
end;

procedure AddToPath();
var
  Existing: string;
  Updated: string;
  AppDir: string;
begin
  AppDir := ExpandConstant('{app}');
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Existing) then
  begin
    RegWriteExpandStringValue(HKCU, 'Environment', 'Path', AppDir);
    Exit;
  end;
  if HasPathEntry(Existing, AppDir) then
    Exit;
  if Existing = '' then
    Updated := AppDir
  else
    Updated := Existing + ';' + AppDir;
  RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Updated);
end;

procedure RemoveFromPath();
var
  Existing: string;
  Updated: string;
  Entry: string;
  AppDir: string;
  Index: Integer;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Existing) then
    Exit;
  AppDir := Uppercase(ExpandConstant('{app}'));
  Updated := '';
  while Existing <> '' do
  begin
    Index := Pos(';', Existing);
    if Index = 0 then
    begin
      Entry := Existing;
      Existing := '';
    end
    else
    begin
      Entry := Copy(Existing, 1, Index - 1);
      Delete(Existing, 1, Index);
    end;
    if (Entry <> '') and (Uppercase(Entry) <> AppDir) then
    begin
      if Updated <> '' then
        Updated := Updated + ';';
      Updated := Updated + Entry;
    end;
  end;
  RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Updated);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    AddToPath();
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
  begin
    RemoveFromPath();
    NotifyEnvironment();
  end;
end;
