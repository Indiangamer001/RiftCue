; RiftCue - Inno Setup 6 installer script (per-user install by default)
; Build:  ISCC.exe installer\riftcue.iss   (usually run via ..\build.ps1)

#define AppName "RiftCue"
#define AppVersion "3.4.0"
#define AppExeName "RiftCue.exe"
#define AppPublisher "RiftCue contributors"

[Setup]
AppId={{F1B1005D-25A2-46CD-A5F4-02116A5526FE}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppCopyright=Independent local implementation. MIT License.
VersionInfoVersion=3.4.0.0
VersionInfoCompany={#AppPublisher}
VersionInfoDescription=RiftCue - dynamic range controller for PUBG
VersionInfoProductName={#AppName}
VersionInfoProductVersion=3.4.0
DefaultDirName={localappdata}\Programs\RiftCue
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableReadyPage=no
PrivilegesRequired=lowest

ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SourceDir={#SourcePath}..
OutputDir={#SourcePath}..\dist
OutputBaseFilename=RiftCue-3.4.0-setup
SetupIconFile=assets\riftcue.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
MinVersion=10.0.20348

LicenseFile=LICENSE
CloseApplications=yes
RestartApplications=no
AllowNoIcons=yes
ChangesAssociations=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked

[Files]
Source: "target\release\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion noencryption
Source: "LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "assets\README-portable.txt"; DestDir: "{app}"; DestName: "QUICKSTART.txt"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Comment: "Open {#AppName}"
Name: "{group}\{#AppName} quick start"; Filename: "{app}\QUICKSTART.txt"
Name: "{group}\Uninstall {#AppName}"; Filename: "{uninstallexe}"
Name: "{userdesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#AppExeName}"; Description: "Open {#AppName}"; Flags: nowait postinstall skipifsilent

[Code]
var
  ScanPage: TOutputMsgMemoWizardPage;
  ScanDone: Boolean;

procedure InitializeWizard;
begin
  ScanPage := CreateOutputMsgMemoPage(wpLicense, 'Your PUBG audio setup',
    'Check the Windows default and any competing audio tools before installing.',
    'Disable virtual mixers, headphone effects and spatial sound for PUBG. RiftCue selects physical headphones automatically.', '');
end;

procedure CurPageChanged(CurPageID: Integer);
var
  Lines: TExecOutput;
  Code, I: Integer;
begin
  if (CurPageID = ScanPage.ID) and not ScanDone then
  begin
    ScanDone := True;
    ScanPage.RichEditViewer.Lines.Text := 'Scanning audio devices...';
    try
      ExtractTemporaryFile('RiftCue.exe');
      if ExecAndCaptureOutput(ExpandConstant('{tmp}\RiftCue.exe'), '--scan', '', SW_HIDE,
        ewWaitUntilTerminated, Code, Lines) and (Code = 0) then
      begin
        ScanPage.RichEditViewer.Lines.Clear;
        for I := 0 to GetArrayLength(Lines.StdOut) - 1 do
          ScanPage.RichEditViewer.Lines.Add(Lines.StdOut[I]);
      end
      else ScanPage.RichEditViewer.Lines.Text := 'Hardware will be checked at launch. Turn off competing audio effects for PUBG.';
    except
      ScanPage.RichEditViewer.Lines.Text := 'Hardware will be checked at launch. Turn off competing audio effects for PUBG.';
    end;
  end;
end;
