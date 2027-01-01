; Inno Setup script for Retype.
;
; Build the binary first, then compile this script with Inno Setup 6:
;   cargo build --release -p retype-app-windows
;   iscc /DAppVersion=0.1.3 packaging\windows\retype.iss
;
; The result is an unsigned installer in dist\. Code signing (signtool) is a
; release step that needs a certificate.

#ifndef AppVersion
  #define AppVersion "0.1.3"
#endif
#define AppName "Retype"
#define AppExe "retype-win.exe"
#define SourceExe "..\..\target\release\" + AppExe

[Setup]
AppId={{7E1F2A64-5C1B-4B7E-9D2A-6E3B8C4F1A05}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Retype maintainers
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
OutputDir=..\..\dist
OutputBaseFilename=retype-{#AppVersion}-setup
SetupIconFile=retype.ico
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesInstallIn64BitMode=x64compatible
; The application runs per user; no elevation is required for it.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "autostart"; Description: "Start {#AppName} at login"; GroupDescription: "Additional:"; Flags: unchecked
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional:"; Flags: unchecked

[Files]
Source: {#SourceExe}; DestDir: "{app}"; Flags: ignoreversion
Source: "retype.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\retype.ico"
Name: "{group}\Uninstall {#AppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\retype.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Parameters: "--autostart-enable"; Flags: runhidden; Tasks: autostart

[UninstallRun]
Filename: "{app}\{#AppExe}"; Parameters: "--autostart-disable"; Flags: runhidden
