#define FfmpegVersion "9.1"
#define FfmpegName "ffmpeg-" + FfmpegVersion + "-essentials_build"
#define FfmpegHash "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd"

[Setup]
AppId=Still.LokiDollar
AppName=Still
AppVersion={#StillVersion}
AppPublisher=LokiDollar
AppPublisherURL=https://github.com/LokiDollar/Still
DefaultDirName={localappdata}\Programs\Still
DisableDirPage=auto
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
MinVersion=10.0.19041
UninstallDisplayIcon={app}\still.exe
SetupIconFile=..\assets\still.ico
SourceDir=.
OutputDir=..\dist
OutputBaseFilename=Still-Setup-x64
WizardStyle=modern dynamic
Compression=lzma2
SolidCompression=yes
ArchiveExtraction=full
CloseApplications=yes
RestartApplications=no

[Tasks]
Name: "startup"; Description: "Start Still in the tray when I sign in"; Flags: unchecked

[Files]
Source: "..\target\x86_64-pc-windows-msvc\release\still.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"
Source: "..\assets\OFL.txt"; DestDir: "{app}"
Source: "..\dist\THIRD-PARTY-NOTICES.html"; DestDir: "{app}"
Source: "{tmp}\ffmpeg\{#FfmpegName}\bin\ffmpeg.exe"; DestDir: "{app}"; Flags: external ignoreversion; ExternalSize: 110590976
Source: "{tmp}\ffmpeg\{#FfmpegName}\LICENSE"; DestDir: "{app}"; DestName: "FFmpeg-LICENSE.txt"; Flags: external; ExternalSize: 35147
Source: "{tmp}\ffmpeg\{#FfmpegName}\README.txt"; DestDir: "{app}"; DestName: "FFmpeg-README.txt"; Flags: external; ExternalSize: 43002

[Icons]
Name: "{autoprograms}\Still"; Filename: "{app}\still.exe"
Name: "{userstartup}\Still"; Filename: "{app}\still.exe"; Parameters: "--tray"; Tasks: startup

[Run]
Filename: "{app}\still.exe"; Description: "Launch Still"; Flags: nowait postinstall skipifsilent

[Code]
var
  FfmpegDownload: TDownloadWizardPage;

procedure InitializeWizard;
begin
  FfmpegDownload := CreateDownloadPage('Downloading FFmpeg',
    'Still uses FFmpeg for screen recording. Setup verifies the download before installing it.', nil);
  FfmpegDownload.ShowBaseNameInsteadOfUrl := True;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  FfmpegDownload.Clear;
  FfmpegDownload.Add(
    'https://github.com/GyanD/codexffmpeg/releases/download/{#FfmpegVersion}/{#FfmpegName}.zip',
    '{#FfmpegName}.zip', '{#FfmpegHash}');
  FfmpegDownload.Show;
  try
    try
      FfmpegDownload.Download;
      ExtractArchive(ExpandConstant('{tmp}\{#FfmpegName}.zip'),
        ExpandConstant('{tmp}\ffmpeg'), '', True, nil);
    except
      Result := 'Setup could not prepare FFmpeg. ' + GetExceptionMessage;
    end;
  finally
    FfmpegDownload.Hide;
  end;
end;
