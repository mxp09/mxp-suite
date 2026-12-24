<#
  Se ejecuta DENTRO de Windows Sandbox (un Windows limpio que nunca tuvo nada).
  Instala MXP Suite en silencio, ejecuta la autoprueba y deja los resultados en
  la carpeta compartida "out". Al terminar apaga el Sandbox.

  Escenarios:
    clean    Windows limpio con internet: todo, incluidas descargas y transcripción.
    offline  Sin red: la instalación debe funcionar igual; solo falla lo que necesita red.
    accents  Instalación y descargas en carpetas con acentos, ñ y espacios.
    nowebview Windows sin WebView2 (como muchos Windows 10): lo instala él.
    upgrade  Primero la 3.2.1 (Python) con datos del usuario y encima la nueva.
    upgrade4 Primero la 4.0.0 y encima la nueva; después se desinstala.
#>
param([Parameter(Mandatory)] [string]$Scenario)

$ErrorActionPreference = "Continue"
$Desk = "C:\Users\WDAGUtilityAccount\Desktop"
$Out = "$Desk\out"
$Inst = "$Desk\installer"
New-Item -ItemType Directory -Force $Out | Out-Null
Start-Transcript "$Out\transcript.txt" | Out-Null

function Note($k, $v) { "$k = $v" | Tee-Object -FilePath "$Out\summary.txt" -Append }

Note "escenario" $Scenario
Note "windows" ((Get-CimInstance Win32_OperatingSystem).Caption + " " + [Environment]::OSVersion.Version)
# Lo que un PC "de fábrica" no trae y la 3.x daba por hecho:
Note "vcruntime140 en System32" (Test-Path "$env:SystemRoot\System32\vcruntime140.dll")
Note "vcomp140 en System32" (Test-Path "$env:SystemRoot\System32\vcomp140.dll")
Note "python en PATH" ([bool](Get-Command python -ErrorAction SilentlyContinue))

$setup = Get-ChildItem "$Inst\MXP_Downloader_Setup_v5*.exe" | Select-Object -First 1
$args = @("/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/NOMODELS=1", "/LOG=`"$Out\install.log`"")

# Windows Sandbox mezcla los archivos de WebView2 de este PC con un registro más
# viejo, y no abre: se arregla antes de empezar. (Comprobado: con ese desajuste
# el instalador se deshace entero en vez de dejar una app que no abre.)
$guid = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"
$real = Get-ChildItem "${env:ProgramFiles(x86)}\Microsoft\EdgeWebView\Application\*\EBWebView" -Directory | ForEach-Object Parent | Sort-Object { [version]$_.Name } | Select-Object -Last 1
$update = "HKLM:\SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate"
$pv = (Get-ItemProperty "$update\Clients\$guid" -ErrorAction SilentlyContinue).pv
Note "WebView2 de fábrica" "registro $pv, en disco $($real.Name)"
if ($Scenario -eq "nowebview") {
    # Un Windows 10 sin WebView2: el instalador tiene que ponerlo.
    Remove-Item "$update\Clients\$guid", "$update\ClientState\$guid" -Recurse -Force
} elseif ($real -and $pv -ne $real.Name) {
    Set-ItemProperty "$update\Clients\$guid" pv $real.Name
    Set-ItemProperty "$update\ClientState\$guid" EBWebView $real.FullName
}

$data = "$env:APPDATA\MXP_Downloader"
if ($Scenario -like "upgrade*") {
    # La versión anterior real, con un historial y ajustes de usuario que deben sobrevivir.
    $old = Get-ChildItem "$Inst\legacy\MXP_Downloader_Setup_v$(if ($Scenario -eq "upgrade4") { 4 } else { 3 })*.exe" | Select-Object -First 1
    $p = Start-Process $old.FullName -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/NOMODELS=1", "/LOG=`"$Out\install-vieja.log`"" -Wait -PassThru
    Note "instalación anterior (código)" $p.ExitCode
    New-Item -ItemType Directory -Force $data | Out-Null
    '[{"title":"Video de antes","url":"https://youtu.be/x","format":"MP4","date":"2026-10-01 10:00:00"}]' | Set-Content "$data\history.json" -Encoding UTF8
    '{"output_dir":"C:/Users/WDAGUtilityAccount/Videos","mode":"audio_only","audio_format":"FLAC"}' | Set-Content "$data\settings.json" -Encoding UTF8
}
if ($Scenario -eq "accents") {
    $dir = "$env:LOCALAPPDATA\Programs\Ñandú Programas\MXP Suite (prueba)"
    $args += "/DIR=`"$dir`""
}

$t0 = Get-Date
if ($Scenario -eq "nowebview") {
    # Sin permisos de administrador, como en un PC normal: elevado, Microsoft lo
    # instala en Archivos de programa, que en el Sandbox no se puede escribir.
    "`"$($setup.FullName)`" $($args -join ' ')`r`necho %errorlevel%> `"$Out\codigo.txt`"" | Set-Content "$env:PUBLIC\i.cmd"
    Start-Process runas.exe "/trustlevel:0x20000 `"cmd /c $env:PUBLIC\i.cmd`"" -Wait
    while (-not (Test-Path "$Out\codigo.txt") -and (Get-Date) -lt $t0.AddMinutes(8)) { Start-Sleep 2 }
    Note "instalación nueva (código, 0 = bien)" (Get-Content "$Out\codigo.txt")
} else {
    $p = Start-Process $setup.FullName -ArgumentList $args -Wait -PassThru
    Note "instalación nueva (código, 0 = bien)" $p.ExitCode
}
Note "instalación nueva (segundos)" ([int]((Get-Date) - $t0).TotalSeconds)

$key = Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{8F2A6C41-3D7E-4B92-A5C8-1E9D4F7B2A63}_is1" -ErrorAction SilentlyContinue
$app = $key.InstallLocation.TrimEnd('\')
Note "carpeta" $app
Note "versión registrada" $key.DisplayVersion
$exe = Join-Path $app "MXP Suite.exe"
Note "exe presente" (Test-Path $exe)

if ($Scenario -like "upgrade*") {
    Note "motor viejo borrado (whisper, yt-dlp.exe)" (-not (Test-Path "$app\bin\whisper") -and -not (Test-Path "$app\bin\yt-dlp.exe"))
    Note "restos 3.x borrados (_internal)" (-not (Test-Path "$app\_internal"))
    Note "exe viejo borrado" (-not (Test-Path "$app\MXP Downloader.exe"))
    Note "historial conservado" ((Get-Content "$env:APPDATA\MXP_Downloader\history.json" -Raw) -match "Video de antes")
    Note "ajustes conservados" ((Get-Content "$env:APPDATA\MXP_Downloader\settings.json" -Raw) -match "FLAC")
}

if (Test-Path $exe) {
    # Autoprueba completa (descargas y transcripción reales). En "offline" se
    # espera que fallen solo las pruebas de red.
    $full = if ($Scenario -eq "offline") { @() } else { @("--full") }
    $t0 = Get-Date
    $p = Start-Process $exe -ArgumentList (@("--self-test") + $full + @("--report", "`"$Out\selftest.json`"")) -Wait -PassThru
    Note "autoprueba (código, 0 = bien)" $p.ExitCode
    Note "autoprueba (segundos)" ([int]((Get-Date) - $t0).TotalSeconds)

    # Edge se actualiza solo recién arrancado Windows: así se ve si coincide.
    $wv = "${env:ProgramFiles(x86)}\Microsoft\EdgeWebView\Application"
    function WebView { ((Get-ChildItem $wv -Directory -ErrorAction SilentlyContinue).Name -join ", ") + " | actualizando: " + [bool](Get-Process MicrosoftEdgeUpdate, setup -ErrorAction SilentlyContinue) }
    Note "WebView2 antes de abrir" (WebView)

    # La ventana de verdad: tiene que abrir y seguir viva (WebView2, permisos…).
    $p = Start-Process $exe -PassThru
    Start-Sleep 12
    $p.Refresh()
    Note "ventana abierta tras 12 s" (-not $p.HasExited -and $p.MainWindowTitle -eq "MXP Suite")
    Note "WebView2 después de abrir" (WebView)
    Note "RAM de la app (MB)" ([int]($p.WorkingSet64 / 1MB))
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object Drawing.Bitmap $b.Width, $b.Height
    [Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
    $bmp.Save("$Out\pantalla.png")
    Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
}

if ($Scenario -eq "upgrade4") {
    # Desinstalar: se va la app y se quedan los datos y lo que no es nuestro.
    "mio" | Set-Content "$app\archivo del usuario.txt"
    $un = Get-ChildItem "$app\unins*.exe" | Select-Object -Last 1
    Start-Process $un.FullName -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART" -Wait
    Start-Sleep 5
    Note "desinstalada" (-not (Test-Path $exe) -and -not (Test-Path "$app\bin"))
    Note "archivo del usuario intacto" (Test-Path "$app\archivo del usuario.txt")
    Note "datos conservados al desinstalar" (Test-Path "$data\history.json")
}

Copy-Item "$env:APPDATA\MXP_Downloader\logs" "$Out\logs" -Recurse -ErrorAction SilentlyContinue
Stop-Transcript | Out-Null
"fin" | Set-Content "$Out\done.txt"
Stop-Computer -Force
