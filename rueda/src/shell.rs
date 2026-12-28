//! Lo que se le pide al Explorador: qué hay seleccionado, enseñar y tirar a la papelera.

use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows::core::{w, Interface, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HGLOBAL, HWND};
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::System::Registry::{RegDeleteKeyValueW, RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, IDispatch, IServiceProvider, CLSCTX_ALL};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    IFolderView, IPersistFolder2, IShellBrowser, IShellItem, IShellItemArray, IShellWindows, SHCreateItemFromIDList, SHFileOperationW, SHOpenFolderAndSelectItems, SHParseDisplayName, SID_STopLevelBrowser, StrCmpLogicalW,
    ShellWindows, FO_DELETE, SHFILEOPSTRUCTW, SIGDN_FILESYSPATH, SVGIO_SELECTION, SWC_DESKTOP, SWFO_NEEDDISPATCH,
};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, GetClassNameW, GetGUIThreadInfo, GUITHREADINFO};

pub fn wide(s: &Path) -> Vec<u16> { s.as_os_str().encode_wide().chain([0]).collect() }

/// Como ordena el Explorador: "foto 2" va antes que "foto 10".
pub fn by_name(a: &Path, b: &Path) -> std::cmp::Ordering {
    let (a, b) = (wide(a), wide(b));
    unsafe { StrCmpLogicalW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr())) }.cmp(&0)
}

fn class(h: HWND) -> String {
    let mut b = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}
fn is_desktop(h: HWND) -> bool { matches!(class(h).as_str(), "Progman" | "WorkerW") }
pub fn is_explorer(h: HWND) -> bool { is_desktop(h) || class(h) == "CabinetWClass" }

/// Lo que se ve en una ventana del Explorador.
#[derive(Debug, Default)]
pub struct View { pub files: Vec<PathBuf>, pub folder: Option<PathBuf> }

unsafe fn path_of(i: &IShellItem) -> Option<PathBuf> {
    // Lo que no es un archivo de verdad (Panel de control, un móvil…) no tiene ruta.
    let p = i.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    let r = PathBuf::from(std::ffi::OsString::from_wide(p.as_wide()));
    CoTaskMemFree(Some(p.0 as _));
    Some(r)
}

fn read(browser: &IShellBrowser) -> Result<View> {
    unsafe {
        let view: IFolderView = browser.QueryActiveShellView()?.cast()?;
        let folder = view.GetFolder::<IPersistFolder2>().and_then(|f| f.GetCurFolder()).ok().and_then(|id| {
            let item: Option<IShellItem> = SHCreateItemFromIDList(id).ok();
            CoTaskMemFree(Some(id as _));
            path_of(&item?)
        });
        let mut files = vec![];
        if view.ItemCount(SVGIO_SELECTION)? > 0 {
            let items: IShellItemArray = view.Items(SVGIO_SELECTION)?;
            for i in 0..items.GetCount()? { files.extend(path_of(&items.GetItemAt(i)?)); }
        }
        Ok(View { files, folder })
    }
}

/// Pestaña activa de esa ventana, o el escritorio.
pub fn view(h: HWND) -> Result<View> {
    unsafe {
        let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        let browser = |d: IDispatch| -> Result<IShellBrowser> { d.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser) };
        if is_desktop(h) {
            let (none, mut hw) = (VARIANT::default(), 0);
            return read(&browser(all.FindWindowSW(&none, &none, SWC_DESKTOP, &mut hw, SWFO_NEEDDISPATCH)?)?);
        }
        // La primera ShellTabWindowClass es la pestaña que se está viendo.
        let tab = FindWindowExW(Some(h), None, w!("ShellTabWindowClass"), PCWSTR::null()).unwrap_or_default();
        for i in 0..all.Count()? {
            let Ok(b) = all.Item(&VARIANT::from(i)).and_then(browser) else { continue };
            if b.GetWindow().is_ok_and(|x| x == tab || x == h) { return read(&b); }
        }
        Ok(View::default())
    }
}

/// ¿Se está escribiendo (por ejemplo, cambiando un nombre)?
pub fn typing() -> bool {
    let mut g = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    unsafe { GetGUIThreadInfo(0, &mut g).is_ok() && !g.hwndCaret.is_invalid() }
}

/// Enlace copiado, si lo hay. Solo se mira al pedir la rueda sin nada seleccionado.
pub fn copied_link() -> Option<String> {
    unsafe {
        OpenClipboard(None).ok()?;
        let text = GetClipboardData(CF_UNICODETEXT.0 as u32).ok().and_then(|h| {
            let h = HGLOBAL(h.0);
            let (p, n) = (GlobalLock(h) as *const u16, GlobalSize(h) / 2);
            if p.is_null() { return None; }
            let s = std::slice::from_raw_parts(p, n.min(4096));
            let s = String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())]);
            let _ = GlobalUnlock(h);
            Some(s)
        });
        let _ = CloseClipboard();
        text.map(|t| t.trim().to_string()).filter(|t| is_link(t))
    }
}
fn is_link(t: &str) -> bool { (t.starts_with("https://") || t.starts_with("http://")) && t.len() > 10 && !t.contains(char::is_whitespace) }

/// Abre la carpeta con los archivos marcados.
pub fn reveal(files: &[PathBuf]) -> Result<()> {
    let Some(dir) = files.first().and_then(|f| f.parent()) else { return Ok(()) };
    unsafe {
        let pidl = |p: &Path| -> Result<_> {
            let mut id = std::ptr::null_mut();
            SHParseDisplayName(PCWSTR(wide(p).as_ptr()), None, &mut id, 0, None)?;
            Ok(id)
        };
        let folder = pidl(dir)?;
        let items: Vec<_> = files.iter().filter_map(|f| pidl(f).ok()).collect();
        let list: Vec<_> = items.iter().map(|p| *p as *const _).collect();
        let r = SHOpenFolderAndSelectItems(folder, Some(&list), 0);
        for p in items.into_iter().chain([folder]) { CoTaskMemFree(Some(p as _)); }
        r
    }
}

/// Discos de red y memorias USB no tienen papelera: ahí se borraría del todo.
pub fn no_bin(files: &[PathBuf]) -> bool {
    files.iter().any(|f| {
        let s = f.to_string_lossy();
        let drive = s.strip_prefix(r"\\?\").unwrap_or(&s);
        if drive.as_bytes().get(1) != Some(&b':') { return true; }
        unsafe { GetDriveTypeW(PCWSTR(wide(Path::new(&format!("{}\\", &drive[..2]))).as_ptr())) != 3 }
    })
}

/// A la papelera o, si `forever`, borrado del todo (solo tras preguntarlo).
pub fn discard(files: &[PathBuf], forever: bool) -> bool {
    let from: Vec<u16> = files.iter().flat_map(|f| wide(f)).chain([0]).collect();
    // NOCONFIRMATION | SILENT | NOERRORUI, y ALLOWUNDO | WANTNUKEWARNING si va a la papelera
    let flags = 0x10 | 0x4 | 0x400 | if forever { 0 } else { 0x40 | 0x4000 };
    let mut op = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: PCWSTR(from.as_ptr()), fFlags: flags, ..Default::default() };
    unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() }
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
fn verb(ext: &str) -> String { format!(r"Software\Classes\SystemFileAssociations\.{ext}\shell\MXPRueda") }
fn exe() -> String { std::env::current_exe().unwrap_or_default().display().to_string() }

fn write(key: &str, name: &str, value: &str) -> bool {
    let (k, n, v) = (HSTRING::from(key), HSTRING::from(name), wide(Path::new(value)));
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &k, &n, REG_SZ.0, Some(v.as_ptr() as _), v.len() as u32 * 2) }.is_ok()
}
fn has(key: &str, name: &str) -> bool {
    unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_SZ, None, None, None) }.is_ok()
}

/// "MXP Rueda" en el clic derecho de cada tipo de archivo que sabe tratar.
pub fn in_context_menu() -> bool { has(&format!(r"{}\command", verb("mp4")), "") }
pub fn context_menu(on: bool) -> bool {
    use mxp_core::media::{AUDIO_EXT, IMAGE_EXT, VIDEO_EXT};
    [VIDEO_EXT, AUDIO_EXT, IMAGE_EXT].concat().iter().all(|ext| {
        let k = verb(ext);
        if !on { return unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(&k)) }.is_ok() || !has(&format!(r"{k}\command"), ""); }
        // "Player": con varios archivos marcados se avisa una sola vez.
        write(&k, "", "MXP Rueda…") && write(&k, "Icon", &exe()) && write(&k, "MultiSelectModel", "Player")
            && write(&format!(r"{k}\command"), "", &format!("\"{}\" --aqui", exe()))
    })
}
pub fn starts_with_windows() -> bool { has(RUN, "MXP Rueda") }
pub fn autostart(on: bool) -> bool {
    if on { return write(RUN, "MXP Rueda", &format!("\"{}\"", exe())); }
    unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN), w!("MXP Rueda")) }.is_ok()
}

/// "youtube.com" de un enlace, para saber de dónde se va a bajar.
pub fn site(link: &str) -> &str {
    let s = link.split_once("://").map_or(link, |x| x.1);
    let s = s.split(['/', '?', '#']).next().unwrap_or(s);
    let s = s.rsplit('@').next().unwrap_or(s);
    s.split(':').next().unwrap_or(s).trim_start_matches("www.")
}

#[cfg(test)]
mod tests {
    #[test]
    fn pages_go_in_natural_order() {
        let mut v: Vec<std::path::PathBuf> = ["C:\\a\\foto 10.jpg", "C:\\a\\Foto 2.jpg", "C:\\a\\foto 1.jpg"].map(Into::into).to_vec();
        v.sort_by(|a, b| super::by_name(a, b));
        assert_eq!(v.iter().map(|p| p.file_name().unwrap().to_str().unwrap()).collect::<Vec<_>>(), ["foto 1.jpg", "Foto 2.jpg", "foto 10.jpg"]);
    }

    /// Toca el registro del usuario (y lo deja como estaba): solo a mano.
    #[test]
    #[ignore]
    fn registry_round_trip() {
        assert!(!super::in_context_menu() && !super::starts_with_windows(), "ya estaba puesto: no se toca");
        let (put, there) = (super::context_menu(true), super::in_context_menu());
        let (off, gone) = (super::context_menu(false), !super::in_context_menu());
        let (run, runs) = (super::autostart(true), super::starts_with_windows());
        let (stop, stopped) = (super::autostart(false), !super::starts_with_windows());
        assert_eq!([put, there, off, gone, run, runs, stop, stopped], [true; 8]);
    }

    #[test]
    fn drives_and_sites() {
        let p = |s: &str| super::no_bin(&[s.into()]);
        assert!(p(r"\\servidor\fotos\a.jpg") && !p(r"C:\a.jpg"));
        assert_eq!(super::site("https://www.youtube.com/watch?v=1"), "youtube.com");
        assert_eq!(super::site("https://youtube.com@malo.com:8080/x"), "malo.com");
    }

    #[test]
    fn links() {
        assert!(super::is_link("https://youtu.be/abc?t=1"));
        for t in ["hola", "https://", "mira https://youtu.be/abc", "https://a.b/c d", "ftp://a.b/cdefg"] { assert!(!super::is_link(t), "{t}"); }
    }
}
