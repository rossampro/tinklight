#ifndef AppVersion
  #define AppVersion "0.2.0"
#endif
#ifndef NumericVersion
  #define NumericVersion "0.2.0.0"
#endif
#ifndef ExePath
  #define ExePath "..\..\target\release\tinklight.exe"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif
#ifndef OutputBaseFilename
  #define OutputBaseFilename "Tinklight-Setup-x86_64"
#endif

[Setup]
AppId={{7E4B6A1C-9D3F-4B82-A51E-2C9F8D4E10A7}
AppName=Tinklight
AppVersion={#AppVersion}
AppVerName=Tinklight {#AppVersion}
AppPublisher=Ross A.M.
AppPublisherURL=https://github.com/rossampro/tinklight
AppSupportURL=https://github.com/rossampro/tinklight/issues
AppUpdatesURL=https://github.com/rossampro/tinklight/releases
VersionInfoVersion={#NumericVersion}
DefaultDirName={localappdata}\Programs\Tinklight
DefaultGroupName=Tinklight
DisableProgramGroupPage=yes
DisableWelcomePage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBaseFilename}
SetupIconFile=..\..\crates\tinklight\assets\icon.ico
UninstallDisplayIcon={app}\tinklight.exe
UninstallDisplayName=Tinklight
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=force
CloseApplicationsFilter=tinklight.exe

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#ExePath}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\README.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Tinklight"; Filename: "{app}\tinklight.exe"; WorkingDir: "{app}"; Comment: "Tinklight, an unofficial native client for Hermes Agent"
Name: "{autodesktop}\Tinklight"; Filename: "{app}\tinklight.exe"; WorkingDir: "{app}"; Tasks: desktopicon; Comment: "Tinklight, an unofficial native client for Hermes Agent"

[Run]
Filename: "{app}\tinklight.exe"; Description: "{cm:LaunchProgram,Tinklight}"; Flags: nowait postinstall skipifsilent

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  Result := '';
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM tinklight.exe', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
end;
