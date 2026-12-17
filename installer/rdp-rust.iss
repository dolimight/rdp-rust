; The installer for one user. It needs no administrator rights.
; Build it with `mise run installer`, which builds the program first.

#define Name "RDP Rust"
#define Program "rdp-rust.exe"
#define Built "..\target\release\" + Program
#define Version GetStringFileInfo(Built, "ProductVersion")

[Setup]
; Never change this: it is how a new version finds the installed one.
AppId={{3C0E6C0B-6C0F-4D0B-9B6E-52B7A6C1D94E}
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
SetupIconFile=..\assets\rdp-rust.ico
WizardStyle=modern dynamic
WizardImageFile=wizard.png
WizardSmallImageFile=..\assets\rdp-rust.png
WizardImageFileDynamicDark=wizard.png
WizardSmallImageFileDynamicDark=..\assets\rdp-rust.png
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
Source: "..\target\release\COPYRIGHT-library.html"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\PRIVACY.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\vendor\README.md"; DestDir: "{app}\vendor"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#Name}"; Filename: "{app}\{#Program}"
Name: "{autodesktop}\{#Name}"; Filename: "{app}\{#Program}"; Tasks: desktop

[Registry]
; Offers the program for .rdp files. Windows lets only the user choose the default.
#define Classes "Software\Classes"
#define Type "RDPRust.Connection"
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

[Run]
Filename: "{app}\{#Program}"; Description: "Start {#Name}"; Flags: nowait postinstall skipifsilent
