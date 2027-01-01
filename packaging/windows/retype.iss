; Inno Setup script for Retype.
;
; Build the binary first, then compile this script with Inno Setup 6:
;   cargo build --release -p retype-app-windows
;   iscc /DAppVersion=0.1.4 packaging\windows\retype.iss
;
; The result is an unsigned installer in dist\. Code signing (signtool) is a
; release step that needs a certificate.

#ifndef AppVersion
  #define AppVersion "0.1.4"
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
; Administrator rights are needed so the autostart logon task can run Retype
; elevated and handle windows that themselves run as administrator.
PrivilegesRequired=admin

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[CustomMessages]
english.LaunchApp=Launch %1
russian.LaunchApp=Запустить %1

[Tasks]
Name: "autostart"; Description: "Start {#AppName} at login"; GroupDescription: "Additional:"; Flags: unchecked; Languages: english
Name: "autostart"; Description: "Запускать {#AppName} при входе в систему"; GroupDescription: "Дополнительно:"; Flags: unchecked; Languages: russian
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional:"; Flags: unchecked; Languages: english
Name: "desktopicon"; Description: "Создать ярлык на рабочем столе"; GroupDescription: "Дополнительно:"; Flags: unchecked; Languages: russian

[Files]
Source: {#SourceExe}; DestDir: "{app}"; Flags: ignoreversion
Source: "retype.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\retype.ico"
Name: "{group}\Uninstall {#AppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\retype.ico"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExe}"; Parameters: "--autostart-enable"; Flags: runhidden; Tasks: autostart
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchApp,{#AppName}}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{app}\{#AppExe}"; Parameters: "--autostart-disable"; Flags: runhidden; RunOnceId: "DisableAutostart"

[Code]
var
  RemoveUserData: Boolean;

function IsRussianLanguage: Boolean;
begin
  Result := ExpandConstant('{language}') = 'russian';
end;

procedure StopRunningRetype;
var
  Exe: String;
  ResultCode: Integer;
  Attempt: Integer;
begin
  Exe := ExpandConstant('{app}\retype-win.exe');
  if FileExists(Exe) then
    Exec(Exe, '--quit', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  for Attempt := 1 to 30 do
  begin
    if not CheckForMutexes('Local\retype-single-instance') then
      Break;
    Sleep(100);
  end;
  { Close settings/viewer windows and force-stop an agent that did not exit
    gracefully. }
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM retype-win.exe', '', SW_HIDE,
    ewWaitUntilTerminated, ResultCode);
  Sleep(300);
end;

function InitializeUninstall: Boolean;
var
  Form: TSetupForm;
  DataCheckBox: TNewCheckBox;
  HintLabel: TNewStaticText;
  OKButton, CancelButton: TNewButton;
  IsRussian: Boolean;
  ButtonWidth: Integer;
begin
  RemoveUserData := False;
  Result := True;
  if UninstallSilent then
    Exit;

  IsRussian := IsRussianLanguage;
  Form := CreateCustomForm(460, 156, False, True);
  try
    if IsRussian then
      Form.Caption := 'Удаление Retype'
    else
      Form.Caption := 'Uninstall Retype';

    DataCheckBox := TNewCheckBox.Create(Form);
    DataCheckBox.Parent := Form;
    DataCheckBox.Left := ScaleX(16);
    DataCheckBox.Top := ScaleY(16);
    DataCheckBox.Width := Form.ClientWidth - ScaleX(32);
    DataCheckBox.Height := ScaleY(22);
    if IsRussian then
      DataCheckBox.Caption := 'Также удалить настройки, историю буфера обмена и дневник'
    else
      DataCheckBox.Caption := 'Also remove settings, clipboard history, and diary';
    DataCheckBox.Checked := False;

    HintLabel := TNewStaticText.Create(Form);
    HintLabel.Parent := Form;
    HintLabel.Left := ScaleX(16);
    HintLabel.Top := ScaleY(48);
    HintLabel.Width := Form.ClientWidth - ScaleX(32);
    HintLabel.Height := ScaleY(42);
    HintLabel.WordWrap := True;
    if IsRussian then
      HintLabel.Caption := 'Пользовательские данные находятся в ' +
        ExpandConstant('{userappdata}\Retype') +
        '. Если галочка не отмечена, они останутся на диске.'
    else
      HintLabel.Caption := 'User data is stored in ' +
        ExpandConstant('{userappdata}\Retype') +
        '. If the box is not checked, it will remain on disk.';

    OKButton := TNewButton.Create(Form);
    OKButton.Parent := Form;
    OKButton.ModalResult := mrOk;
    OKButton.Default := True;
    if IsRussian then
      OKButton.Caption := 'Продолжить'
    else
      OKButton.Caption := 'Continue';

    CancelButton := TNewButton.Create(Form);
    CancelButton.Parent := Form;
    CancelButton.ModalResult := mrCancel;
    CancelButton.Cancel := True;
    if IsRussian then
      CancelButton.Caption := 'Отмена'
    else
      CancelButton.Caption := 'Cancel';

    ButtonWidth := Form.CalculateButtonWidth([OKButton.Caption, CancelButton.Caption]);
    OKButton.Width := ButtonWidth;
    OKButton.Height := ScaleY(23);
    CancelButton.Width := ButtonWidth;
    CancelButton.Height := ScaleY(23);
    CancelButton.Left := Form.ClientWidth - ScaleX(12) - CancelButton.Width;
    CancelButton.Top := Form.ClientHeight - ScaleY(12) - CancelButton.Height;
    OKButton.Left := CancelButton.Left - ScaleX(6) - OKButton.Width;
    OKButton.Top := CancelButton.Top;

    Form.ActiveControl := DataCheckBox;
    if Form.ShowModal() = mrOk then
      RemoveUserData := DataCheckBox.Checked
    else
      Result := False;
  finally
    Form.Free();
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: String;
begin
  if CurUninstallStep = usAppMutexCheck then
  begin
    StopRunningRetype;
    if CheckForMutexes('Local\retype-single-instance') then
    begin
      if IsRussianLanguage then
        MsgBox(
          'Не удалось закрыть Retype. Закройте его через трей или запустите деинсталлятор от имени администратора.',
          mbError,
          MB_OK
        )
      else
        MsgBox(
          'Could not close Retype. Quit it from the tray or run the uninstaller as administrator.',
          mbError,
          MB_OK
        );
      Abort;
    end;
  end;
  if (CurUninstallStep = usPostUninstall) and RemoveUserData then
  begin
    DataDir := ExpandConstant('{userappdata}\Retype');
    if DirExists(DataDir) and not DelTree(DataDir, True, True, True) then
      if IsRussianLanguage then
        MsgBox('Не удалось удалить пользовательские данные: ' + DataDir, mbError, MB_OK)
      else
        MsgBox('Could not remove user data: ' + DataDir, mbError, MB_OK);
  end;
end;
