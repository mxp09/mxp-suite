<#
.SYNOPSIS
    Compila MXP Suite y genera el instalador. Publica solo con -Publish.

.DESCRIPTION
      1. Herramientas fijadas en pins.json y verificadas (fetch-tools.ps1)
      2. App en release (Tauri, CRT estática)
      3. dist\app = MXP Suite.exe + MXP Rueda.exe + bin\ (ffmpeg, yt-dlp, gallery-dl, deno, asr) + licencias\
      4. check-deps: ningún binario puede depender de DLL ajenas a Windows
      5. Autoprueba del exe ya montado
      6. Inno Setup -> dist\installer\MXP_Downloader_Setup_vX.Y.Z.exe + SHA256SUMS.txt(.sig)
      7. (-Publish) release en GitHub
    Cualquier paso que falle detiene todo: no sale un instalador roto.
#>
[CmdletBinding()]
param([switch]$Publish, [string]$NotesFile = "")

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root
function Step($m) { Write-Host "`n==> $m" -ForegroundColor Cyan }

Step "Versión"
$Version = (Select-String -Path "src-tauri\Cargo.toml" -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
Write-Host "    $Version"

# Siempre: si ya está la versión fijada no descarga nada.
Step "Herramientas"
& "$PSScriptRoot\fetch-tools.ps1"

Step "Compilando la app (release)"
if (-not (Test-Path "node_modules\@tauri-apps\cli")) { npm install --no-audit --no-fund | Out-Host }
npx tauri build --no-bundle | Out-Host
if ($LASTEXITCODE -ne 0) { throw "La compilación falló" }

Step "Compilando MXP Rueda (release)"
cargo build --release --locked --manifest-path "rueda\Cargo.toml" | Out-Host
if ($LASTEXITCODE -ne 0) { throw "La compilación de MXP Rueda falló" }

Step "Montando dist\app"
$App = Join-Path $Root "dist\app"
Remove-Item -Recurse -Force $App -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force "$App\bin" | Out-Null
Copy-Item "src-tauri\target\release\mxp-suite.exe" "$App\MXP Suite.exe"
Copy-Item "rueda\target\release\mxp-rueda.exe" "$App\MXP Rueda.exe"
Copy-Item "vendor\bin\*" "$App\bin" -Recurse
Copy-Item "installer\licencias" "$App\licencias" -Recurse
Copy-Item "LICENSE.md" "$App\licencias\MXP-PolyForm-Shield-1.0.0.md"
Copy-Item "NOTICE" "$App\licencias\MXP-NOTICE.txt"
python "$PSScriptRoot\licenses.py" "$App\licencias\LIBRERIAS.txt"
if ($LASTEXITCODE -ne 0) { throw "No se pudieron reunir los avisos de las librerías" }

Step "Comprobando dependencias de DLL"
& "$PSScriptRoot\check-deps.ps1" -Paths $App
if ($LASTEXITCODE -ne 0) { throw "Hay binarios que fallarían en un Windows limpio" }

Step "Autoprueba de los exe montados"
$env:MXP_TOOLS_DIR = $null
foreach ($exe in "MXP Suite.exe", "MXP Rueda.exe") {
    & "$App\$exe" --self-test | Out-Host
    if ($LASTEXITCODE -ne 0) { throw "La autoprueba de $exe falló" }
}

Step "Instalador"
$Iscc = @("${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe", "$env:ProgramFiles\Inno Setup 6\ISCC.exe", "$env:LocalAppData\Programs\Inno Setup 6\ISCC.exe") |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $Iscc) { throw "No se encuentra Inno Setup 6 (winget install JRSoftware.InnoSetup)" }
# Se monta aparte y luego se mueve: un Sandbox abierto comparte dist\installer y
# bloquea lo que Inno está escribiendo ahí.
$Building = Join-Path $Root "dist\montando"
& $Iscc "/DAppVersion=$Version" "/O$Building" "installer\MXPSuite.iss" | Out-Host
if ($LASTEXITCODE -ne 0) { throw "Inno Setup falló" }
$Name = "MXP_Downloader_Setup_v$Version.exe"
$Installer = Join-Path $Root "dist\installer\$Name"
Move-Item -Force "$Building\$Name" $Installer
$Hash = (Get-FileHash -Algorithm SHA256 $Installer).Hash.ToLower()
"$Hash  $Name" | Out-File -FilePath "dist\installer\SHA256SUMS.txt" -Encoding ascii -NoNewline
Write-Host ("    {0} ({1:N1} MB)  {2}" -f $Name, ((Get-Item $Installer).Length / 1MB), $Hash)

# Firma Ed25519 de las sumas; se borra la anterior para no publicar una vieja.
$Sums = "dist\installer\SHA256SUMS.txt"
Remove-Item -Force "$Sums.sig" -ErrorAction SilentlyContinue
python "$PSScriptRoot\sign.py" sign $Sums | Out-Host
if ($LASTEXITCODE -ne 0 -or -not (Test-Path "$Sums.sig")) { throw "No se pudo firmar SHA256SUMS.txt" }

if ($Publish) {
    Step "Publicando v$Version"
    $notes = if ($NotesFile) { @("--notes-file", $NotesFile) } else { @("--notes", "MXP Suite $Version") }
    gh release create "v$Version" $Installer $Sums "$Sums.sig" --repo mxp09/mxp-suite --title "MXP Suite $Version" @notes
    if ($LASTEXITCODE -ne 0) { throw "gh release create falló" }
}
