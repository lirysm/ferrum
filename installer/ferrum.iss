; Installeur Windows de Ferrum (Inno Setup 6).
; Compilation : iscc /DAppVersion=0.1.0 installer\ferrum.iss
; Installe pour l'utilisateur courant, sans droits administrateur.

#ifndef AppVersion
  #define AppVersion "0.3.0"
#endif

[Setup]
AppId={{6F3C2B1E-8D4A-4E7B-9C2F-1A5E0D7B3F91}
AppName=Ferrum
AppVersion={#AppVersion}
AppVerName=Ferrum {#AppVersion}
AppPublisher=Ferrum
DefaultDirName={autopf}\Ferrum
DefaultGroupName=Ferrum
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=Ferrum-{#AppVersion}-setup
SetupIconFile=..\assets\ferrum.ico
UninstallDisplayIcon={app}\ferrum.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
LicenseFile=..\LICENSE
CloseApplications=yes

[Languages]
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\target\release\ferrum.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\CHANGELOG.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\CUSTOM-CSS.md"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Ferrum"; Filename: "{app}\ferrum.exe"
Name: "{autodesktop}\Ferrum"; Filename: "{app}\ferrum.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\ferrum.exe"; Description: "{cm:LaunchProgram,Ferrum}"; Flags: nowait postinstall skipifsilent

[Code]
const
  WebView2Key = 'SOFTWARE\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}';
  WebView2Url = 'https://developer.microsoft.com/microsoft-edge/webview2/';

function HasWebView2(): Boolean;
var
  Version: String;
begin
  Result :=
    (RegQueryStringValue(HKLM, 'SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}', 'pv', Version) and (Version <> '') and (Version <> '0.0.0.0')) or
    (RegQueryStringValue(HKLM, WebView2Key, 'pv', Version) and (Version <> '') and (Version <> '0.0.0.0')) or
    (RegQueryStringValue(HKCU, WebView2Key, 'pv', Version) and (Version <> '') and (Version <> '0.0.0.0'));
end;

function InitializeSetup(): Boolean;
var
  ErrorCode: Integer;
begin
  Result := True;
  if not HasWebView2() then
  begin
    if MsgBox('Ferrum a besoin du runtime Microsoft Edge WebView2, qui ne semble pas installé.' + #13#10 +
              '(Il est présent par défaut sur Windows 11.)' + #13#10#13#10 +
              'Ouvrir la page de téléchargement de Microsoft ?', mbConfirmation, MB_YESNO) = IDYES then
      ShellExec('open', WebView2Url, '', '', SW_SHOWNORMAL, ewNoWait, ErrorCode);
  end;
end;
