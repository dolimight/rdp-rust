; The installer for one user. It needs no administrator rights.
; Build production with `mise run installer`, or side-by-side dev with `mise run installer-dev` (`/DDevBuild=1`).

#ifdef DevBuild
  #define Name "RDP Rust Dev"
  #define Program "rdp-rust-dev.exe"
  #define Built "..\target\dev\" + Program
  #define CopyrightFile "..\target\dev\COPYRIGHT-library.html"
  #define AppIdValue "{{7E4B2F91-9A3C-4E1D-B820-6D5F4A8E2C17}"
  #define Aumid "RDPRust.Dev"
  #define ProgId "RDPRustDev.Connection"
  #define SetupIcon "..\assets\rdp-rust-dev.ico"
  #define WizardPanel "wizard-dev.png"
  #define WizardSmall "..\assets\rdp-rust-dev.png"
#else
  #define Name "RDP Rust"
  #define Program "rdp-rust.exe"
  #define Built "..\target\release\" + Program
  #define CopyrightFile "..\target\release\COPYRIGHT-library.html"
  #define AppIdValue "{{3C0E6C0B-6C0F-4D0B-9B6E-52B7A6C1D94E}"
  #define Aumid "RDPRust.App"
  #define ProgId "RDPRust.Connection"
  #define SetupIcon "..\assets\rdp-rust.ico"
  #define WizardPanel "wizard.png"
  #define WizardSmall "..\assets\rdp-rust.png"
#endif
#define Version GetStringFileInfo(Built, "ProductVersion")

[Setup]
; Never change the production AppId: it is how a new version finds the installed one.
AppId={#AppIdValue}
AppName={#Name}
AppVersion={#Version}
AppVerName={#Name} {#Version}
#if Pos("-", Version) > 0
VersionInfoVersion={#Copy(Version, 1, Pos("-", Version) - 1)}
#else
VersionInfoVersion={#Version}
#endif
DefaultDirName={autopf}\{#Name}
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
CloseApplications=no
RestartApplications=no
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
ChangesAssociations=yes
UninstallDisplayIcon={app}\{#Program}
UninstallDisplayName={#Name}
SetupIconFile={#SetupIcon}
WizardStyle=modern dynamic
WizardImageFile={#WizardPanel}
WizardSmallImageFile={#WizardSmall}
WizardImageFileDynamicDark={#WizardPanel}
WizardSmallImageFileDynamicDark={#WizardSmall}
OutputDir=..\target\installer
OutputBaseFilename=rdp-rust-{#Version}-setup
Compression=lzma2/max
SolidCompression=yes

[Tasks]
Name: desktop; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "{#Built}"; DestDir: "{app}"; Flags: ignoreversion

Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#CopyrightFile}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\PRIVACY.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\vendor\README.md"; DestDir: "{app}\vendor"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#Name}"; Filename: "{app}\{#Program}"; AppUserModelID: "{#Aumid}"
Name: "{autodesktop}\{#Name}"; Filename: "{app}\{#Program}"; Tasks: desktop

[Registry]
; Offers the program for .rdp files. Windows lets only the user choose the default.
#define Classes "Software\Classes"
#define Type ProgId
Root: HKA; Subkey: "{#Classes}\{#Type}"; ValueType: string; ValueData: "Remote Desktop connection"; Flags: uninsdeletekey
Root: HKA; Subkey: "{#Classes}\{#Type}\DefaultIcon"; ValueType: string; ValueData: "{app}\{#Program},0"
Root: HKA; Subkey: "{#Classes}\{#Type}\shell\open\command"; ValueType: string; ValueData: """{app}\{#Program}"" ""%1"""
Root: HKA; Subkey: "{#Classes}\{#Type}\shell\edit\command"; ValueType: string; ValueData: """{app}\{#Program}"" /edit ""%1"""
Root: HKA; Subkey: "{#Classes}\.rdp\OpenWithProgids"; ValueType: string; ValueName: "{#Type}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\{#Name}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\{#Name}\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "{#Name}"
Root: HKA; Subkey: "Software\{#Name}\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Connects to remote desktops"
Root: HKA; Subkey: "Software\{#Name}\Capabilities\FileAssociations"; ValueType: string; ValueName: ".rdp"; ValueData: "{#Type}"
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "{#Name}"; ValueData: "Software\{#Name}\Capabilities"; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\App Paths\{#Program}"; ValueType: string; ValueData: "{app}\{#Program}"; Flags: uninsdeletekey
#ifndef DevBuild
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "{#Name}"; ValueData: """{app}\{#Program}"" --background"; Flags: uninsdeletevalue
#endif

[Run]
#ifndef DevBuild
Filename: "{app}\{#Program}"; Parameters: "--background"; Flags: nowait runhidden
#endif
Filename: "{app}\{#Program}"; Description: "Start {#Name}"; Flags: nowait postinstall skipifsilent
