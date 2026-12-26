; The installer for one user, without an administrator. Built by scripts/package-windows.ps1:
;   iscc /DVersion=0.1.0 /DPrograms=folder /DOutput=folder /DName=file installer.iss

#define Product "RustyCrew"
#define Page "https://github.com/TuroYT/rustycrew"

[Setup]
; Never changes: it is how Windows knows that this is an update.
AppId={{6F0B2C1E-9B0D-4B7E-8E51-3B6F6B1C7A52}
AppName={#Product}
AppVersion={#Version}
AppVerName={#Product} {#Version}
AppPublisher={#Product} contributors
AppPublisherURL={#Page}
AppSupportURL={#Page}/issues
AppUpdatesURL={#Page}/releases
VersionInfoVersion={#Version}
DefaultDirName={localappdata}\Programs\{#Product}
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Terminals need the pseudo-console of Windows 10 1809.
MinVersion=10.0.17763
SetupIconFile=rustycrew.ico
UninstallDisplayIcon={app}\rustycrew-desktop.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir={#Output}
OutputBaseFilename={#Name}
ChangesEnvironment=yes
; Windows closes the window politely, which also ends its server and its agents.
CloseApplications=yes
; The server in the background has no window to close: see StepAside.
CloseApplicationsFilter=rustycrew-desktop.exe
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"

[Messages]
ConfirmUninstall=Remove %1 from this computer?%n%nYour conversations, settings and worktrees are kept, in AppData\Local\rustycrew of your user folder. Delete that folder yourself if you do not want them any more.
UninstalledAll=%1 was removed.%n%nYour conversations, settings and worktrees are still in AppData\Local\rustycrew of your user folder.

[CustomMessages]
AddToPath=Let terminals find the "rustycrew" command (adds it to your PATH)
DesktopIcon=Add an icon to the desktop
StillOpen={#Product} is still running. Close its window, and stop "rustycrew" if you started it in a terminal, then choose Retry.

[Tasks]
Name: "path"; Description: "{cm:AddToPath}"
Name: "icon"; Description: "{cm:DesktopIcon}"; Flags: unchecked

[Files]
Source: "{#Programs}\*"; DestDir: "{app}"; Flags: ignoreversion

[InstallDelete]
; What an update could not replace while it ran.
Type: files; Name: "{app}\rustycrew.exe.*.old"
Type: files; Name: "{app}\rustycrew-desktop.exe.*.old"

[Icons]
; The name of the app is the one that the program gives itself: its notifications need it.
Name: "{autoprograms}\{#Product}"; Filename: "{app}\rustycrew-desktop.exe"; AppUserModelID: "TuroYT.RustyCrew"
Name: "{autodesktop}\{#Product}"; Filename: "{app}\rustycrew-desktop.exe"; AppUserModelID: "TuroYT.RustyCrew"; Tasks: icon

[Run]
Filename: "{app}\rustycrew-desktop.exe"; Description: "{cm:LaunchProgram,{#Product}}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: files; Name: "{app}\rustycrew.exe.*.old"
Type: files; Name: "{app}\rustycrew-desktop.exe.*.old"

[Code]
const
  Environment = 'Environment';

function Programs(): TArrayOfString;
begin
  Result := ['rustycrew.exe', 'rustycrew-desktop.exe'];
end;

{ Windows refuses to write to a program that runs. }
function Runs(const Name: String): Boolean;
var
  Stream: TFileStream;
begin
  Result := False;
  if FileExists(Name) then
  try
    Stream := TFileStream.Create(Name, fmOpenReadWrite or fmShareDenyNone);
    Stream.Free;
  except
    Result := True;
  end;
end;

function UserPath(): String;
begin
  if not RegQueryStringValue(HKEY_CURRENT_USER, Environment, 'Path', Result) then
    Result := '';
end;

procedure AddToPath(const Folder: String);
var
  Path: String;
begin
  Path := UserPath();
  if Pos(';' + Lowercase(Folder) + ';', ';' + Lowercase(Path) + ';') > 0 then
    Exit;
  if (Path <> '') and (Path[Length(Path)] <> ';') then
    Path := Path + ';';
  RegWriteExpandStringValue(HKEY_CURRENT_USER, Environment, 'Path', Path + Folder);
end;

procedure RemoveFromPath(const Folder: String);
var
  Path: String;
  At: Integer;
begin
  Path := ';' + UserPath() + ';';
  At := Pos(';' + Lowercase(Folder) + ';', Lowercase(Path));
  if At = 0 then
    Exit;
  Delete(Path, At, Length(Folder) + 1);
  RegWriteExpandStringValue(HKEY_CURRENT_USER, Environment, 'Path', Copy(Path, 2, Length(Path) - 2));
end;

{ A program that nobody closed, such as the server in the background, goes on with its old
  file, which can be renamed. The next installation deletes it. }
procedure StepAside();
var
  Names: TArrayOfString;
  Name: String;
  I: Integer;
begin
  Names := Programs();
  for I := 0 to GetArrayLength(Names) - 1 do
  begin
    Name := ExpandConstant('{app}\') + Names[I];
    if Runs(Name) then
      RenameFile(Name, Name + GetDateTimeString('.yyyymmddhhnnss', #0, #0) + '.old');
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssInstall then
    StepAside();
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('path') then
    AddToPath(ExpandConstant('{app}'));
end;

{ Removes the task that starts the server at logon, which also stops the server. }
procedure RemoveService();
var
  Code: Integer;
begin
  Exec(ExpandConstant('{app}\rustycrew.exe'), 'service uninstall', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

function SomethingRuns(): Boolean;
var
  Names: TArrayOfString;
  I: Integer;
begin
  Result := False;
  Names := Programs();
  for I := 0 to GetArrayLength(Names) - 1 do
    Result := Result or Runs(ExpandConstant('{app}\') + Names[I]);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if Step <> usUninstall then
    Exit;
  RemoveService();
  while SomethingRuns() do
    if SuppressibleMsgBox(CustomMessage('StillOpen'), mbError, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY then
      Abort();
  RemoveFromPath(ExpandConstant('{app}'));
end;
