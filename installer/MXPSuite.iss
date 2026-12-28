; ============================================================================
;  MXP Suite — Instalador
;
;  Instalador COMPLETO: lleva dentro la app y todas sus herramientas (FFmpeg,
;  yt-dlp, Deno, CrispASR con su runtime). No necesita internet salvo para
;  los modelos de transcripción que elijas y, solo si falta, WebView2.
;
;  Antes de terminar ejecuta la autoprueba de la app (--self-test). Si algo
;  esencial no funciona en este PC, dice exactamente qué y no deja la app
;  instalada a medias.
;
;  Compilar: lo lanza scripts\release.ps1 (que pasa /DAppVersion=...).
; ============================================================================

#ifndef AppVersion
  #define AppVersion "5.1.0"
#endif

#define AppName      "MXP Suite"
#define AppPublisher "MXP Productions"
#define AppExeName   "MXP Suite.exe"
#define RuedaExe     "MXP Rueda.exe"
; MISMO AppId que la 3.x: así cada versión se instala encima y la sustituye.
#define AppId        "{{8F2A6C41-3D7E-4B92-A5C8-1E9D4F7B2A63}"
#define HFBase       "https://huggingface.co/"

[Setup]
AppId={#AppId}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL=https://mxpsuite.tech
VersionInfoVersion={#AppVersion}
; Por usuario, sin pedir administrador (y sin UAC).
PrivilegesRequired=lowest
DefaultDirName={autopf}\MXP Downloader
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
UsePreviousAppDir=yes
; Registro de desinstalación nuevo: el de la 4.0 mandaba borrar {app} entero.
UninstallLogMode=overwrite
; Windows 10 1809 o posterior, solo 64 bits (Windows 11 ARM lo emula).
MinVersion=10.0.17763
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Cierra la app si está abierta (actualizaciones) y la reabre al terminar.
CloseApplications=force
RestartApplications=no
OutputDir=..\dist\installer
OutputBaseFilename=MXP_Downloader_Setup_v{#AppVersion}
SetupIconFile=..\src-tauri\icons\icon.ico
UninstallDisplayIcon={uninstallexe}
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
LZMAUseSeparateProcess=yes
WizardStyle=modern

[Languages]
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"

[Messages]
spanish.WinVersionTooLowError=MXP Suite necesita Windows 10 (versión 1809) o Windows 11, de 64 bits.

[Types]
Name: "custom"; Description: "Elegir"; Flags: iscustom

[Components]
; Las herramientas (bin\) son comunes y van siempre. En la 5.0 no había casillas:
; al actualizar desde ella salen las dos marcadas.
Name: "suite"; Description: "MXP Suite: la aplicación completa"; Types: custom
Name: "rueda"; Description: "MXP Rueda: accesos rápidos desde el Explorador"; Types: custom

[Tasks]
Name: "desktopicon"; Description: "Crear un acceso directo en el escritorio"; GroupDescription: "Accesos directos:"; Components: suite

[InstallDelete]
; Restos de la 3.x (Python empaquetado): ocupan ~200 MB y ya no se usan.
; "_internal" solo si de verdad hay una 3.x ahí: una carpeta elegida por el
; usuario puede tener la suya. (Va la primera: aún existe el exe que la delata.)
Type: filesandordirs; Name: "{app}\_internal"; Check: IsLegacy3
Type: files; Name: "{app}\MXP Downloader.exe"
; 4.0 -> 4.x: yt-dlp pasa de un exe suelto a carpeta. Y la carpeta _internal de
; la versión anterior se quita para no mezclar módulos de dos versiones.
Type: files; Name: "{app}\bin\yt-dlp.exe"; Check: IsUpgrade4
Type: filesandordirs; Name: "{app}\bin\yt-dlp\_internal"; Check: IsUpgrade4
Type: filesandordirs; Name: "{app}\bin\whisper"; Check: IsUpgrade4
Type: filesandordirs; Name: "{app}\bin\asr"; Check: IsUpgrade4
Type: files; Name: "{userdesktop}\MXP Downloader.lnk"
Type: files; Name: "{userprograms}\MXP Downloader\MXP Downloader.lnk"
Type: files; Name: "{userprograms}\MXP Downloader\Desinstalar MXP Downloader.lnk"
Type: dirifempty; Name: "{userprograms}\MXP Downloader"
; Lo que se desmarca al volver a instalar, se quita. (Al final: las
; comprobaciones de arriba miran si estos exe existen.)
Type: files; Name: "{app}\{#AppExeName}"; Components: not suite
Type: files; Name: "{group}\{#AppName}.lnk"; Components: not suite
Type: files; Name: "{autodesktop}\{#AppName}.lnk"; Components: not suite
Type: files; Name: "{app}\{#RuedaExe}"; Components: not rueda
Type: files; Name: "{group}\MXP Rueda.lnk"; Components: not rueda

[Files]
Source: "..\dist\app\*"; Excludes: "\{#AppExeName},\{#RuedaExe}"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\dist\app\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion; Components: suite
Source: "..\dist\app\{#RuedaExe}"; DestDir: "{app}"; Flags: ignoreversion; Components: rueda
Source: "..\vendor\MicrosoftEdgeWebview2Setup.exe"; DestDir: "{tmp}"; Flags: deleteafterinstall dontcopy

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExeName}"; AppUserModelID: "tech.mxpsuite.app"; Components: suite
Name: "{group}\MXP Rueda"; Filename: "{app}\{#RuedaExe}"; Components: rueda
Name: "{group}\Desinstalar {#AppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon; AppUserModelID: "tech.mxpsuite.app"

[Run]
Filename: "{app}\{#AppExeName}"; Description: "Abrir {#AppName}"; Flags: nowait postinstall skipifsilent; Components: suite; Check: InstallSucceeded
; La primera vez se presenta y pregunta si debe arrancar con Windows.
Filename: "{app}\{#RuedaExe}"; Description: "Abrir MXP Rueda"; Flags: nowait postinstall skipifsilent; Components: rueda; Check: InstallSucceeded
; Actualización en silencio: si estaba en marcha, vuelve a estarlo.
Filename: "{app}\{#RuedaExe}"; Flags: nowait skipifnotsilent; Components: rueda; Check: RestartRueda

[UninstallRun]
; Se cierra y quita su arranque con Windows y su clic derecho.
Filename: "{app}\{#RuedaExe}"; Parameters: "--desinstalar"; RunOnceId: "Rueda"; Flags: skipifdoesntexist; Components: rueda

[UninstallDelete]
; Inno ya quita lo que instaló. Aquí solo las subcarpetas que son nuestras
; y, si quedan vacías, bin y la carpeta de la app. NUNCA todo {app}: el usuario
; puede haber instalado en una carpeta con sus propios archivos. El historial,
; los ajustes y los modelos (%APPDATA%) se respetan.
Type: filesandordirs; Name: "{app}\bin\ffmpeg"
Type: filesandordirs; Name: "{app}\bin\asr"
Type: filesandordirs; Name: "{app}\bin\yt-dlp"
Type: dirifempty; Name: "{app}\bin"
Type: dirifempty; Name: "{app}"

[Code]
var
  DownloadPage: TDownloadWizardPage;
  ModelPage: TInputOptionWizardPage;
  ModelTotal: TNewStaticText;
  ModelFiles, ModelRepos, ModelShas, ModelNames: array[0..2] of String;
  ModelSizes: array[0..2] of Int64;
  ModelAllLast, ModelChanging, InstallAborted: Boolean;
  Problems: String;
  RuedaWasRunning: Boolean;

function IsLegacy3: Boolean;
begin
  Result := FileExists(ExpandConstant('{app}\MXP Downloader.exe'));
end;

function IsUpgrade4: Boolean;
begin
  Result := FileExists(ExpandConstant('{app}\{#AppExeName}')) or FileExists(ExpandConstant('{app}\{#RuedaExe}'));
end;

// El programa que hace la autoprueba: la Suite o, si no se eligió, la Rueda.
function MainExe: String;
begin
  if WizardIsComponentSelected('suite') then Result := ExpandConstant('{app}\{#AppExeName}')
  else Result := ExpandConstant('{app}\{#RuedaExe}');
end;

function NothingSelected: Boolean;
begin
  Result := not WizardIsComponentSelected('suite') and not WizardIsComponentSelected('rueda');
end;

// Antes de tocar archivos: la Rueda abierta se cierra, y si se ha desmarcado
// quita también su arranque con Windows y su clic derecho.
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
  Exe, Param: String;
begin
  Result := '';
  if NothingSelected then
  begin
    Result := 'Elige al menos uno: MXP Suite o MXP Rueda.';
    exit;
  end;
  RuedaWasRunning := FindWindowByClassName('MXP_Rueda') <> 0;
  Exe := ExpandConstant('{app}\{#RuedaExe}');
  if FileExists(Exe) then
  begin
    if WizardIsComponentSelected('rueda') then Param := '--salir' else Param := '--desinstalar';
    if not Exec(Exe, Param, '', SW_HIDE, ewWaitUntilTerminated, Code) then
      Log('No se pudo cerrar MXP Rueda: ' + SysErrorMessage(Code));
  end;
end;

procedure SetModel(I: Integer; Repo, FileName, Sha, Name: String; Size: Int64);
begin
  ModelRepos[I] := Repo; ModelFiles[I] := FileName; ModelShas[I] := Sha; ModelNames[I] := Name; ModelSizes[I] := Size;
end;

function SizeText(Bytes: Int64): String;
begin
  if Bytes >= 1000000000 then Result := Format('%.1f GB', [Bytes / 1000000000.0])
  else Result := Format('%d MB', [Round(Bytes / 1000000.0)]);
end;

function ModelsDir: String;
begin
  Result := ExpandConstant('{userappdata}\MXP_Downloader\models');
end;

// Ya instalado (por ejemplo desde la 3.x) = está y con el tamaño exacto.
function ModelInstalled(I: Integer): Boolean;
var
  Size: Int64;
begin
  Result := FileSize64(ModelsDir + '\' + ModelFiles[I], Size) and (Size = ModelSizes[I]);
end;

function SelectedModelBytes: Int64;
var
  I: Integer;
begin
  Result := 0;
  for I := 0 to 2 do
    if ModelPage.Values[I + 1] and not ModelInstalled(I) then Result := Result + ModelSizes[I];
end;

procedure ModelsChanged(Sender: TObject);
var
  I: Integer;
  All: Boolean;
  Free, Total: Int64;
begin
  if ModelChanging then exit;
  ModelChanging := True;
  if ModelPage.Values[0] <> ModelAllLast then
    for I := 1 to 3 do ModelPage.Values[I] := ModelPage.Values[0]
  else begin
    All := True;
    for I := 1 to 3 do All := All and ModelPage.Values[I];
    ModelPage.Values[0] := All;
  end;
  ModelAllLast := ModelPage.Values[0];
  ModelChanging := False;
  ModelTotal.Caption := 'A descargar: ' + SizeText(SelectedModelBytes);
  if GetSpaceOnDisk64(ExpandConstant('{userappdata}'), Free, Total) then
    ModelTotal.Caption := ModelTotal.Caption + '   ·   Libre en disco: ' + SizeText(Free);
end;

procedure InitializeWizard;
var
  I: Integer;
begin
  DownloadPage := CreateDownloadPage('Descargando modelos de transcripción',
    'Puede tardar según los modelos elegidos y tu conexión.', nil);

  // Los demás modelos de Whisper se bajan desde la app (transcribe/models.rs).
  SetModel(0, 'cstr/cohere-transcribe-2.0-nano-GGUF', 'cohere-transcribe-2-nano-q8_0.gguf', '190d17c4cc5eb57cea55d4b8dae41ec1c033c6f7e8a7bd1efcd526d0cc4e9037', 'Rápido y preciso, 14 idiomas (RECOMENDADO)', 504498240);
  SetModel(1, 'cstr/cohere-transcribe-2.0-GGUF', 'cohere-transcribe-2-q4_k.gguf', '1d20179c4e6a1025b88be8b688e0fd3889064d81e78ba035c5dc9d1e1a722960', 'Máxima calidad, 14 idiomas', 1251917792);
  SetModel(2, 'ggerganov/whisper.cpp', 'ggml-large-v3-turbo-q5_0.bin', '394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2', 'Más idiomas: Whisper, unos 99', 574041195);

  ModelPage := CreateInputOptionPage(wpSelectTasks, 'Modelos de transcripción',
    'Elige qué modelos descargar para pasar audio y video a texto.',
    'Opcional: si no marcas ninguno, todo lo demás funciona y podrás bajarlos luego desde la app ' +
    '(Transcribir > Modelos). Los que ya tengas no se vuelven a descargar.', False, False);
  ModelPage.Add('Todos los modelos (unos 2,3 GB)');
  for I := 0 to 2 do
  begin
    if ModelInstalled(I) then ModelPage.Add(ModelNames[I] + '   (ya instalado)')
    else ModelPage.Add(ModelNames[I] + '   (' + SizeText(ModelSizes[I]) + ')');
  end;
  // Recomendado marcado por defecto, salvo que ya esté o se pida /NOMODELS
  // (pruebas automáticas e instalaciones desatendidas sin bajar 505 MB).
  ModelPage.Values[1] := not ModelInstalled(0) and (ExpandConstant('{param:NOMODELS|0}') = '0');
  ModelPage.CheckListBox.OnClickCheck := @ModelsChanged;
  ModelPage.CheckListBox.Height := ScaleY(96);
  ModelTotal := TNewStaticText.Create(ModelPage);
  ModelTotal.Parent := ModelPage.Surface;
  ModelTotal.Top := ModelPage.CheckListBox.Top + ModelPage.CheckListBox.Height + ScaleY(8);
  ModelTotal.Font.Style := [fsBold];
  ModelAllLast := False;
  ModelsChanged(nil);
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  I: Integer;
  Free, Total: Int64;
begin
  Result := True;
  if (CurPageID = wpSelectComponents) and NothingSelected then
  begin
    MsgBox('Elige al menos uno: MXP Suite o MXP Rueda.', mbInformation, MB_OK);
    Result := False;
  end;

  if CurPageID = ModelPage.ID then
  begin
    if GetSpaceOnDisk64(ExpandConstant('{userappdata}'), Free, Total) and (Free < SelectedModelBytes + 500000000) then
    begin
      MsgBox('No hay espacio en disco para los modelos elegidos.' + #13#10 +
             'Necesitas ' + SizeText(SelectedModelBytes + 500000000) + ' y hay ' + SizeText(Free) + ' libres.', mbError, MB_OK);
      Result := False;
    end;
  end;

  if CurPageID = wpReady then
  begin
    DownloadPage.Clear;
    for I := 0 to 2 do
      if ModelPage.Values[I + 1] and not ModelInstalled(I) then
        // Inno comprueba el SHA-256: un modelo corrupto o a medias no se instala.
        DownloadPage.Add('{#HFBase}' + ModelRepos[I] + '/resolve/main/' + ModelFiles[I], ModelFiles[I], ModelShas[I]);
    if SelectedModelBytes > 0 then
    begin
      DownloadPage.Show;
      try
        try
          DownloadPage.Download;
        except
          // Los modelos son opcionales: sin red se instala igual y se bajan luego.
          MsgBox('No se pudieron descargar los modelos de transcripción:' + #13#10 + GetExceptionMessage + #13#10#13#10 +
                 'MXP Suite se instalará igualmente. Podrás descargarlos luego desde la app (Transcribir > Modelos).',
                 mbInformation, MB_OK);
        end;
      finally
        DownloadPage.Hide;
      end;
    end;
  end;
end;

function ReadSummary(Path: String): String;
var
  Lines: TArrayOfString;
  I: Integer;
begin
  Result := '';
  if not LoadStringsFromFile(Path, Lines) then
  begin
    Result := '- No se pudo comprobar la instalación (¿el antivirus bloqueó MXP Suite?)';
    exit;
  end;
  for I := 0 to GetArrayLength(Lines) - 1 do
    if (Trim(Lines[I]) <> '') and (Trim(Lines[I]) <> 'OK') then
      Result := Result + '- ' + Trim(Lines[I]) + #13#10;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  I, Code: Integer;
  Summary: String;
  Ok: Boolean;
begin
  if CurStep = ssPostInstall then
  begin
    // Modelos descargados → %APPDATA%\MXP_Downloader\models (donde los busca la app).
    ForceDirectories(ModelsDir);
    for I := 0 to 2 do
      if FileExists(ExpandConstant('{tmp}\') + ModelFiles[I]) and not ModelInstalled(I) then
        if not RenameFile(ExpandConstant('{tmp}\') + ModelFiles[I], ModelsDir + '\' + ModelFiles[I]) then
          CopyFile(ExpandConstant('{tmp}\') + ModelFiles[I], ModelsDir + '\' + ModelFiles[I], False);

    // WebView2: Windows 11 lo trae. Si falta o está roto, se instala ahora (por
    // usuario, sin admin). Lo mira la propia app: el registro a veces miente.
    // La Rueda sola no lo necesita.
    if WizardIsComponentSelected('suite') and
       (not Exec(ExpandConstant('{app}\{#AppExeName}'), '--has-webview2', '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0)) then
    begin
      WizardForm.StatusLabel.Caption := 'Instalando Microsoft Edge WebView2...';
      ExtractTemporaryFile('MicrosoftEdgeWebview2Setup.exe');
      Exec(ExpandConstant('{tmp}\MicrosoftEdgeWebview2Setup.exe'), '/silent /install', '', SW_HIDE, ewWaitUntilTerminated, Code);
      Log('WebView2: instalador de Microsoft terminado con código ' + IntToStr(Code));
    end;

    // Autoprueba real en ESTE PC antes de dar la instalación por buena.
    WizardForm.StatusLabel.Caption := 'Comprobando que todo funciona en este PC...';
    Summary := ExpandConstant('{tmp}\selftest.txt');
    repeat
      DeleteFile(Summary);
      Ok := Exec(MainExe, '--self-test --summary "' + Summary + '"', '', SW_HIDE, ewWaitUntilTerminated, Code) and (Code = 0);
      if Ok then Problems := '' else Problems := ReadSummary(Summary);
    // En silencioso no hay a quién preguntar: un intento y se informa.
    until Ok or WizardSilent or (MsgBox('Hay componentes que no funcionan en este PC:' + #13#10#13#10 + Problems + #13#10 +
                        'Si tienes antivirus, revisa si ha bloqueado algún archivo de MXP Suite.' + #13#10#13#10 +
                        '¿Reintentar?', mbError, MB_RETRYCANCEL) = IDCANCEL);
    if not Ok then
    begin
      // Sin lo esencial no se deja una app que luego falla: se deshace.
      InstallAborted := True;
      Exec(ExpandConstant('{uninstallexe}'), '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART', '', SW_HIDE, ewNoWait, Code);
    end;
  end;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if (CurPageID = wpFinished) and InstallAborted then
  begin
    WizardForm.FinishedHeadingLabel.Caption := 'La instalación no se completó';
    WizardForm.FinishedLabel.Caption := 'MXP Suite no se instaló porque esto no funciona en este PC:' + #13#10#13#10 +
      Problems + #13#10 + 'Guarda este mensaje y escríbenos en mxpsuite.tech si no sabes resolverlo.';
  end;
end;

function InstallSucceeded: Boolean;
begin
  Result := not InstallAborted;
end;

function RestartRueda: Boolean;
begin
  Result := RuedaWasRunning and not InstallAborted;
end;
