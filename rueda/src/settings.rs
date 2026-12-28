//! Lo que se puede cambiar desde el icono, y lo que ya dice Windows
//! (tamaño del texto, animaciones, contraste, lector de pantalla).

use std::ffi::c_void;
use std::sync::RwLock;

use serde::{Deserialize, Serialize};
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::Input::KeyboardAndMouse::{HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Posición en `KEYS`.
    pub key: usize,
    /// Tamaño en tanto por ciento.
    pub size: u32,
    /// Lo que dura un aviso; 0 = hasta que se cierre.
    pub seconds: u32,
    pub easy: bool,
    pub still: bool,
    /// Un menú normal de Windows en vez de la rueda.
    pub menu: bool,
    /// Preguntar antes de bajar algo de internet.
    pub ask: bool,
    /// Ya se enseñó la bienvenida.
    pub seen: bool,
}
impl Default for Settings {
    fn default() -> Self { Settings { key: 0, size: 100, seconds: 12, easy: false, still: false, menu: false, ask: true, seen: false } }
}

pub const KEYS: [(&str, HOT_KEY_MODIFIERS, u16); 3] = [
    ("Alt + Q", MOD_ALT, b'Q' as u16),
    ("Alt + W", MOD_ALT, b'W' as u16),
    ("Ctrl + Alt + Q", HOT_KEY_MODIFIERS(MOD_ALT.0 | MOD_CONTROL.0), b'Q' as u16),
];

static NOW: RwLock<Option<Settings>> = RwLock::new(None);
fn file() -> std::path::PathBuf { mxp_core::paths::app_data_dir().join("rueda.json") }

pub fn get() -> Settings {
    if let Some(s) = *NOW.read().unwrap() { return s; }
    let s = clean(mxp_core::store::read_json(&file()).unwrap_or_default());
    *NOW.write().unwrap() = Some(s);
    s
}
/// Un archivo tocado a mano no puede dejar la Rueda sin tecla o invisible.
fn clean(s: Settings) -> Settings { Settings { key: s.key.min(KEYS.len() - 1), size: s.size.clamp(75, 200), ..s } }

pub fn change(f: impl FnOnce(&mut Settings)) {
    let mut s = get();
    f(&mut s);
    *NOW.write().unwrap() = Some(s);
    if let Err(e) = mxp_core::store::write_json(&file(), &s) { tracing::warn!("No se guardaron los ajustes de la Rueda: {e}"); }
}
pub fn key() -> (&'static str, HOT_KEY_MODIFIERS, u16) { KEYS[get().key] }

fn dword(path: PCWSTR, name: PCWSTR) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    unsafe { RegGetValueW(HKEY_CURRENT_USER, path, name, RRF_RT_REG_DWORD, None, Some(&mut v as *mut _ as _), Some(&mut n)) }.is_ok().then_some(v)
}
fn system<T>(what: SYSTEM_PARAMETERS_INFO_ACTION, size: u32, v: &mut T) -> bool {
    unsafe { SystemParametersInfoW(what, size, Some(v as *mut T as *mut c_void), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) }.is_ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look { Dark, Light, Contrast }
pub fn look() -> Look {
    let mut h = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    if system(SPI_GETHIGHCONTRAST, h.cbSize, &mut h) && h.dwFlags.contains(HCF_HIGHCONTRASTON) { return Look::Contrast; }
    if dword(w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), w!("AppsUseLightTheme")) == Some(0) { Look::Dark } else { Look::Light }
}
/// Cuánto agrandar todo: lo elegido aquí por el "Tamaño del texto" de Windows.
pub fn zoom() -> f32 {
    let text = dword(w!("Software\\Microsoft\\Accessibility"), w!("TextScaleFactor")).unwrap_or(100).clamp(100, 225);
    get().size as f32 / 100.0 * text as f32 / 100.0
}
pub fn still() -> bool {
    let mut on = BOOL(1);
    get().still || system(SPI_GETCLIENTAREAANIMATION, 0, &mut on) && !on.as_bool()
}
/// Con un lector de pantalla, la rueda dibujada no se puede leer: va el menú.
pub fn menu() -> bool {
    let mut on = BOOL(0);
    get().menu || system(SPI_GETSCREENREADER, 0, &mut on) && on.as_bool() || narrator()
}
/// El Narrador no se anuncia con la señal de arriba: hay que mirar si está abierto.
fn narrator() -> bool {
    static SEEN: std::sync::Mutex<Option<(std::time::Instant, bool)>> = std::sync::Mutex::new(None);
    let mut seen = SEEN.lock().unwrap();
    if let Some((t, on)) = *seen { if t.elapsed().as_secs() < 3 { return on; } }
    let on = unsafe {
        CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).is_ok_and(|list| {
            let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let (mut more, mut found) = (Process32FirstW(list, &mut p).is_ok(), false);
            while more && !found {
                let n = p.szExeFile.iter().position(|c| *c == 0).unwrap_or(p.szExeFile.len());
                found = String::from_utf16_lossy(&p.szExeFile[..n]).eq_ignore_ascii_case("narrator.exe");
                more = Process32NextW(list, &mut p).is_ok();
            }
            let _ = CloseHandle(list);
            found
        })
    };
    *seen = Some((std::time::Instant::now(), on));
    on
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_broken_file_is_not_a_problem() {
        let s: Settings = serde_json::from_str(r#"{"key": 99, "size": 9000, "easy": true}"#).unwrap();
        let s = clean(s);
        assert_eq!((s.key, s.size, s.easy, s.seconds), (2, 200, true, 12));
    }
}
