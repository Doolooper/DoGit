; DoGit installer for Windows (Inno Setup 6). See docs/STEPS.md, step 27.
;
; Build the release binary first, then from the repository root:
;   cargo build --release
;   iscc packaging\windows\dogit.iss
; The installer is written to target\installer. The version comes from the
; .exe (Cargo.toml's version, embedded by build.rs); /DVersion=x.y.z
; overrides it. /DSign signs the installer and uninstaller with the sign
; tool named "signtool", given to iscc as /Ssigntool=... (see release.yml).
;
; Installs for the current user, into %LOCALAPPDATA%\Programs\DoGit, without
; an admin prompt; `/ALLUSERS` on the command line installs for everyone
; into Program Files instead. Settings in %APPDATA%\DoGit stay on uninstall.

; SourcePath is this folder, with a trailing backslash.
#define Root SourcePath + "..\.."
#define Exe Root + "\target\release\dogit.exe"
#ifndef Version
  #define Version GetStringFileInfo(Exe, "ProductVersion")
#endif

[Setup]
; Never change the AppId: Windows finds the installed copy by it, for
; upgrades and the uninstaller.
AppId={{71ED1285-653D-4585-93F1-E6BC532A0A43}
AppName=DoGit
AppVersion={#Version}
AppVerName=DoGit {#Version}
AppPublisher=DoGit
VersionInfoVersion={#Version}
VersionInfoProductName=DoGit
VersionInfoDescription=DoGit setup
DefaultDirName={autopf}\DoGit
DefaultGroupName=DoGit
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=commandline
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir={#Root}\target\installer
OutputBaseFilename=DoGit-{#Version}-setup-x64
SetupIconFile={#Root}\assets\icon\dogit.ico
UninstallDisplayIcon={app}\dogit.exe
UninstallDisplayName=DoGit
WizardStyle=modern
Compression=lzma2/ultra64
SolidCompression=yes
; DoGit may be running, also hidden in the tray: close it to replace the
; .exe on an upgrade, without asking to restart it.
CloseApplications=force
RestartApplications=no
#ifdef Sign
SignTool=signtool
SignedUninstaller=yes
#endif

[Tasks]
Name: explorer; Description: "Add ""Open in DoGit"" to folders in File Explorer"
Name: desktopicon; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\DoGit"; Filename: "{app}\dogit.exe"
Name: "{autodesktop}\DoGit"; Filename: "{app}\dogit.exe"; Tasks: desktopicon

[Registry]
; "Open in DoGit" on a folder, and on the empty space inside an open folder.
; A folder inside a repository opens that repository; a running DoGit opens
; it in its window. On Windows 11 these are under "Show more options".
Root: HKA; Subkey: "Software\Classes\Directory\shell\DoGit"; ValueType: string; ValueName: ""; ValueData: "Open in DoGit"; Flags: uninsdeletekey; Tasks: explorer
Root: HKA; Subkey: "Software\Classes\Directory\shell\DoGit"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\dogit.exe"""; Tasks: explorer
Root: HKA; Subkey: "Software\Classes\Directory\shell\DoGit\command"; ValueType: string; ValueName: ""; ValueData: """{app}\dogit.exe"" ""%1"""; Tasks: explorer
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\DoGit"; ValueType: string; ValueName: ""; ValueData: "Open in DoGit"; Flags: uninsdeletekey; Tasks: explorer
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\DoGit"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\dogit.exe"""; Tasks: explorer
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\DoGit\command"; ValueType: string; ValueName: ""; ValueData: """{app}\dogit.exe"" ""%V"""; Tasks: explorer
; "Start with Windows" (DoGit's settings menu) writes this value; remove it
; with DoGit. Setup itself does not create it.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "DoGit"; Flags: uninsdeletevalue dontcreatekey

[Run]
Filename: "{app}\dogit.exe"; Description: "Start DoGit"; Flags: nowait postinstall skipifsilent

[UninstallRun]
; A running DoGit (perhaps hidden in the tray) would keep its .exe.
Filename: "{sys}\taskkill.exe"; Parameters: "/f /im dogit.exe"; Flags: runhidden; RunOnceId: "StopDoGit"
