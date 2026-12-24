; Gorilla.Web Windows installer (Inno Setup 6). Per user, no administrator rights.
; Build: ISCC /DAppVersion=0.1.6 /DBinDir=DIR /DOutDir=DIR gorilla-web.iss
#ifndef AppVersion
  #error AppVersion is required (/DAppVersion=0.1.6)
#endif
#ifndef BinDir
  #error BinDir is required: the folder with gorilla-web.exe and gorilla-web-window.exe
#endif
#ifndef OutDir
  #define OutDir "."
#endif

[Setup]
AppId={{5D0C6E0B-7B0E-4B57-9C55-6F1B7F0E6A21}
AppName=Gorilla.Web
AppVersion={#AppVersion}
AppPublisher=Gorilla.Web
DefaultDirName={localappdata}\Programs\Gorilla.Web
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutDir}
OutputBaseFilename=gorilla-web-{#AppVersion}-windows-x86_64-setup
SetupIconFile=..\icons\gorilla-web.ico
UninstallDisplayIcon={app}\gorilla-web-window.exe
UninstallDisplayName=Gorilla.Web {#AppVersion}
Compression=lzma2/max
SolidCompression=yes
ChangesEnvironment=yes
WizardStyle=modern
; Windows has no way to pin from an installer: the last page says how.
InfoAfterFile=pin-hint.txt

[Files]
Source: "{#BinDir}\gorilla-web.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\gorilla-web-window.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\..\docs\THIRD_PARTY_LICENSES.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{userprograms}\Gorilla.Web"; Filename: "{app}\gorilla-web-window.exe"; IconFilename: "{app}\gorilla-web-window.exe"
Name: "{userdesktop}\Gorilla.Web"; Filename: "{app}\gorilla-web-window.exe"; IconFilename: "{app}\gorilla-web-window.exe"

[Registry]
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: NeedsAddPath

[Code]
function NeedsAddPath: Boolean;
var
  Path: string;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Path) then Path := '';
  Result := Pos(';' + Uppercase(ExpandConstant('{app}')) + ';', ';' + Uppercase(Path) + ';') = 0;
end;

{ A new install is never hidden by an old copy: other copies on PATH are renamed, never deleted. }
procedure MoveAside(Exe: string);
begin
  if FileExists(Exe) then
    if RenameFile(Exe, Exe + '.replaced-by-{#AppVersion}') then
      Log('moved older copy aside: ' + Exe)
    else
      Log('could not move older copy aside: ' + Exe);
end;

procedure MoveAsideInPath(Path: string);
var
  P: Integer;
  Dir: string;
begin
  Path := Path + ';';
  while Path <> '' do
  begin
    P := Pos(';', Path);
    Dir := RemoveBackslash(Trim(Copy(Path, 1, P - 1)));
    Delete(Path, 1, P);
    if (Dir <> '') and (CompareText(Dir, ExpandConstant('{app}')) <> 0) then
    begin
      MoveAside(Dir + '\gorilla-web.exe');
      MoveAside(Dir + '\gorilla-web-window.exe');
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then MoveAsideInPath(GetEnv('PATH'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Path, Dir: string;
  P: Integer;
begin
  if CurUninstallStep <> usPostUninstall then exit;
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Path) then exit;
  Dir := ';' + ExpandConstant('{app}');
  P := Pos(Uppercase(Dir) + ';', Uppercase(Path) + ';');
  if P > 0 then
  begin
    Delete(Path, P, Length(Dir));
    RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Path);
  end;
end;
