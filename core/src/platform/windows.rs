use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

use windows_sys::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows_sys::Win32::System::Diagnostics::Debug::{
    SetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOOPENFILEERRORBOX,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use winreg::RegKey;

/// Ajustes de proceso que se aplican antes que nada.
pub fn init_process() {
    // Si a un binario hijo (ffmpeg, yt-dlp, whisper) le falta una DLL, Windows
    // abre un diálogo modal que congela todo hasta que alguien pulsa Aceptar.
    // Con este modo (lo heredan los hijos) simplemente falla con un código que
    // la app sabe traducir.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX);
    }
}

/// `mxp-suite.exe --self-test` desde una terminal: que se vea la salida.
pub fn attach_parent_console() {
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn wide(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

/// Mensaje de error nativo, para cuando no hay ventana de la app que lo muestre.
pub fn fatal_message(title: &str, body: &str) {
    let (t, b) = (wide(title), wide(body));
    unsafe {
        MessageBoxW(std::ptr::null_mut(), b.as_ptr(), t.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

const WEBVIEW2_GUID: &str = "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";

/// ¿Dice el registro que WebView2 está? Rutas oficiales de Microsoft:
/// por máquina (32/64 bits) y por usuario.
fn webview2_registered() -> bool {
    let keys = [
        (HKEY_LOCAL_MACHINE, format!(r"SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{WEBVIEW2_GUID}")),
        (HKEY_LOCAL_MACHINE, format!(r"SOFTWARE\Microsoft\EdgeUpdate\Clients\{WEBVIEW2_GUID}")),
        (HKEY_CURRENT_USER, format!(r"Software\Microsoft\EdgeUpdate\Clients\{WEBVIEW2_GUID}")),
    ];
    keys.iter().any(|(root, path)| {
        let v = RegKey::predef(*root).open_subkey(path).and_then(|k| k.get_value::<String, _>("pv"));
        v.is_ok_and(|v| !v.is_empty() && v != "0.0.0.0")
    })
}

/// La versión de WebView2 que de verdad se puede abrir ahora. El registro no
/// basta: mientras Edge se actualiza dice que está, pero sus archivos no, y la
/// ventana fallaba. Si es eso, se espera a que termine (90 s como mucho).
pub fn webview2_version(probe: fn() -> Option<String>) -> Result<String, String> {
    let start = std::time::Instant::now();
    loop {
        if let Some(v) = probe() {
            return Ok(v);
        }
        if !webview2_registered() {
            return Err("no está instalado. Vuelve a ejecutar el instalador de MXP Suite: lo instala solo.".into());
        }
        if start.elapsed().as_secs() >= 90 {
            return Err("se está actualizando o está dañado. Espera unos minutos y vuelve a abrir MXP Suite; si sigue igual, reinicia el PC.".into());
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

/// (versión legible, número de build). Windows 10 1809 = build 17763.
pub fn os_version() -> (String, u32) {
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
    let Ok(key) = key else { return ("desconocida".into(), 0) };
    let build: u32 = key
        .get_value::<String, _>("CurrentBuildNumber")
        .ok()
        .and_then(|b| b.parse().ok())
        .unwrap_or(0);
    let name: String = key.get_value("ProductName").unwrap_or_default();
    let display: String = key.get_value("DisplayVersion").unwrap_or_default();
    // ProductName dice "Windows 10" también en Windows 11; el build lo desempata.
    let name = if build >= 22000 { name.replace("Windows 10", "Windows 11") } else { name };
    (format!("{name} {display} (build {build})").trim().to_string(), build)
}

/// Carpeta "Descargas" real del usuario (puede estar movida a OneDrive o a otro disco).
pub fn known_downloads_dir() -> Option<PathBuf> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};
    unsafe {
        let mut ptr: *mut u16 = std::ptr::null_mut();
        if SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut ptr) != 0 {
            return None;
        }
        let len = (0..).take_while(|&i| *ptr.add(i) != 0).count();
        let path = OsString::from_wide(std::slice::from_raw_parts(ptr, len));
        CoTaskMemFree(ptr as _);
        Some(PathBuf::from(path))
    }
}

/// Con esto, los procesos ceden el procesador a lo que estés usando. Lo activa
/// MXP Rueda, que trabaja mientras haces otra cosa.
pub static GENTLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Lanza un proceso sin abrir ventana de consola.
pub fn hide_console(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const BELOW_NORMAL: u32 = 0x4000;
    let gentle = GENTLE.load(std::sync::atomic::Ordering::Relaxed);
    cmd.creation_flags(CREATE_NO_WINDOW | if gentle { BELOW_NORMAL } else { 0 });
}

/// Traduce los códigos de salida de Windows que significan "no pudo ni arrancar".
pub fn explain_exit_code(code: i32) -> Option<&'static str> {
    match code as u32 {
        0xC000_0135 => Some("falta una DLL del sistema"),
        0xC000_007B => Some("binario de otra arquitectura (32/64 bits) o DLL dañada"),
        0xC000_001D => Some("tu procesador no soporta las instrucciones de este binario"),
        0xC000_0142 => Some("Windows no pudo inicializarlo (DLL bloqueada)"),
        0xC000_0005 => Some("se cerró por un acceso inválido a memoria"),
        _ => None,
    }
}

/// Por qué no arrancó un programa, en palabras que entienda cualquiera.
pub fn explain_spawn_error(e: &std::io::Error) -> String {
    match e.raw_os_error() {
        Some(2) | Some(3) => "no está el archivo (¿lo borró el antivirus?)".into(),
        Some(5) => "Windows no deja ejecutarlo (permisos o antivirus)".into(),
        Some(193) => "el archivo está dañado o incompleto".into(),
        Some(225) => "el antivirus lo ha bloqueado como amenaza".into(),
        Some(1260) => "una directiva de Windows impide ejecutarlo".into(),
        _ => format!("no se pudo ejecutar ({e})"),
    }
}

/// Un proceso y todos sus hijos (yt-dlp → ffmpeg). Windows los cierra juntos
/// al cancelar y también cuando la app termina, aunque termine de golpe.
pub struct ProcessGroup(isize);

impl ProcessGroup {
    pub fn adopt(child: &std::process::Child) -> Self {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::*;
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as _,
                std::mem::size_of_val(&info) as u32,
            );
            if AssignProcessToJobObject(job, child.as_raw_handle() as _) == 0 {
                tracing::warn!("No se pudo agrupar el proceso {}: {}", child.id(), std::io::Error::last_os_error());
            }
            ProcessGroup(job as isize)
        }
    }

    pub fn kill(&self) {
        unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(self.0 as _, 1);
        }
    }
}

impl Drop for ProcessGroup {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0 as _);
        }
    }
}

/// Oculta una carpeta de trabajo para no ensuciar la vista del usuario.
pub fn hide_path(p: &std::path::Path) {
    use windows_sys::Win32::Storage::FileSystem::{SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN};
    let w: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        SetFileAttributesW(w.as_ptr(), FILE_ATTRIBUTE_HIDDEN);
    }
}
