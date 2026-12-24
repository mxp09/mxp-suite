<#
.SYNOPSIS
    Descarga y verifica las herramientas oficiales que lleva el instalador.

.DESCRIPTION
    Deja en vendor\bin (o -OutDir): yt-dlp\, deno.exe, gallery-dl.exe, ffmpeg\ y asr\.
    Versión, URL y SHA-256 de cada una salen de scripts\pins.json (se actualiza
    con scripts\pins.py --bump). Si un hash no coincide, el script falla y no
    toca lo instalado. Lo que ya está con la versión fijada no se descarga:
    <OutDir>.pins.json guarda el hash de cada archivo (queda fuera de OutDir
    para que no acabe en el instalador).
#>
[CmdletBinding()]
param([string]$OutDir = "")

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"   # Invoke-WebRequest va 10x más rápido sin barra
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12
Add-Type -AssemblyName System.IO.Compression.FileSystem

$Root = Split-Path -Parent $PSScriptRoot
if (-not $OutDir) { $OutDir = Join-Path $Root "vendor\bin" }
$Bin = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutDir).TrimEnd('\')
$Tmp = "$Bin.tmp"
$StampFile = "$Bin.pins.json"
Remove-Item -Recurse -Force $Tmp -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $Bin, $Tmp | Out-Null

$Pins = Get-Content -Raw -Encoding UTF8 (Join-Path $PSScriptRoot "pins.json") | ConvertFrom-Json
$Stamps = @{}
if (Test-Path $StampFile) {
    (Get-Content -Raw -Encoding UTF8 $StampFile | ConvertFrom-Json).PSObject.Properties |
        ForEach-Object { $Stamps[$_.Name] = $_.Value }
}

function Get-File($Url, $Dest) {
    Write-Host "  $Url"
    Invoke-WebRequest -Uri $Url -OutFile $Dest -UseBasicParsing
}

# Presente = mismo pin que la última vez y todos sus archivos sin cambios.
function Test-Present($Name, $Target) {
    $s = $Stamps[$Name]
    if (-not $s -or $s.sha256 -ne $Pins.$Name.sha256) { return $false }
    # Ni de más: una DLL colada en la carpeta también obliga a rehacerla.
    $found = @(Get-ChildItem (Join-Path $Bin $Target) -Recurse -File -ErrorAction SilentlyContinue)
    if ($found.Count -ne @($s.files.PSObject.Properties).Count) { return $false }
    foreach ($f in $s.files.PSObject.Properties) {
        $path = Join-Path $Bin $f.Name
        if (-not (Test-Path $path) -or (Get-FileHash -Algorithm SHA256 $path).Hash -ne $f.Value) { return $false }
    }
    return $true
}

# Extrae del zip las entradas que cumplan $Filter, sin sus carpetas.
function Expand-Some($Zip, $Dest, [scriptblock]$Filter) {
    $z = [IO.Compression.ZipFile]::OpenRead($Zip)
    try {
        foreach ($e in $z.Entries) {
            if (& $Filter $e) { [IO.Compression.ZipFileExtensions]::ExtractToFile($e, (Join-Path $Dest $e.Name), $true) }
        }
    } finally { $z.Dispose() }
}

# Descarga, comprueba el hash, prepara en $Tmp y solo entonces sustituye.
# $Target es el archivo o carpeta que queda en $Bin; $Build lo crea en $stage.
function Install-Tool($Name, $Target, [scriptblock]$Build) {
    $pin = $Pins.$Name
    if (-not $pin) { throw "pins.json no tiene '$Name'" }
    if (Test-Present $Name $Target) { Write-Host "$Name $($pin.version): ya está"; return }
    Write-Host "$Name $($pin.version)"
    $file = Join-Path $Tmp ($pin.url -split '/')[-1]
    Get-File $pin.url $file
    $actual = (Get-FileHash -Algorithm SHA256 $file).Hash
    if ($actual -ne $pin.sha256) { throw "SHA-256 no coincide para ${Name}: esperado $($pin.sha256), obtenido $actual" }
    $stage = Join-Path $Tmp "stage-$Name"
    New-Item -ItemType Directory -Force $stage | Out-Null
    & $Build $file $stage
    $new = Join-Path $stage $Target
    if (-not (Test-Path $new)) { throw "$Target no está en la descarga de $Name" }
    $dest = Join-Path $Bin $Target
    if (Test-Path $dest) { Remove-Item -Recurse -Force $dest }
    Move-Item $new $dest
    $files = @{}
    Get-ChildItem $dest -Recurse -File | ForEach-Object {
        $files[$_.FullName.Substring($Bin.Length + 1)] = (Get-FileHash -Algorithm SHA256 $_.FullName).Hash
    }
    $Stamps[$Name] = [pscustomobject]@{ sha256 = $pin.sha256; files = [pscustomobject]$files }
    $Stamps | ConvertTo-Json -Depth 4 | Set-Content -Encoding UTF8 $StampFile
}

# ── yt-dlp ──
# Versión "en carpeta" (yt-dlp.exe + _internal\): arranca en 1,2 s frente a los
# 2,5-3,9 s del exe único, que se descomprime en cada llamada.
Install-Tool "yt-dlp" "yt-dlp" {
    param($file, $stage)
    [IO.Compression.ZipFile]::ExtractToDirectory($file, "$stage\yt-dlp")
    if (-not (Test-Path "$stage\yt-dlp\yt-dlp.exe")) { throw "yt-dlp.exe no está en la descarga" }
}
# El exe único de antes: release.ps1 copia vendor\bin entero al instalador.
Remove-Item -Force (Join-Path $Bin "yt-dlp.exe") -ErrorAction SilentlyContinue

# ── FFmpeg (BtbN, rama estable, GPL, versión "shared") ──
# "shared": ffmpeg.exe y ffprobe.exe comparten las mismas DLL (avcodec…) en
# vez de llevar cada uno una copia: la mitad de espacio en disco.
Install-Tool "ffmpeg" "ffmpeg" {
    param($file, $stage)
    New-Item -ItemType Directory "$stage\ffmpeg" | Out-Null
    Expand-Some $file "$stage\ffmpeg" { param($e) $e.FullName -match '/bin/' -and ($e.Name -in 'ffmpeg.exe', 'ffprobe.exe' -or $e.Name -like '*.dll') }
    foreach ($exe in "ffmpeg.exe", "ffprobe.exe") {
        if (-not (Test-Path "$stage\ffmpeg\$exe")) { throw "$exe no está en la descarga de FFmpeg" }
    }
}

# ── Deno ──
Install-Tool "deno" "deno.exe" { param($file, $stage) Expand-Some $file $stage { param($e) $e.Name -eq 'deno.exe' } }

# ── gallery-dl (fotos y carruseles; GPL-2.0, programa aparte) ──
Install-Tool "gallery-dl" "gallery-dl.exe" { param($file, $stage) Copy-Item $file "$stage\gallery-dl.exe" }

# ── CrispASR (motor de transcripción: modelos de Cohere y de Whisper) ──
# Tres variantes: procesador, procesador antiguo (sin AVX2) y gráfica (Vulkan).
# Runtime de Visual C++ junto a cada una (despliegue app-local, permitido por
# Microsoft): sin esto, en un Windows limpio saldría "falta VCOMP140.DLL".
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products * -property installationPath
$redist = Get-ChildItem "$vs\VC\Redist\MSVC\*\x64" -Directory | Select-Object -Last 1
if (-not $redist) { throw "No se encuentra VC\Redist en Visual Studio Build Tools" }
New-Item -ItemType Directory -Force (Join-Path $Bin "asr") | Out-Null
foreach ($kind in "cpu", "legacy", "vulkan") {
    Install-Tool "asr-$kind" "asr\$kind" {
        param($file, $stage)
        $dir = "$stage\asr\$kind"
        New-Item -ItemType Directory -Force $dir | Out-Null
        # whisper.dll es una copia exacta de crispasr.dll que el exe no usa.
        Expand-Some $file $dir { param($e) $e.Name -and $e.Name -notin "crispasr-quantize.exe", "whisper.dll" }
        if (-not (Test-Path "$dir\crispasr.exe")) { throw "crispasr.exe no está en la descarga" }
        foreach ($dll in "CRT\msvcp140.dll", "CRT\vcruntime140.dll", "CRT\vcruntime140_1.dll", "OpenMP\vcomp140.dll") {
            Copy-Item (Join-Path $redist.FullName "Microsoft.VC143.$dll") $dir
        }
    }
}
# El motor de la 4.0: release.ps1 copia vendor\bin entero al instalador.
Remove-Item -Recurse -Force (Join-Path $Bin "whisper") -ErrorAction SilentlyContinue

# ── WebView2 (bootstrapper oficial de Microsoft, ~2 MB) ──
# Windows 11 lo trae siempre y Windows 10 casi siempre; el instalador solo lo
# usa si falta. Microsoft no publica hash: se comprueba su firma digital.
Write-Host "WebView2 bootstrapper"
$wv = Join-Path (Split-Path -Parent $Bin) "MicrosoftEdgeWebview2Setup.exe"
if (-not (Test-Path $wv)) { Get-File "https://go.microsoft.com/fwlink/p/?LinkId=2124703" $wv }
$sig = Get-AuthenticodeSignature $wv
if ($sig.Status -ne "Valid" -or $sig.SignerCertificate.Subject -notmatch "O=Microsoft Corporation") {
    Remove-Item $wv -Force
    throw "El instalador de WebView2 no tiene una firma válida de Microsoft ($($sig.Status))"
}

Remove-Item -Recurse -Force $Tmp
Write-Host ""
Get-ChildItem $Bin | ForEach-Object {
    "{0,-14} {1,8:N1} MB" -f $_.Name, ((Get-ChildItem $_.FullName -Recurse -File | Measure-Object Length -Sum).Sum / 1MB)
}
