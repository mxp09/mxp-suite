<#
  Prueba MXP Rueda DENTRO de Windows Sandbox con teclado, ratón y Explorador de
  verdad: bienvenida, Alt+Q, gesto rápido, Deshacer, foco y clic derecho.
  La llama run-in-sandbox.ps1; usa su función Note y sus variables.
#>
param([string]$App, [string]$Out)

Add-Type -TypeDefinition @"
using System; using System.Text; using System.Threading; using System.Runtime.InteropServices;
public static class R {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern int GetDpiForSystem();
  [DllImport("user32.dll")] static extern void keybd_event(byte k, byte s, uint f, UIntPtr e);
  [DllImport("user32.dll")] static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
  [DllImport("user32.dll")] static extern int GetSystemMetrics(int i);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder b, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder b, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string c, string t);
  delegate bool CB(IntPtr h, IntPtr p);
  [DllImport("user32.dll")] static extern bool EnumWindows(CB c, IntPtr p);
  public static string Class(IntPtr h) { var b = new StringBuilder(200); GetClassName(h, b, 200); return b.ToString(); }
  public static string Text(IntPtr h) { var b = new StringBuilder(900); GetWindowText(h, b, 900); return b.ToString(); }
  // El aviso: la ventana de la Rueda que no es la principal ni el fondo.
  public static IntPtr Pill() {
    IntPtr r = IntPtr.Zero;
    EnumWindows((h, p) => { if (Class(h) == "MXP_Rueda") { var t = Text(h); if (t != "MXP Rueda" && t != "MXP Rueda fondo") r = h; } return true; }, IntPtr.Zero);
    return r;
  }
  public static string PillText() { var h = Pill(); return h != IntPtr.Zero && IsWindowVisible(h) ? Text(h) : ""; }
  public static void Down(byte k) { keybd_event(k, 0, 0, UIntPtr.Zero); }
  public static void Up(byte k) { keybd_event(k, 0, 2, UIntPtr.Zero); }
  public static void Key(byte k) { Down(k); Thread.Sleep(40); Up(k); Thread.Sleep(250); }
  public static void Alt(byte k) { Down(0x12); Thread.Sleep(40); Down(k); Thread.Sleep(40); Up(k); Up(0x12); Thread.Sleep(300); }
  public static void Move(double x, double y) {
    int w = GetSystemMetrics(0), h = GetSystemMetrics(1);
    mouse_event(0x8001, (int)Math.Round(x * 65535.0 / (w - 1)), (int)Math.Round(y * 65535.0 / (h - 1)), 0, UIntPtr.Zero);
  }
  public static void Click(double x, double y) { Move(x, y); Thread.Sleep(60); mouse_event(2, 0, 0, 0, UIntPtr.Zero); Thread.Sleep(40); mouse_event(4, 0, 0, 0, UIntPtr.Zero); Thread.Sleep(200); }
  // Alt+Q mantenido y un recorrido por varios puntos (desde el centro), a "ms" por paso.
  public static void Gesture(double cx, double cy, double[] path, int steps, int ms, int wait) {
    Move(cx, cy); Thread.Sleep(150);
    Down(0x12); Thread.Sleep(30); Down(0x51); Thread.Sleep(wait);
    double x = 0, y = 0;
    for (int i = 0; i < path.Length; i += 2) {
      for (int s = 1; s <= steps; s++) { Move(cx + x + (path[i] - x) * s / steps, cy + y + (path[i + 1] - y) * s / steps); if (ms > 0) Thread.Sleep(ms); }
      x = path[i]; y = path[i + 1];
    }
    Thread.Sleep(20); Up(0x51); Up(0x12);
  }
}
"@
[R]::SetProcessDPIAware() | Out-Null
$k = [R]::GetDpiForSystem() / 96
function Until([scriptblock]$what, $seconds = 15) { $end = (Get-Date).AddSeconds($seconds); while ((Get-Date) -lt $end) { if (& $what) { return $true }; Start-Sleep -Milliseconds 150 }; $false }
function Shot($name) {
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object Drawing.Bitmap $b.Width, $b.Height
    [Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
    $bmp.Save("$Out\rueda-$name.png")
}
function RunValue { (Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -ErrorAction SilentlyContinue)."MXP Rueda" }
$verb = "HKCU:\Software\Classes\SystemFileAssociations\.mp4\shell\MXPRueda"

$wheel = "$App\MXP Rueda.exe"
$dir = "$env:USERPROFILE\Videos\Prueba ñ de la Rueda"
New-Item -ItemType Directory -Force $dir | Out-Null
& "$App\bin\ffmpeg\ffmpeg.exe" -v error -y -f lavfi -i testsrc2=s=640x360:d=6 -f lavfi -i sine=d=6 -c:v libx264 -pix_fmt yuv420p -c:a aac -shortest "$dir\clip.mp4"

# 1. Primera vez: la bienvenida pregunta; se contesta "Sí" a todo con Enter.
Start-Process $wheel
Note "Rueda: bienvenida" (Until { [R]::PillText() -like "Así se usa*" } 20)
Shot "1-bienvenida"
$hasFocus = [R]::GetForegroundWindow() -eq [R]::Pill()
Note "Rueda: la bienvenida tiene el foco" $hasFocus
if (-not $hasFocus) { [R]::SetForegroundWindow([R]::Pill()) | Out-Null; Start-Sleep 1 }
[R]::Key(0x0D); $q1 = [R]::PillText(); [R]::Key(0x0D); $q2 = [R]::PillText(); [R]::Key(0x0D); $q3 = [R]::PillText(); [R]::Key(0x0D); Start-Sleep 1
Note "Rueda: preguntas" "$q1 / $q2 / $q3"
Note "Rueda: arranca con Windows" ((RunValue) -eq "`"$wheel`"")
Note "Rueda: clic derecho puesto" (Test-Path $verb)
Start-Sleep 7

# 2. El Explorador con el video marcado.
Start-Process explorer.exe "/select,`"$dir\clip.mp4`""
$x = [IntPtr]::Zero
Until { $script:x = [R]::GetForegroundWindow(); [R]::Class($script:x) -eq "CabinetWClass" } 25 | Out-Null
Start-Sleep 3
Note "Rueda: Explorador delante" ([R]::Class([R]::GetForegroundWindow()))
Add-Type -AssemblyName System.Windows.Forms
$b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
$cx = $b.Width / 2; $cy = $b.Height / 2
function At([double]$angle, [double]$r) { $a = $angle * [math]::PI / 180; [math]::Cos($a) * $r * $k; [math]::Sin($a) * $r * $k }

# 3. Alt+Q de verdad hacia "Audio MP3" (abajo a la derecha).
[R]::Gesture($cx, $cy, [double[]](At 45 110), 12, 12, 350)
Note "Rueda: Alt+Q real saca el MP3" (Until { Test-Path "$dir\clip.mp3" } 20)
Note "Rueda: el Explorador conserva el foco" ([R]::GetForegroundWindow() -eq $x)
Until { [R]::PillText() -like "clip.mp3*" } | Out-Null
Shot "2-resultado"

# 4. Instantáneo hacia GIF: todo el recorrido cae entre dos dibujos. Solo informa:
# en una sesión remota, como el Sandbox, Windows no guarda por dónde pasó el ratón
# (GetMouseMovePointsEx da 1171), así que aquí sale la opción de esa dirección.
$gif = [double[]]((At (-90) 105) + (At (-51) 192))
[R]::Gesture($cx, $cy, $gif, 6, 0, 120)
$made = Until { Test-Path "$dir\clip.gif" } 20
Note "Rueda: (informativo) gesto instantáneo a GIF" $(if ($made) { "sí" } else { "no" })
Note "Rueda: archivos tras el gesto" ((Get-ChildItem $dir).Name -join ", ")
Until { [R]::PillText() -like "clip*KB*" -or [R]::PillText() -like "clip*MB*" } | Out-Null

# Lo mismo a la velocidad de una mano con prisa (una décima en total), hacia WEBM.
[R]::Gesture($cx, $cy, [double[]]((At (-90) 105) + (At (-129) 192)), 6, 8, 120)
$made = Until { Test-Path "$dir\clip.webm" } 40
Note "Rueda: gesto rápido de mano a WEBM" $made
Until { [R]::PillText() -like "clip.webm*" } | Out-Null

# 5. Alt+2 deshace lo último y no toca el resto.
[R]::Alt(0x32)
Note "Rueda: Alt+2 deshace" ($made -and (Until { -not (Test-Path "$dir\clip.webm") } 8) -and (Test-Path "$dir\clip.mp3") -and (Test-Path "$dir\clip.mp4"))

# 6. Cortar solo con teclado; al salir, el foco vuelve al Explorador.
[R]::Move($cx, $cy); [R]::Alt(0x51); Start-Sleep -Milliseconds 500
Shot "3-fija"
[R]::Key(0x37)
Note "Rueda: Cortar toma el foco" (Until { [R]::GetForegroundWindow() -eq [R]::Pill() -and [R]::PillText() -match "Inicio" } 10)
Start-Sleep 2
Shot "4-cortar"
1..10 | ForEach-Object { [R]::Key(0x27) }
[R]::Key(0x0D)
Note "Rueda: corte con teclado" (Until { (Get-ChildItem $dir -Filter "clip_corte*.mp4") } 20)
Note "Rueda: el foco vuelve al Explorador" ([R]::GetForegroundWindow() -eq $x)

# 7. Renombrar en el Explorador con un aviso en pantalla: las teclas son suyas.
Start-Sleep 1
[R]::Key(0x71); Start-Sleep -Milliseconds 600
foreach ($c in 0x4E, 0x55, 0x45, 0x56, 0x4F) { [R]::Key($c) }
[R]::Key(0x0D)
Note "Rueda: renombrar funciona con el aviso delante" (Until { Test-Path "$dir\nuevo.mp4" } 6)

# 8. Clic derecho: Windows ve la opción y abre la rueda.
$item = (New-Object -ComObject Shell.Application).Namespace($dir).ParseName("nuevo.mp4")
if (-not $item) { $item = (New-Object -ComObject Shell.Application).Namespace($dir).ParseName("clip.mp4") }
$found = @($item.Verbs() | Where-Object { $_.Name -like "MXP Rueda*" })
Note "Rueda: Windows ve el clic derecho" ($found.Count -gt 0)
[R]::SetForegroundWindow($x) | Out-Null; Start-Sleep -Milliseconds 500
if ($found) { $found[0].DoIt() }
$main = [R]::FindWindow("MXP_Rueda", "MXP Rueda")
Note "Rueda: el clic derecho la abre" (Until { [R]::IsWindowVisible($main) } 8)
[R]::Key(0x1B); Start-Sleep 1
Note "Rueda: Esc la cierra" (-not [R]::IsWindowVisible($main))

$p = Get-Process "MXP Rueda" -ErrorAction SilentlyContinue
Note "Rueda: procesos" @($p).Count
$cpu = $p.TotalProcessorTime.TotalMilliseconds; Start-Sleep 5; $p.Refresh()
Note "Rueda: en reposo" ("{0:N1} MB, {1:N0} ms de CPU en 5 s" -f ($p.PrivateMemorySize64 / 1MB), ($p.TotalProcessorTime.TotalMilliseconds - $cpu))
Get-Process explorer | Out-Null
