//! MXP Rueda. Vive en segundo plano y no hace nada hasta que Windows avisa de
//! que se pulsó Alt+Q con el Explorador o el escritorio delante.
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod draw;
mod job;
mod settings;
mod shell;
mod wheel;

use std::io::Write;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::System::Threading::{CreateMutexW, OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE};
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use draw::{Canvas, Pill, Trim, TRACK_SIZE, VIEW};
use job::{Failure, Job, Order};
use settings::Look;
use wheel::{Act, Key, Kind, Wheel, DEAD, FAN, REACH};

const HK_OPEN: i32 = 1;
const HK_ESC: i32 = 2;
const APP_TRAY: u32 = WM_APP + 1; // lo manda Windows a la ventana
const APP_MENU: u32 = WM_APP + 2; // y de ahí pasa a la cola
const APP_JOB: u32 = WM_APP + 3;
const APP_CLIP: u32 = WM_APP + 4;
const APP_ICON: u32 = WM_APP + 5;
const APP_FOCUS: u32 = WM_APP + 6; // cambió la ventana de delante
const APP_BUSY: u32 = WM_APP + 7; // Alt+Q la tiene otro programa
const WM_LEAVE: u32 = 0x2A3; // WM_MOUSELEAVE
const APP_TEST: u32 = WM_APP + 9; // solo con MXP_RUEDA_PRUEBA
const APP_HERE: u32 = WM_APP + 8; // clic derecho: abrir la rueda donde está el cursor
const APP_HELLO: u32 = WM_APP + 10; // se volvió a abrir el programa: enseñar cómo se usa
/// Teclas que son nuestras solo mientras hay algo que manejar con ellas.
const KEYS: [(i32, HOT_KEY_MODIFIERS, u16); 25] = {
    const N: HOT_KEY_MODIFIERS = HOT_KEY_MODIFIERS(0);
    const A: HOT_KEY_MODIFIERS = MOD_ALT;
    [
        (HK_ESC, N, VK_ESCAPE.0), (3, N, VK_RETURN.0), (4, N, VK_LEFT.0), (5, N, VK_RIGHT.0), (6, N, VK_UP.0), (7, N, VK_DOWN.0),
        (21, N, 0x31), (22, N, 0x32), (23, N, 0x33), (24, N, 0x34), (25, N, 0x35), (26, N, 0x36), (27, N, 0x37), (28, N, 0x38),
        // Los del teclado numérico.
        (31, N, 0x61), (32, N, 0x62), (33, N, 0x63), (34, N, 0x64), (35, N, 0x65), (36, N, 0x66), (37, N, 0x67), (38, N, 0x68),
        // Botones del aviso. Con Alt no chocan con lo que se escriba en el Explorador.
        (41, A, 0x31), (42, A, 0x32), (43, A, 0x33),
    ]
};
const CANVAS: f32 = (FAN + 48.0) * 2.0;

static MAIN: AtomicIsize = AtomicIsize::new(0);
static TASKBAR: AtomicU32 = AtomicU32::new(0); // el Explorador se reinició: hay que volver a poner el icono
static LISTENING: AtomicBool = AtomicBool::new(false);
fn main_window() -> HWND { HWND(MAIN.load(Relaxed) as _) }

/// Al registro de la Suite; en las pruebas, a un archivo aparte.
fn log(s: &str) {
    tracing::info!("rueda: {s}");
    if !testing() { return; }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(std::env::temp_dir().join("mxp-rueda.log")) { let _ = writeln!(f, "{s}"); }
}
fn testing() -> bool { std::env::var_os("MXP_RUEDA_PRUEBA").is_some() }

/// La tecla solo es nuestra con el Explorador o el escritorio delante; en los
/// demás programas sigue siendo suya.
fn listen(on: bool) {
    if on == LISTENING.load(Relaxed) { return; }
    unsafe {
        if on {
            match RegisterHotKey(Some(main_window()), HK_OPEN, settings::key().1 | MOD_NOREPEAT, settings::key().2 as u32) {
                Ok(_) => LISTENING.store(true, Relaxed),
                Err(e) => {
                    // Se dice una vez: si no, parecería que la Rueda no funciona.
                    static TOLD: AtomicBool = AtomicBool::new(false);
                    if !TOLD.swap(true, Relaxed) {
                        log(&format!("{} la tiene otro programa: {e}", settings::key().0));
                        post(APP_BUSY)();
                    }
                }
            }
        } else {
            let _ = UnregisterHotKey(Some(main_window()), HK_OPEN);
            LISTENING.store(false, Relaxed);
        }
    }
}
unsafe extern "system" fn on_foreground(_: HWINEVENTHOOK, _: u32, h: HWND, _: i32, _: i32, _: u32, _: u32) {
    let ours = shell::is_explorer(h);
    listen(ours);
    let _ = PostMessageW(Some(main_window()), APP_FOCUS, WPARAM(ours as usize), LPARAM(0));
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        // Nunca quitamos el foco al Explorador: perdería la selección.
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as _),
        APP_TRAY if matches!(lp.0 as u32, WM_RBUTTONUP | WM_LBUTTONUP) => { let _ = PostMessageW(Some(h), APP_MENU, WPARAM(0), LPARAM(0)); }
        m if m == TASKBAR.load(Relaxed) && m != 0 => { let _ = PostMessageW(Some(h), APP_ICON, WPARAM(0), LPARAM(0)); }
        WM_CLOSE if h == main_window() => { PostQuitMessage(0); return LRESULT(0); }
        // Windows se apaga, o el instalador necesita cambiar el programa.
        WM_ENDSESSION if wp.0 != 0 && h == main_window() => { PostQuitMessage(0); return LRESULT(0); }
        // Alt+F4 en una pregunta es "déjalo", no cerrar el programa.
        WM_CLOSE => { let _ = PostMessageW(Some(h), WM_KEYDOWN, WPARAM(VK_ESCAPE.0 as usize), LPARAM(0)); return LRESULT(0); }
        _ => {}
    }
    DefWindowProcW(h, m, wp, lp)
}

struct Open { wheel: Wheel, order: Order, origin: POINT, start: POINT, /// Ya se señaló algo: al soltar la tecla se ejecuta (o se cancela, si volviste al centro).
    aimed: bool, sticky: bool }

/// Un pedido terminado.
struct Past { order: Order, made: Vec<PathBuf>, failed: Vec<Failure>, left: Vec<PathBuf>, before: u64, after: u64 }

/// Para qué está el aviso en pantalla.
enum Role {
    Nothing,
    Note,
    /// Paso de la bienvenida; `true` si es la primera vez y sigue con las preguntas.
    Welcome(u8, bool),
    Working,
    /// Lo hecho, lo que quita "Deshacer" y lo que se puede reintentar.
    Done { made: Vec<PathBuf>, last: Vec<PathBuf>, retry: Vec<Order> },
    /// Falta un modelo de transcripción: se pregunta antes de bajar 500 MB.
    AskModel(Order),
    /// Antes de bajar algo de internet se dice de dónde.
    AskLink(Order),
    /// Donde no hay papelera, deshacer es borrar del todo.
    AskDelete(Vec<PathBuf>),
    Trim { order: Order, clip: Arc<Clip>, held: Option<usize>, last: usize, want: Sender<f64>, _stop: Stop },
}
impl Role {
    /// Espera una respuesta: no se tapa con otro aviso ni se va solo.
    fn asks(&self) -> bool { matches!(self, Role::AskModel(_) | Role::AskLink(_) | Role::AskDelete(_) | Role::Trim { .. }) }
    /// Se maneja con el teclado como cualquier ventana.
    fn focuses(&self) -> bool { self.asks() || matches!(self, Role::Welcome(..)) }
    fn fades(&self) -> bool { matches!(self, Role::Note | Role::Done { .. }) }
}
/// Al cerrar el recorte se deja de preparar su tira.
struct Stop(mxp_core::proc::Cancel);
impl Drop for Stop { fn drop(&mut self) { self.0.cancel(); } }
/// Lo que se va sabiendo del archivo que se corta.
#[derive(Default)]
struct Clip { seconds: Mutex<Option<std::result::Result<(f64, bool), String>>>, image: Mutex<Option<(Vec<u8>, u32, u32)>>, view: Mutex<Option<(Vec<u8>, u32, u32)>> }

struct App {
    hwnd: HWND,
    pill_wnd: HWND,
    catcher: HWND,
    canvas: Option<Canvas>,
    open: Option<Open>,
    pill: Option<Pill>,
    pill_canvas: Option<Canvas>,
    /// Botón del aviso sobre el que se pulsó: solo cuenta si se suelta en el mismo.
    /// `Some(None)`: en el aviso, pero fuera de los botones.
    down: Option<Option<usize>>,
    /// Teclas de `KEYS` que tenemos cogidas ahora.
    taken: Vec<i32>,
    role: Role,
    at: POINT,
    job: Option<Arc<Job>>,
    /// Lo que se hará cuando acabe de bajar el modelo.
    after_model: Option<Order>,
    queue: VecDeque<Order>,
    /// Terminado y aún sin enseñar.
    fresh: Vec<Past>,
    /// Lo último que se hizo, para poder deshacerlo desde el icono.
    history: VecDeque<(String, Vec<PathBuf>)>,
    last: Instant,
    /// Paso de la bienvenida que quedó a medias por enseñar otra cosa.
    hello: Option<u8>,
    /// Quién tenía el foco antes de una pregunta: se le devuelve al acabar.
    back: HWND,
    /// Último clic que solo enseñó variantes: un doble clic no debe ejecutar nada.
    clicked: Instant,
    /// Hasta cuándo se ha seguido el ratón.
    seen: Seen,
    /// Cursor y tecla de mentira para las pruebas automáticas.
    test: Option<(i32, i32, bool)>,
}

/// Zona útil de la pantalla y escala para que quepa algo de tamaño `need`.
fn monitor(p: POINT, need: (f32, f32)) -> (RECT, f32) {
    unsafe {
        let m = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(m, &mut i);
        let (mut x, mut y) = (96, 96);
        let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        let (dpi, w) = (x as f32 / 96.0, i.rcWork);
        // Más grande si se pidió, pero siempre que quepa entera.
        let most = ((w.right - w.left) as f32 / need.0).min((w.bottom - w.top) as f32 / need.1);
        (w, (dpi * settings::zoom()).min(most.max(dpi * 0.75)))
    }
}
/// Hasta dónde se ha seguido el ratón: la hora y, si ya se leyó alguno, el punto.
type Seen = (u32, Option<POINT>);
/// Los puntos por los que pasó el ratón después de `after`, en orden. Windows los
/// guarda aunque entre dos dibujos hayan pasado varios: un gesto rápido no pierde ninguno.
fn trail(now: POINT, after: Seen) -> Vec<(POINT, u32)> {
    let mut all = [MOUSEMOVEPOINT::default(); 64];
    let at = MOUSEMOVEPOINT { x: now.x & 0xffff, y: now.y & 0xffff, ..Default::default() };
    let n = unsafe { GetMouseMovePointsEx(size_of::<MOUSEMOVEPOINT>() as u32, &at, &mut all, GMMP_USE_DISPLAY_POINTS) };
    follow(&all[..n.max(0) as usize], after)
}
/// Vienen del más nuevo al más viejo, y lo que está a la izquierda o encima de
/// la pantalla principal (negativo), sumado a 65536.
/// Varios puntos seguidos pueden llevar la misma hora: los de la hora de `after`
/// cuentan hasta llegar al último que ya se leyó.
fn follow(points: &[MOUSEMOVEPOINT], (after, last): Seen) -> Vec<(POINT, u32)> {
    let c = |v: i32| if v > 32767 { v - 65536 } else { v };
    let mut l: Vec<_> = points.iter().map(|p| (POINT { x: c(p.x), y: c(p.y) }, p.time)).take_while(|(p, t)| match t.wrapping_sub(after) as i32 {
        0 => last.is_some_and(|l| l != *p),
        d => d > 0,
    }).collect();
    l.reverse();
    l
}
/// Dónde estaba el ratón en `tick`, si se ha movido después. Vale el último punto
/// anterior por viejo que sea: puede llevar un rato quieto.
fn place_at(trail: &[(POINT, u32)], tick: u32) -> Option<POINT> {
    let before = |t: u32| t.wrapping_sub(tick) as i32 <= 0;
    if before(trail.last()?.1) { return None; }
    trail.iter().rev().find(|p| before(p.1)).or(trail.first()).map(|p| p.0)
}
/// Al soltar Alt después de un atajo, el Explorador cree que querías abrir sus menús.
fn quiet_alt() {
    let key = |f| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(0xE8), dwFlags: f, ..Default::default() } } };
    unsafe { SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32); }
}
const WHEEL: (f32, f32) = (REACH * 2.0, REACH * 2.0);
fn clamp(p: POINT, r: RECT, mx: i32, my: i32) -> POINT {
    let c = |v: i32, a: i32, b: i32| if a > b { (a + b) / 2 } else { v.clamp(a, b) };
    POINT { x: c(p.x, r.left + mx, r.right - mx), y: c(p.y, r.top + my, r.bottom - my) }
}
fn mb(b: u64) -> String { if b < 1_048_576 { format!("{} KB", b.div_ceil(1024)) } else { format!("{:.1} MB", b as f64 / 1_048_576.0).replace('.', ",") } }

fn post(msg: u32) -> impl Fn() + Send + 'static {
    let h = MAIN.load(Relaxed);
    move || unsafe { let _ = PostMessageW(Some(HWND(h as _)), msg, WPARAM(0), LPARAM(0)); }
}

/// Acorta por el medio: el principio y la extensión se ven siempre.
fn short(s: &str, most: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    if c.len() <= most { return s.into(); }
    let tail = most / 3;
    format!("{}…{}", c[..most - tail - 1].iter().collect::<String>(), c[c.len() - tail..].iter().collect::<String>())
}
/// El nombre si es uno; si son más, cuántos.
fn several(l: &[PathBuf]) -> String { if let [f] = l { short(&name(f), 40) } else { format!("{} archivos", l.len()) } }
fn name(f: &std::path::Path) -> String { f.file_name().unwrap_or_default().to_string_lossy().into_owned() }

/// Lo que hay delante: archivos marcados, o un enlace copiado si no hay ninguno.
fn target() -> std::result::Result<(Kind, String, Order), (&'static str, &'static str)> {
    let (view, link) = match std::env::var("MXP_RUEDA_PRUEBA") {
        Ok(v) if v.starts_with("http") => (shell::View { files: vec![], folder: std::env::var_os("MXP_RUEDA_CARPETA").map(PathBuf::from) }, Some(v)),
        Ok(v) => (shell::View { files: std::env::split_paths(&v).collect(), folder: None }, None),
        Err(_) => {
            let v = shell::view(unsafe { GetForegroundWindow() }).unwrap_or_else(|e| { log(&format!("No se pudo leer la selección: {e}")); Default::default() });
            let l = if v.files.is_empty() { shell::copied_link() } else { None };
            (v, l)
        }
    };
    let action = wheel::menu(Kind::Mixed, 1, false)[0].subs[0]; // se cambia al soltar
    let all = view.files.len();
    let skipped = view.files.iter().filter(|f| mxp_core::media::media_type(f).is_none()).map(|f| name(f)).collect();
    let order = Order { action, files: wheel::usable(view.files), link, folder: view.folder, range: None, skipped };
    if let Some(l) = &order.link { return Ok((Kind::Link, format!("De {}", shell::site(l)), order)); }
    if all == 0 { return Err(("Selecciona un archivo primero", "O copia el enlace de un video")); }
    let kind = wheel::kind(&order.files).ok_or(("Con esto no puedo trabajar", "Solo con videos, audios e imágenes"))?;
    let title = match order.files.len() {
        // Un Word entre los videos no estorba: se trabaja con el resto y se dice.
        n if n < all => format!("{n} de {all} archivos"),
        1 => name(&order.files[0]),
        n => format!("{n} archivos"),
    };
    Ok((kind, title, order))
}

fn png(o: &Order) -> bool { o.files.iter().any(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("png"))) }

fn open_suite() -> bool {
    let here = mxp_core::paths::install_dir();
    let usual = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Programs").join("MXP Downloader"));
    [Some(here), usual].into_iter().flatten().map(|d| d.join("MXP Suite.exe")).find(|p| p.is_file()).is_some_and(|p| std::process::Command::new(p).spawn().is_ok())
}

fn welcome_pill(step: u8, first: bool) -> Pill {
    let (title, detail, buttons) = match step {
        1 => ("¿Que esté lista al encender el PC?", "Si no, tendrás que abrirla tú cada vez.".into(), vec!["Ahora no", "Sí"]),
        2 => ("¿Cómo la prefieres?", "Puedes tener pocas opciones con letra grande, o todas. Se cambia cuando quieras.".into(), vec!["Pocas y grandes", "Todas"]),
        3 => ("¿Añadirla también al clic derecho?", "En Windows 11 sale dentro de \"Mostrar más opciones\".".into(), vec!["Ahora no", "Sí"]),
        _ => ("Así se usa MXP Rueda", format!("1. Marca un video, un audio o una foto en una carpeta.\n2. Mantén {}, mueve el ratón a una opción y suelta.\n3. ¿Te arrepientes? Vuelve al centro o pulsa Esc.\nCon un toque corto se queda fija: clic o un número.\n¿Copiaste el enlace de un video? Púlsala sin marcar nada.\nEn los avisos, Alt + número pulsa ese botón.", settings::key().0), vec![if first { "Siguiente" } else { "Entendido" }]),
    };
    let focus = Some(buttons.len() - 1);
    Pill { title: title.into(), detail, buttons, focus, ..Default::default() }
}
/// Nombre de la ventana: es lo que lee un lector de pantalla al llegar a ella.
fn title(h: HWND, s: &str) { unsafe { let _ = SetWindowTextW(h, &HSTRING::from(s)); } }

impl App {
    fn cursor(&self) -> POINT {
        if let Some((x, y, _)) = self.test { return POINT { x, y }; }
        let mut p = POINT::default();
        unsafe { let _ = GetCursorPos(&mut p); }
        p
    }
    fn held(&self) -> bool { self.test.map_or_else(|| unsafe { GetAsyncKeyState(settings::key().2 as i32) < 0 }, |t| t.2) }

    // ── La rueda ──

    /// `fixed`: desde el clic derecho no hay tecla que mantener, así que sale fija.
    fn open(&mut self, tick: u32, fixed: bool) {
        let asked = Instant::now();
        let queued = unsafe { GetTickCount() }.wrapping_sub(tick);
        if self.open.as_ref().is_some_and(|o| !o.wheel.closing) { return self.close(); }
        if self.test.is_none() && !fixed {
            if shell::typing() { return; }
            quiet_alt();
        }
        let mut start = self.cursor();
        self.seen = (tick, None);
        // El centro es donde estaba el ratón al pulsar, aunque ya se haya movido.
        if self.test.is_none() && !fixed { if let Some(p) = place_at(&trail(start, (tick.wrapping_sub(1 << 30), None)), tick) { start = p; } }
        let found = target();
        let read = asked.elapsed();
        let (kind, title, order) = match found {
            Ok(x) => x,
            Err((t, d)) => {
                // Un recorte o una pregunta a medias no se tapan con un aviso.
                if self.role.asks() { return; }
                if self.pill.is_none() { self.at = start; }
                return self.note(t, d, 5000);
            }
        };
        let items = wheel::menu(kind, order.files.len(), settings::get().easy);
        if settings::menu() { return self.native(items, &title, order, start); }
        let (work, scale) = monitor(start, WHEEL);
        let m = (REACH * scale) as i32;
        let origin = clamp(start, work, m, m);
        self.canvas = Canvas::new((CANVAS, CANVAS), scale, settings::look()).inspect_err(|e| log(&format!("No se puede dibujar: {e}"))).ok();
        if self.canvas.is_none() { return; }
        let mut wheel = Wheel::new(items, title);
        (wheel.still, wheel.keys, wheel.webp) = (settings::still(), fixed, png(&order));
        wheel.tell = order.link.is_some() || !order.skipped.is_empty();
        self.open = Some(Open { wheel, order, origin, start, aimed: false, sticky: fixed });
        unsafe {
            let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
            if self.test.is_none() { let _ = SetWindowPos(self.catcher, Some(HWND_TOPMOST), x, y, GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN), SWP_NOACTIVATE | SWP_SHOWWINDOW); }
        }
        self.keys();
        self.last = Instant::now();
        self.frame(true);
        show(self.hwnd);
        log(&format!("abrir: aviso de Windows {queued} ms + selección {:.1} ms + primer dibujo {:.1} ms = {:.1} ms", read.as_secs_f64() * 1e3, (asked.elapsed() - read).as_secs_f64() * 1e3, asked.elapsed().as_secs_f64() * 1e3 + queued as f64));
    }

    /// Las mismas opciones en un menú de Windows: teclado y lector de pantalla ya funcionan en él.
    fn native(&mut self, items: Vec<wheel::Item>, title: &str, order: Order, at: POINT) {
        let front = unsafe { GetForegroundWindow() };
        let mut menu = Menu::new();
        menu.gray(title);
        for (i, it) in items.iter().enumerate() {
            if let [one] = it.subs { menu.item(100 * (i + 1), &one.told(png(&order)), false); } else {
                let mut sub = Menu::new();
                for (j, s) in it.subs.iter().enumerate() { sub.item(100 * (i + 1) + j, &s.told(png(&order)), false); }
                menu.sub(it.name, sub);
            }
        }
        let id = menu.ask(self.catcher, at);
        unsafe { let _ = SetForegroundWindow(front); }
        if let Some(act) = (id >= 100).then(|| items[id / 100 - 1].subs[id % 100]) { self.launch(Order { action: act, ..order }, at); }
        self.catch_up();
    }

    /// Coge las teclas que hacen falta ahora mismo y suelta las demás.
    fn keys(&mut self) {
        let want = |id: i32| match (&self.open, &self.role) {
            (Some(o), _) if !o.wheel.closing => id == HK_ESC || o.sticky && id < 40,
            // Fuera del Explorador no cogemos ninguna tecla.
            (_, Role::Working | Role::Done { .. }) if shell::is_explorer(unsafe { GetForegroundWindow() }) => id > 40 && self.pill.as_ref().is_some_and(|p| id as usize - 41 < p.buttons.len()),
            _ => false,
        };
        let list: Vec<i32> = KEYS.iter().map(|k| k.0).filter(|id| want(*id)).collect();
        if list == self.taken { return; }
        unsafe {
            for id in &self.taken { let _ = UnregisterHotKey(Some(self.hwnd), *id); }
            for (id, mods, key) in KEYS.iter().filter(|k| list.contains(&k.0)) { let _ = RegisterHotKey(Some(self.hwnd), *id, *mods, *key as u32); }
        }
        self.taken = list;
    }

    fn key(&mut self, id: i32) {
        if self.open.as_ref().is_some_and(|o| !o.wheel.closing) {
            let Some(o) = &mut self.open else { return };
            let k = match id {
                3 => match o.wheel.current() { Some(_) => return self.commit(), None => Key::Level },
                4 => Key::Left,
                5 => Key::Right,
                6 | 7 => Key::Level,
                21..=28 => Key::Num(id as usize - 21),
                31..=36 => Key::Num(id as usize - 31),
                _ => return self.close(),
            };
            if o.wheel.key(k) { self.commit(); }
            return;
        }
        if (41..=43).contains(&id) {
            quiet_alt();
            self.press(id as usize - 41);
        }
    }

    /// Tecla en un aviso con el foco: aquí no se le quita nada a ningún programa.
    fn typed(&mut self, k: u16, again: bool) {
        let n = self.pill.as_ref().map_or(0, |p| p.buttons.len());
        if n == 0 {
            // Aún leyendo el archivo (un disco de red dormido tarda): se puede dejar.
            if k == VK_ESCAPE.0 && !again { self.settle(); }
            return;
        }
        let trim = matches!(self.role, Role::Trim { .. });
        let down = |v: VIRTUAL_KEY| unsafe { GetKeyState(v.0 as i32) } < 0;
        let step = if down(VK_CONTROL) { 10.0 } else if down(VK_SHIFT) { 1.0 } else { 0.1 };
        let k = VIRTUAL_KEY(k);
        match k {
            // Una tecla que ya venía pulsada de antes no contesta a nada.
            VK_ESCAPE | VK_RETURN | VK_SPACE if again => {}
            VK_ESCAPE if matches!(self.role, Role::Welcome(..)) => { self.hello = None; self.settle(); }
            VK_ESCAPE => self.press(0),
            VK_RETURN | VK_SPACE => { let i = self.pill.as_ref().and_then(|p| p.focus).unwrap_or(0); self.press(i); }
            VK_LEFT if trim => self.nudge(-step),
            VK_RIGHT if trim => self.nudge(step),
            VK_UP | VK_DOWN if trim => {
                if let Role::Trim { last, .. } = &mut self.role { *last = 1 - *last; }
                self.nudge(0.0);
            }
            VK_TAB | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN => {
                let back = matches!(k, VK_LEFT | VK_UP) || k == VK_TAB && down(VK_SHIFT);
                if let Some(p) = &mut self.pill { p.focus = Some((p.focus.unwrap_or(0) + if back { n - 1 } else { 1 }) % n); }
                self.paint_pill();
            }
            _ => {}
        }
    }

    /// Da el foco al aviso si espera respuesta y lo devuelve cuando ya no.
    fn focus(&mut self) {
        unsafe {
            let front = GetForegroundWindow();
            if self.role.focuses() {
                if front != self.pill_wnd {
                    if front != self.catcher && front != self.hwnd { self.back = front; }
                    let _ = SetForegroundWindow(self.pill_wnd);
                }
            } else if front == self.pill_wnd && !self.back.is_invalid() {
                let _ = SetForegroundWindow(std::mem::take(&mut self.back));
            }
        }
    }

    /// Un clic lejos de la rueda es "déjalo", no la opción que quede en esa dirección.
    fn click(&mut self) {
        let p = self.cursor();
        let (Some(o), Some(c)) = (&mut self.open, &self.canvas) else { return };
        let (x, y) = ((p.x - o.origin.x) as f32 / c.scale, (p.y - o.origin.y) as f32 / c.scale);
        if x.hypot(y) > REACH { return self.close(); }
        // El segundo clic de un doble clic no cuenta.
        if o.wheel.pinned && self.clicked.elapsed().as_millis() < 400 { return; }
        if o.wheel.click(x, y) { return self.commit(); }
        self.clicked = Instant::now();
    }

    fn close(&mut self) {
        let Some(o) = self.open.as_mut().filter(|o| !o.wheel.closing) else { return };
        o.wheel.close();
        unsafe { let _ = ShowWindow(self.catcher, SW_HIDE); }
        self.keys();
    }

    fn frame(&mut self, force: bool) {
        let (cursor, held) = (self.cursor(), self.held());
        let dt = self.last.elapsed().as_secs_f32().min(0.033);
        self.last = Instant::now();
        let (Some(o), Some(c)) = (&mut self.open, &mut self.canvas) else { return };
        // Si la rueda se apartó del borde, el gesto cuenta desde donde se pulsó.
        let from = if o.sticky { o.origin } else { o.start };
        let (x, y) = ((cursor.x - from.x) as f32 / c.scale, (cursor.y - from.y) as f32 / c.scale);
        o.aimed |= x.hypot(y) >= DEAD;
        if self.test.is_none() && !o.sticky && !o.wheel.closing {
            // Todo el recorrido desde el último dibujo, no solo dónde está ahora.
            for (p, t) in trail(cursor, self.seen) {
                self.seen = (t, Some(p));
                let (x, y) = ((p.x - from.x) as f32 / c.scale, (p.y - from.y) as f32 / c.scale);
                o.aimed |= x.hypot(y) >= DEAD;
                o.wheel.aim(x, y);
            }
        }
        o.wheel.aim(x, y);
        if o.wheel.step(dt) || force {
            if let Err(e) = c.wheel(&o.wheel).and_then(|_| c.present(self.hwnd, o.origin.x, o.origin.y, o.wheel.show.v * 1.3)) { log(&format!("dibujo: {e}")); }
        }
        if o.wheel.gone() {
            // Todo lo que se dibuja se tira al cerrar: en reposo no queda nada en memoria.
            (self.open, self.canvas) = (None, None);
            unsafe { let _ = ShowWindow(self.hwnd, SW_HIDE); }
        } else if !o.sticky && !o.wheel.closing && !held {
            if o.aimed { self.commit(); } else {
                // Soltar sin haber señalado nada la deja fija, sin prisas.
                (o.sticky, o.wheel.keys) = (true, true);
                self.keys();
                self.frame(true);
            }
        }
    }

    fn commit(&mut self) {
        let Some(o) = &self.open else { return };
        let (act, order, at) = (o.wheel.current(), o.order.clone(), o.origin);
        self.close();
        if let Some(action) = act { self.launch(Order { action, ..order }, at); }
    }

    fn launch(&mut self, order: Order, at: POINT) {
        // Con algo en marcha, el aviso se queda donde ya está.
        if self.job.is_none() || self.pill.is_none() { self.at = at; }
        match order.action.act {
            Act::Suite => if !open_suite() { self.note("No se encuentra MXP Suite", "Instálala desde mxpsuite.tech", 6000); },
            Act::Cut => self.trim(order),
            _ if order.link.is_some() && settings::get().ask => {
                let site = shell::site(order.link.as_deref().unwrap_or_default()).to_string();
                self.set_pill(Role::AskLink(order), Pill { title: "¿Bajar esto de internet?".into(), detail: format!("Viene de {}", short(&site, 40)), buttons: vec!["No", "Sí, bajar"], focus: Some(1), ..Default::default() });
            }
            _ => self.begin(order),
        }
    }
    fn begin(&mut self, order: Order) {
        // Si ya se está bajando, el pedido espera su turno en la cola.
        if self.after_model.is_none() && job::needs_model(order.action.act) {
            return self.set_pill(Role::AskModel(order), Pill { title: "Para esto hace falta bajar algo antes".into(), detail: "Es el programa que entiende la voz. Se baja una sola vez y ocupa 505 MB.".into(), buttons: vec!["Ahora no", "Descargar"], focus: Some(1), ..Default::default() });
        }
        self.enqueue(order);
    }

    // ── Trabajos ──

    fn enqueue(&mut self, o: Order) {
        self.queue.push_back(o);
        if self.job.is_none() { self.next(); } else { self.working(); }
    }
    fn next(&mut self) {
        let Some(o) = self.queue.pop_front() else { return };
        self.job = Some(job::start(o, post(APP_JOB)));
        self.working();
    }

    /// Vacía la cola, pero recuerda qué se quedó sin hacer.
    fn drop_queue(&mut self) {
        for order in std::mem::take(&mut self.queue) { self.fresh.push(Past { left: order.files.clone(), order, made: vec![], failed: vec![], before: 0, after: 0 }); }
    }

    /// Pone (o repinta) el aviso de lo que está en marcha.
    fn working(&mut self) {
        let Some(j) = &self.job else { return };
        let (q, message) = { let s = j.state.lock().unwrap(); (s.progress as f32, s.message.trim().to_string()) };
        let name = if self.after_model.is_some() { "Bajando el programa de voz" } else { j.order.action.name };
        let percent = if q > 0.0 { format!("{:.0} %  ", q * 100.0) } else { String::new() };
        let n = self.queue.len();
        let (title, detail, buttons) = if n == 0 {
            (format!("{percent}{name}{}{message}", if message.is_empty() { "" } else { " · " }), String::new(), vec!["Cancelar"])
        } else {
            let left = if n == 1 { "queda 1 pedido más".into() } else { format!("quedan {n} pedidos más") };
            (format!("{percent}{name}"), if message.is_empty() { left } else { format!("{}  ·  {left}", short(&message, 30)) }, vec!["Cancelar este", "Cancelar todo"])
        };
        if let (Role::Working, Some(p)) = (&self.role, &mut self.pill) {
            let same = p.buttons.len() == buttons.len();
            (p.title, p.detail, p.progress, p.buttons) = (title, detail, Some(q), buttons);
            if same { self.paint_pill(); } else { self.down = None; self.refit(); self.keys(); }
            return self.surface();
        }
        self.set_pill(Role::Working, Pill { title, detail, progress: Some(q), buttons, alt: true, ..Default::default() });
    }

    fn job_changed(&mut self) {
        let Some(j) = self.job.clone() else { return };
        let done = j.state.lock().unwrap().done.take();
        let Some(r) = done else {
            if matches!(self.role, Role::Working) { self.working(); }
            return;
        };
        self.job = None;
        let past = Past { order: j.order.clone(), made: r.made, failed: r.failed, left: r.left, before: r.before, after: r.after };
        if let Some(o) = self.after_model.take() {
            // Falle o se cancele, lo que esperaba en la cola sigue adelante.
            if past.failed.is_empty() && !j.cancel.is_set() { self.queue.push_front(o); }
            if !past.failed.is_empty() && !j.cancel.is_set() { self.fresh.push(past); }
        } else {
            for f in &past.made { log(&format!("hecho: {}", f.display())); }
            for e in &past.failed { log(&format!("fallo: {}: {}", e.name(), e.why)); }
            if !past.made.is_empty() {
                let what = several(&past.made);
                self.history.push_front((format!("{}: {what}", past.order.action.name), past.made.clone()));
                self.history.truncate(8);
            }
            if !past.made.is_empty() || !past.failed.is_empty() || !past.left.is_empty() { self.fresh.push(past); }
        }
        if !self.queue.is_empty() {
            self.job = self.queue.pop_front().map(|o| job::start(o, post(APP_JOB)));
            if matches!(self.role, Role::Working) { self.working(); }
            return;
        }
        // Mientras se elige un corte no se tapa la tira: el resultado sale al cerrarla.
        if self.role.asks() { return; }
        if j.cancel.is_set() && self.fresh.iter().all(|p| p.made.is_empty() && p.failed.is_empty()) {
            self.fresh.clear();
            return self.note("Cancelado", "No se llegó a hacer ningún archivo", 4000);
        }
        self.finish();
    }

    /// Enseña cómo acabó todo lo que se pidió.
    fn finish(&mut self) {
        let all = std::mem::take(&mut self.fresh);
        let made: Vec<PathBuf> = all.iter().flat_map(|p| p.made.clone()).collect();
        let failed: Vec<&Failure> = all.iter().flat_map(|p| &p.failed).collect();
        if made.is_empty() && failed.is_empty() { return self.clear_pill(); }
        // Lo que falló o quedó sin hacer, con la misma acción.
        let retry: Vec<Order> = all.iter().filter_map(|p| {
            let files: Vec<PathBuf> = p.failed.iter().filter_map(|f| f.file.clone()).chain(p.left.clone()).collect();
            let again = !files.is_empty() || p.order.link.is_some() && !p.failed.is_empty();
            again.then(|| Order { files, skipped: vec![], ..p.order.clone() })
        }).collect();
        let left: Vec<String> = all.iter().flat_map(|p| &p.left).map(|f| name(f)).collect();
        let mut skipped: Vec<String> = all.iter().flat_map(|p| p.order.skipped.clone()).collect();
        skipped.sort();
        skipped.dedup();
        let last = all.iter().rev().find(|p| !p.made.is_empty()).map(|p| p.made.clone()).unwrap_or_default();
        let title = match (made.len(), failed.len()) {
            (n, m) if !left.is_empty() => format!("Cancelado: {n} de {} hechos", n + m + left.len()),
            (0, 1) if failed[0].file.is_some() => format!("No se pudo: {}", short(&failed[0].name(), 34)),
            (0, 1) => "No se pudo hacer".into(),
            (0, n) => format!("No se pudo con {n} archivos"),
            (1, 0) => short(&name(&made[0]), 21),
            (n, 0) => format!("{n} archivos listos"),
            (n, m) => format!("{n} {}, {m} no se {}", if n == 1 { "listo" } else { "listos" }, if m == 1 { "pudo" } else { "pudieron" }),
        };
        let mut detail = if failed.is_empty() {
            let (before, after) = all.iter().fold((0, 0), |a, p| (a.0 + p.before, a.1 + p.after));
            let size = if before > 0 { format!("{} → {}", mb(before), mb(after)) } else { mb(made.iter().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum()) };
            let folder = made[0].parent().map(name).filter(|n| !n.is_empty());
            let same = made.iter().all(|f| f.parent() == made[0].parent());
            match folder { Some(f) if same => format!("{size}  ·  en {}", short(&f, 21usize.saturating_sub(size.chars().count()).max(8))), _ => size }
        } else {
            let mut lines: Vec<String> = failed.iter().take(2).map(|f| if f.file.is_some() && (failed.len() > 1 || !made.is_empty()) { format!("{}: {}", short(&f.name(), 28), short(&f.why, 120)) } else { short(&f.why, 160) }).collect();
            if failed.len() > 2 { lines.push(format!("Y también: {}", short(&failed[2..].iter().map(|f| f.name()).collect::<Vec<_>>().join(", "), 90))); }
            lines.join("\n")
        };
        let some = |l: &[String]| short(&l.join(", "), 80);
        if !left.is_empty() { detail += &format!("\nSin hacer: {}", some(&left)); }
        if !skipped.is_empty() { detail += &format!("\nSe dejó fuera: {}", some(&skipped)); }
        let mut buttons = match (made.is_empty(), all.iter().filter(|p| !p.made.is_empty()).count()) { (true, _) => vec!["Cerrar"], (_, 1) => vec!["Mostrar", "Deshacer"], _ => vec!["Mostrar", "Deshacer lo último"] };
        if !retry.is_empty() { buttons.push(if left.is_empty() { "Reintentar" } else { "Continuar" }); }
        let slow = !failed.is_empty() || !left.is_empty() || !skipped.is_empty();
        self.set_pill(Role::Done { made, last, retry }, Pill { title, detail, buttons, alt: true, ..Default::default() });
        self.fade(if slow { 2 } else { 1 });
    }

    /// Deshace de verdad: a la papelera, o preguntando si no la hay.
    fn undo(&mut self, files: Vec<PathBuf>) {
        let files: Vec<PathBuf> = files.into_iter().filter(|f| f.exists()).collect();
        let what = match files.as_slice() { [] => return self.note("No hay nada que deshacer", "Ese archivo ya no está", 4000), l => several(l) };
        if shell::no_bin(&files) {
            return self.set_pill(Role::AskDelete(files), Pill { title: "Aquí no hay papelera".into(), detail: format!("Se borraría del todo: {what}. Tu archivo original no se toca."), buttons: vec!["Dejarlo", "Borrar"], focus: Some(0), ..Default::default() });
        }
        self.discard(files, false, &what);
    }
    fn discard(&mut self, files: Vec<PathBuf>, forever: bool, what: &str) {
        if shell::discard(&files, forever) {
            self.history.retain(|h| h.1 != files);
            self.note(if forever { "Borrado" } else { "Enviado a la papelera" }, what, 4000);
        } else { self.note("No se pudo deshacer", "El archivo puede estar abierto en otro programa", 8000); }
    }

    // ── Cortar ──

    fn trim(&mut self, order: Order) {
        let (clip, stop) = (Arc::new(Clip::default()), mxp_core::proc::Cancel::default());
        let halt = stop.clone();
        let (c, f, tell) = (clip.clone(), order.files[0].clone(), post(APP_CLIP));
        let (want, asked) = std::sync::mpsc::channel::<f64>();
        let size = |s: (f32, f32), k: f32| ((s.0 * k) as u32, (s.1 * k) as u32);
        std::thread::spawn(move || {
            use mxp_core::media::extra::{duration, still, strip_preview};
            let s = duration(&f).and_then(|s| if s.0 > 0.2 { Ok(s) } else { Err("Es demasiado corto para cortarlo.".into()) });
            let video = matches!(s, Ok((_, true)));
            let ok = s.is_ok();
            *c.seconds.lock().unwrap() = Some(s);
            tell();
            if !ok { return; }
            let (w, h) = size(TRACK_SIZE, 1.5);
            match strip_preview(&f, w, h, &halt) {
                Ok(px) => { *c.image.lock().unwrap() = Some((px, w, h)); tell(); }
                Err(e) => tracing::warn!("Sin tira para cortar: {e}"),
            }
            // Fotograma del asa: siempre el último pedido; los de en medio se saltan.
            while let (true, Ok(mut t)) = (video, asked.recv()) {
                while let Ok(n) = asked.try_recv() { t = n; }
                let (w, h) = size(VIEW, 1.0);
                if let Ok(px) = still(&f, t, w, h, &halt) { *c.view.lock().unwrap() = Some((px, w, h)); tell(); }
            }
        });
        let title = short(&name(&order.files[0]), 44);
        self.set_pill(Role::Trim { order, clip, held: None, last: 0, want, _stop: Stop(stop) }, Pill { title, detail: "Leyendo el archivo…".into(), ..Default::default() });
    }

    fn clip_changed(&mut self) {
        let Role::Trim { clip, order, .. } = &self.role else { return };
        let (clip, file) = (clip.clone(), name(&order.files[0]));
        let Some(mut p) = self.pill.take() else { return };
        let first = p.trim.is_none();
        if first {
            match clip.seconds.lock().unwrap().clone() {
                Some(Ok((s, video))) => {
                    p.trim = Some(Trim { seconds: s, range: [0.0, s], video, ..Default::default() });
                    (p.title, p.buttons, p.focus) = (format!("Arrastra las asas o usa ← →  ·  {}", short(&file, 22)), vec!["Cancelar", "Cortar"], Some(1));
                    if settings::menu() { announce(&format!("Cortar {}", short(&file, 40)), "Flechas izquierda y derecha: mover una décima; con Mayús, un segundo; con Control, diez. Arriba y abajo: cambiar entre inicio y final. Enter corta. Escape cancela."); }
                }
                Some(Err(e)) => { self.pill = Some(p); return self.note("No se puede cortar", &e, 8000); }
                None => {}
            }
        }
        if let Some(t) = &mut p.trim {
            if let Some(i) = clip.image.lock().unwrap().take() { t.image = Some(i); }
            if let Some(i) = clip.view.lock().unwrap().take() { t.view = Some(i); }
        }
        self.pill = Some(p);
        if first { self.nudge(0.0); self.refit(); } else { self.paint_pill(); }
    }

    /// Mueve el asa que se tocó por última vez y pide su fotograma.
    fn nudge(&mut self, by: f64) {
        let (Role::Trim { last, want, .. }, Some(t)) = (&self.role, self.pill.as_mut().and_then(|p| p.trim.as_mut())) else { return };
        if by != 0.0 { t.set(*last, t.range[*last] + by); }
        t.active = *last;
        title(self.pill_wnd, &format!("{} {}", if *last == 0 { "Inicio" } else { "Final" }, draw::clock(t.range[*last])));
        // El final exacto ya no tiene imagen: se enseña la anterior.
        let _ = want.send(t.range[*last].min(t.seconds - 0.1).max(0.0));
        self.paint_pill();
    }

    // ── El aviso ──

    fn note(&mut self, title: &str, detail: &str, ms: u32) {
        self.set_pill(Role::Note, Pill { title: title.into(), detail: detail.into(), ..Default::default() });
        self.timer(ms);
    }
    /// Cómo se usa; la primera vez sigue con tres preguntas.
    fn welcome(&mut self, step: u8, first: bool) {
        let step = match step { 1 if shell::starts_with_windows() => 2, s => s };
        self.hello = first.then_some(step);
        if step > 3 || step == 3 && shell::in_context_menu() {
            self.hello = None;
            return self.note("Todo listo", "Los ajustes están en el icono junto al reloj", 6000);
        }
        let (work, _) = monitor(self.cursor(), WHEEL);
        self.at = POINT { x: (work.left + work.right) / 2, y: work.bottom - 160 };
        self.set_pill(Role::Welcome(step, first), welcome_pill(step, first));
    }
    fn answer(&mut self, step: u8, yes: bool) {
        match (step, yes) {
            (1, true) if !shell::autostart(true) => log("no se pudo activar el arranque con Windows"),
            (2, false) => settings::change(|s| (s.easy, s.size, s.seconds) = (true, 130, 30)),
            (2, true) => settings::change(|s| s.easy = false),
            (3, true) if !shell::context_menu(true) => log("no se pudo añadir el clic derecho"),
            _ => {}
        }
    }
    fn timer(&self, ms: u32) { unsafe { SetTimer(Some(self.hwnd), 1, ms, None); } }
    /// Tiempo elegido en los ajustes; con 0 se queda hasta que se cierre.
    fn fade(&self, times: u32) { let s = settings::get().seconds; if s > 0 { self.timer(s * 1000 * times); } }
    fn set_pill(&mut self, role: Role, p: Pill) {
        unsafe { let _ = KillTimer(Some(self.hwnd), 1); }
        if settings::menu() && !matches!(role, Role::Trim { .. }) {
            let hint = if role.asks() && !p.buttons.is_empty() { format!("{} Enter: {}. Esc: {}.", p.detail, p.buttons[p.focus.unwrap_or(0)], p.buttons[0]) } else if p.alt { format!("{} {}", p.detail, p.buttons.iter().enumerate().map(|(i, b)| format!("Alt+{}: {b}.", i + 1)).collect::<Vec<_>>().join(" ")) } else { p.detail.clone() };
            announce(&p.title, &hint);
        }
        title(self.pill_wnd, &format!("{}. {}", p.title, p.detail.replace('\n', " ")));
        (self.role, self.pill, self.down) = (role, Some(p), None);
        self.refit();
        self.keys();
        self.focus();
    }
    /// Ajusta el lienzo al tamaño del aviso y lo mantiene dentro de la pantalla.
    fn refit(&mut self) {
        let Some(p) = &self.pill else { return };
        let size = p.canvas();
        let (work, scale) = monitor(self.at, size);
        self.at = clamp(self.at, work, (size.0 / 2.0 * scale) as i32 + 8, (size.1 / 2.0 * scale) as i32 + 4);
        let fits = self.pill_canvas.as_ref().is_some_and(|c| c.scale == scale && c.h == (size.1 * scale).ceil() as i32);
        if !fits { self.pill_canvas = Canvas::new(size, scale, settings::look()).inspect_err(|e| log(&format!("aviso: {e}"))).ok(); }
        self.paint_pill();
        if fullscreen(self.at) { unsafe { let _ = ShowWindow(self.pill_wnd, SW_HIDE); } } else { show(self.pill_wnd); }
    }
    /// Sobre un juego o un video a pantalla completa no se pinta nada; al salir,
    /// el aviso vuelve con su tiempo entero.
    fn surface(&self) {
        if self.pill.is_none() { return; }
        let hide = fullscreen(self.at);
        if hide != unsafe { IsWindowVisible(self.pill_wnd) }.as_bool() { return; }
        if hide { unsafe { let _ = ShowWindow(self.pill_wnd, SW_HIDE); } } else {
            show(self.pill_wnd);
            if self.role.fades() { self.fade(1); }
        }
    }
    /// Se acabó el tiempo del aviso, salvo que no se haya visto o tengas el ratón encima.
    fn timeout(&mut self) {
        // Un aviso de tiempo atrasado no cierra lo que se abrió después.
        if !self.role.fades() { return; }
        let mut p = POINT::default();
        let over = unsafe { let _ = GetCursorPos(&mut p); WindowFromPoint(p) == self.pill_wnd };
        if self.pill.is_some() && !unsafe { IsWindowVisible(self.pill_wnd) }.as_bool() { return self.surface(); }
        if !over { self.settle(); }
    }
    fn paint_pill(&mut self) {
        if let (Some(p), Some(c)) = (&self.pill, &mut self.pill_canvas) {
            if let Err(e) = c.pill(p).and_then(|_| c.present(self.pill_wnd, self.at.x, self.at.y, 1.0)) { log(&format!("aviso: {e}")); }
        }
    }
    fn clear_pill(&mut self) {
        self.role = Role::Nothing;
        self.focus();
        unsafe { let _ = KillTimer(Some(self.hwnd), 1); let _ = ShowWindow(self.pill_wnd, SW_HIDE); }
        (self.pill, self.pill_canvas) = (None, None);
        self.keys();
    }
    /// Quita el aviso; si queda algo en marcha o sin enseñar, lo pone.
    fn settle(&mut self) {
        if self.job.is_some() {
            self.role = Role::Nothing;
            self.working();
        } else if !self.fresh.is_empty() {
            self.finish();
        } else if let Some(step) = self.hello {
            self.welcome(step, true);
        } else {
            self.clear_pill();
        }
    }

    fn press(&mut self, i: usize) {
        let label = self.pill.as_ref().and_then(|p| p.buttons.get(i)).copied().unwrap_or_default();
        match std::mem::replace(&mut self.role, Role::Nothing) {
            Role::Working => {
                self.role = Role::Working;
                if i == 1 { self.drop_queue(); }
                if let Some(j) = &self.job { j.cancel.cancel(); }
            }
            Role::Done { made, last, retry } => {
                self.clear_pill();
                match label {
                    "Mostrar" => if let Err(e) = shell::reveal(&made) { log(&format!("Mostrar: {e}")); },
                    "Reintentar" | "Continuar" => for o in retry { self.enqueue(o); },
                    "Deshacer" | "Deshacer lo último" => self.undo(last),
                    _ => {}
                }
            }
            Role::Welcome(step, first) => {
                if !first { self.settle(); } else {
                    self.answer(step, i == 1);
                    self.welcome(step + 1, true);
                }
            }
            Role::AskModel(o) if i == 1 && self.job.is_none() => {
                self.job = Some(job::get_model(o.clone(), post(APP_JOB)));
                self.after_model = Some(o);
                self.settle();
            }
            Role::AskModel(_) if i == 1 => self.note("Espera a que termine lo que está en marcha", "Y vuelve a pedirlo", 5000),
            Role::AskLink(o) if i == 1 => { self.clear_pill(); self.begin(o); }
            Role::AskDelete(f) if i == 1 => { let what = several(&f); self.discard(f, true, &what); }
            Role::Trim { mut order, .. } if i == 1 => {
                order.range = self.pill.as_ref().and_then(|p| p.trim.as_ref()).map(|t| t.range);
                self.clear_pill();
                self.enqueue(order);
            }
            _ => self.settle(),
        }
        self.catch_up();
    }

    /// Los menús y la papelera tienen su propio bucle de mensajes y se comen los
    /// nuestros: si un trabajo acabó mientras tanto, la cola se quedaría parada.
    fn catch_up(&self) {
        if self.job.as_ref().is_some_and(|j| j.state.lock().unwrap().done.is_some()) { post(APP_JOB)(); }
        if matches!(self.role, Role::Trim { .. }) { post(APP_CLIP)(); }
    }

    fn mouse(&mut self, m: u32, x: i32, y: i32) {
        let Some((p, c)) = self.pill.as_mut().zip(self.pill_canvas.as_ref()) else { return };
        let (x, y) = (x as f32 / c.scale, y as f32 / c.scale);
        let hit = p.hit(x, y);
        let bare = p.buttons.is_empty();
        let click = match m {
            WM_LBUTTONDOWN => { self.down = Some(hit); false }
            WM_LBUTTONUP => self.down.take() == Some(hit),
            _ => {
                let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.pill_wnd, dwHoverTime: 0 };
                unsafe { let _ = TrackMouseEvent(&mut t); }
                false
            }
        };
        // Al tocar una pregunta, las teclas vuelven a ser suyas.
        if m == WM_LBUTTONDOWN && self.role.focuses() { unsafe { let _ = SetForegroundWindow(self.pill_wnd); } }
        let mut paint = p.hover != hit;
        p.hover = hit;
        let mut moved = false;
        if let (Role::Trim { held, last, .. }, Some(t)) = (&mut self.role, &mut p.trim) {
            match m {
                WM_LBUTTONDOWN => if let Some(i) = t.grab(x, y) { (*held, *last) = (Some(i), i); unsafe { SetCapture(self.pill_wnd); } },
                WM_LBUTTONUP if held.is_some() => { *held = None; unsafe { let _ = ReleaseCapture(); } return self.nudge(0.0); }
                _ => {}
            }
            if let Some(i) = *held { t.drag(i, x); moved = true; }
        }
        if moved { return self.nudge(0.0); }
        if std::mem::take(&mut paint) { self.paint_pill(); }
        match hit {
            Some(i) if click => self.press(i),
            // Un clic en el aviso lo cierra: hace falta si se eligió que no se vaya solo.
            None if click && (bare || self.role.fades()) => self.settle(),
            _ => {}
        }
    }

    // ── El icono ──

    fn right_click(&mut self, on: bool) {
        match (shell::context_menu(on), on) {
            (true, true) => self.note("Añadido al clic derecho", "En Windows 11 está dentro de \"Mostrar más opciones\"", 8000),
            (true, false) => self.note("Quitado del clic derecho", "", 4000),
            _ => self.note("Windows no lo permitió", "Prueba otra vez desde el icono de la Rueda", 6000),
        }
    }

    fn tray_menu(&mut self) {
        let s = settings::get();
        let mut m = Menu::new();
        m.gray(&format!("MXP Rueda · {} en el Explorador", s_key(s.key)));
        m.item(1, "Cómo se usa", false);
        if self.job.is_some() { m.item(2, "Cancelar lo que está en marcha", false); }
        if !self.history.is_empty() {
            let mut u = Menu::new();
            for (i, h) in self.history.iter().enumerate() { u.item(100 + i, &h.0, false); }
            m.item(5, "Mostrar lo último", false);
            m.sub("Deshacer", u);
        }
        m.line();
        m.item(10, "Modo sencillo (menos opciones, más claras)", s.easy);
        let mut u = Menu::new();
        for (i, k) in settings::KEYS.iter().enumerate() { u.item(200 + i, k.0, s.key == i); }
        m.sub("Tecla", u);
        let mut u = Menu::new();
        for (i, (n, v)) in SIZES.iter().enumerate() { u.item(210 + i, n, s.size == *v); }
        m.sub("Tamaño", u);
        let mut u = Menu::new();
        for (i, (n, v)) in TIMES.iter().enumerate() { u.item(220 + i, n, s.seconds == *v); }
        m.sub("Los avisos duran", u);
        m.item(15, "Preguntar antes de descargar", s.ask);
        m.item(11, "Sin animaciones", s.still);
        m.item(12, "Menú de Windows en vez de la rueda", s.menu);
        m.line();
        let (click, auto) = (shell::in_context_menu(), shell::starts_with_windows());
        m.item(13, "Clic derecho en el Explorador", click);
        m.item(14, "Abrir con Windows", auto);
        m.line();
        m.item(3, "Abrir MXP Suite", false);
        m.item(4, "Salir", false);
        let id = m.ask(self.catcher, self.cursor());
        self.command(id, click, auto);
        self.catch_up();
    }

    fn command(&mut self, id: usize, click: bool, auto: bool) {
        let p = self.cursor();
        if self.pill.is_none() { self.at = p; }
        match id {
            1 => self.welcome(0, false),
            2 => { self.drop_queue(); if let Some(j) = &self.job { j.cancel.cancel(); } }
            3 => if !open_suite() { self.note("No se encuentra MXP Suite", "Instálala desde mxpsuite.tech", 6000); },
            4 => unsafe { PostQuitMessage(0) },
            5 => if let Some(h) = self.history.front() { if let Err(e) = shell::reveal(&h.1) { log(&format!("Mostrar: {e}")); } },
            15 => settings::change(|s| s.ask = !s.ask),
            10 => settings::change(|s| s.easy = !s.easy),
            11 => settings::change(|s| s.still = !s.still),
            12 => settings::change(|s| s.menu = !s.menu),
            13 => self.right_click(!click),
            14 => if !shell::autostart(!auto) { self.note("Windows no lo permitió", "Prueba otra vez", 5000); },
            100..=107 => if let Some(h) = self.history.get(id - 100) { let f = h.1.clone(); self.undo(f); },
            200..=202 => {
                listen(false);
                settings::change(|s| s.key = id - 200);
                listen(shell::is_explorer(unsafe { GetForegroundWindow() }));
                tray(false);
                tray(true);
            }
            210..=212 => settings::change(|s| s.size = SIZES[id - 210].1),
            220..=223 => settings::change(|s| s.seconds = TIMES[id - 220].1),
            _ => {}
        }
    }

    fn handle(&mut self, m: &MSG) {
        let (x, y) = ((m.lParam.0 & 0xffff) as i16 as i32, ((m.lParam.0 >> 16) & 0xffff) as i16 as i32);
        match m.message {
            WM_HOTKEY if m.wParam.0 as i32 == HK_OPEN => self.open(m.time, false),
            WM_HOTKEY => self.key(m.wParam.0 as i32),
            WM_MOUSEMOVE | WM_LBUTTONUP | WM_LBUTTONDOWN if m.hwnd == self.pill_wnd => self.mouse(m.message, x, y),
            // La rueda del ratón afina el asa de décima en décima.
            WM_MOUSEWHEEL if m.hwnd == self.pill_wnd => self.nudge(0.1 * (((m.wParam.0 >> 16) as u16 as i16) as f64 / 120.0)),
            WM_KEYDOWN if m.hwnd == self.pill_wnd => self.typed(m.wParam.0 as u16, m.lParam.0 & (1 << 30) != 0),
            WM_LEAVE if m.hwnd == self.pill_wnd => { if let Some(p) = &mut self.pill { p.hover = None; } self.paint_pill(); }
            WM_LBUTTONDOWN if self.open.as_ref().is_some_and(|o| o.sticky && !o.wheel.closing) => self.click(),
            // Al soltar, no al pulsar: si no, el Explorador recibiría el resto del clic y abriría su menú.
            WM_RBUTTONUP if self.open.is_some() => self.close(),
            WM_TIMER if m.hwnd == self.hwnd => self.timeout(),
            APP_FOCUS => {
                if m.wParam.0 == 0 { self.close(); }
                self.keys();
                self.surface();
            }
            APP_BUSY => {
                self.at = self.cursor();
                self.note(&format!("{} la usa otro programa", settings::key().0), "Elige otra tecla con clic derecho en el icono de MXP Rueda, junto al reloj.", 15000);
            }
            APP_HERE => self.open(m.time, true),
            APP_HELLO => self.welcome(0, false),
            APP_JOB => self.job_changed(),
            APP_CLIP => self.clip_changed(),
            APP_MENU => self.tray_menu(),
            APP_ICON => tray(true),
            APP_TEST if testing() => {
                let w = m.wParam.0;
                if w & 32 != 0 { if let Some(t) = self.pill.as_mut().and_then(|p| p.trim.as_mut()) { t.set(0, x as f64 / 10.0); t.set(1, y as f64 / 10.0); } return self.paint_pill(); }
                if w & 64 != 0 { return self.command(x as usize, false, false); }
                self.test = Some((x, y, w & 1 != 0));
                if w & 2 != 0 { self.open(m.time, false); }
                if w & 4 != 0 { self.press((w >> 3) & 3); }
            }
            _ => unsafe { let _ = TranslateMessage(m); DispatchMessageW(m); },
        }
    }
}

const SIZES: [(&str, u32); 3] = [("Normal", 100), ("Grande", 130), ("Muy grande", 160)];
const TIMES: [(&str, u32); 4] = [("6 segundos", 6), ("12 segundos", 12), ("30 segundos", 30), ("Hasta que los cierre", 0)];
fn s_key(i: usize) -> &'static str { settings::KEYS[i].0 }

/// Un menú normal de Windows.
struct Menu(HMENU);
impl Menu {
    fn new() -> Self { Menu(unsafe { CreatePopupMenu() }.unwrap_or_default()) }
    fn add(&mut self, flags: MENU_ITEM_FLAGS, id: usize, text: &str) {
        // En un menú, "&" subraya la letra siguiente en vez de verse.
        unsafe { let _ = AppendMenuW(self.0, flags, id, &HSTRING::from(text.replace('&', "&&"))); }
    }
    fn gray(&mut self, text: &str) { self.add(MF_STRING | MF_GRAYED, 0, text); }
    fn item(&mut self, id: usize, text: &str, on: bool) { self.add(if on { MF_STRING | MF_CHECKED } else { MF_STRING }, id, text); }
    fn line(&mut self) { self.add(MF_SEPARATOR, 0, ""); }
    fn sub(&mut self, text: &str, m: Menu) {
        self.add(MF_POPUP, m.0 .0 as usize, text);
        std::mem::forget(m); // desde aquí lo borra el menú que lo contiene
    }
    fn ask(self, owner: HWND, at: POINT) -> usize {
        unsafe {
            let _ = SetForegroundWindow(owner);
            TrackPopupMenu(self.0, TPM_RETURNCMD | TPM_NONOTIFY, at.x, at.y, None, owner, None).0 as usize
        }
    }
}
impl Drop for Menu { fn drop(&mut self) { unsafe { let _ = DestroyMenu(self.0); } } }

/// ¿Hay delante un juego, un video o una presentación a pantalla completa?
fn fullscreen(at: POINT) -> bool {
    unsafe {
        let h = GetForegroundWindow();
        if h.is_invalid() || shell::is_explorer(h) || GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0 { return false; }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut r = RECT::default();
        let ok = GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut i).as_bool() && GetWindowRect(h, &mut r).is_ok();
        let s = i.rcMonitor;
        ok && pid != std::process::id() && r.left <= s.left && r.top <= s.top && r.right >= s.right && r.bottom >= s.bottom
    }
}

fn show(h: HWND) { unsafe { let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW); } }

/// El icono de MXP en el tamaño más cercano al que pide Windows.
fn icon() -> Option<HICON> {
    const ICO: &[u8] = include_bytes!("../../src-tauri/icons/icon.ico");
    let want = unsafe { GetSystemMetrics(SM_CXSMICON) };
    let n = u16::from_le_bytes([ICO[4], ICO[5]]) as usize;
    let side = |e: &[u8]| if e[0] == 0 { 256 } else { e[0] as i32 };
    let e = ICO[6..].chunks(16).take(n).min_by_key(|e| { let s = side(e); if s >= want { s - want } else { 1000 - s } })?;
    let num = |i: usize| u32::from_le_bytes([e[i], e[i + 1], e[i + 2], e[i + 3]]) as usize;
    unsafe { CreateIconFromResourceEx(ICO.get(num(12)..num(12) + num(8))?, true, 0x30000, want, want, LR_DEFAULTCOLOR).ok() }
}
fn tray(on: bool) {
    unsafe {
        let mut t = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: main_window(), uID: 1, uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP, uCallbackMessage: APP_TRAY, ..Default::default() };
        if on { t.hIcon = icon().or_else(|| LoadIconW(None, IDI_APPLICATION).ok()).unwrap_or_default(); }
        for (d, s) in t.szTip.iter_mut().zip(format!("MXP Rueda · {}", settings::key().0).encode_utf16()) { *d = s; }
        let _ = Shell_NotifyIconW(if on { NIM_ADD } else { NIM_DELETE }, &t);
        if on { let _ = DestroyIcon(t.hIcon); }
    }
}

/// Notificación de Windows: la leen en voz alta los lectores de pantalla.
fn announce(title: &str, detail: &str) {
    let mut t = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: main_window(), uID: 1, uFlags: NIF_INFO, ..Default::default() };
    for (d, s) in t.szInfoTitle.iter_mut().take(63).zip(title.encode_utf16()) { *d = s; }
    for (d, s) in t.szInfo.iter_mut().take(255).zip(if detail.is_empty() { " " } else { detail }.encode_utf16()) { *d = s; }
    unsafe { let _ = Shell_NotifyIconW(NIM_MODIFY, &t); }
}

fn run(here: bool) -> Result<()> {
    unsafe {
        mxp_core::platform::init_process();
        mxp_core::platform::GENTLE.store(true, Relaxed);
        let _log = mxp_core::logs::init();
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _one = CreateMutexW(None, false, w!("Local\\MXP_Rueda"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            // Ya está en marcha: se le pasa el recado a la que hay.
            if let Ok(h) = FindWindowW(w!("MXP_Rueda"), w!("MXP Rueda")) { let _ = PostMessageW(Some(h), if here { APP_HERE } else { APP_HELLO }, WPARAM(0), LPARAM(0)); }
            return Ok(());
        }

        let inst: HINSTANCE = GetModuleHandleW(PCWSTR::null())?.into();
        let class = w!("MXP_Rueda");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst, lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() });
        let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let make = |name| CreateWindowExW(ex, class, name, WS_POPUP, 0, 0, 0, 0, None, None, Some(inst), None);
        let (hwnd, pill_wnd, catcher) = (make(w!("MXP Rueda"))?, make(w!("MXP Rueda aviso"))?, make(w!("MXP Rueda fondo"))?);
        // Casi invisible, pero recoge los clics para que no cambien tu selección.
        SetLayeredWindowAttributes(catcher, COLORREF(0), 1, LWA_ALPHA)?;
        MAIN.store(hwnd.0 as isize, Relaxed);

        TASKBAR.store(RegisterWindowMessageW(w!("TaskbarCreated")), Relaxed);
        tray(true);

        SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, None, Some(on_foreground), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
        listen(shell::is_explorer(GetForegroundWindow()));

        let mut app = App {
            hwnd, pill_wnd, catcher, canvas: None, open: None, pill: None, pill_canvas: None, down: None, taken: vec![], role: Role::Nothing, at: POINT::default(),
            job: None, after_model: None, queue: VecDeque::new(), fresh: vec![], history: VecDeque::new(), last: Instant::now(), hello: None, back: HWND::default(), clicked: Instant::now(), seen: (0, None), test: None,
        };
        if here { post(APP_HERE)(); }
        if !settings::get().seen && (!testing() || std::env::var_os("MXP_RUEDA_BIENVENIDA").is_some()) {
            settings::change(|s| s.seen = true); // una sola vez, se conteste o no
            app.welcome(0, true);
        }
        let mut m = MSG::default();
        'all: loop {
            // Con la rueda abierta, un dibujo por refresco de pantalla. Si no, a dormir.
            if app.open.is_some() {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    if m.message == WM_QUIT { break 'all; }
                    app.handle(&m);
                }
                app.frame(false);
                if DwmFlush().is_err() { std::thread::sleep(std::time::Duration::from_millis(8)); }
            } else {
                if GetMessageW(&mut m, None, 0, 0).0 <= 0 { break; }
                app.handle(&m);
            }
        }
        if let Some(j) = &app.job {
            // Un momento para que el motor borre lo que tenía a medias.
            j.cancel.cancel();
            for _ in 0..30 { if j.state.lock().unwrap().done.is_some() { break; } std::thread::sleep(std::time::Duration::from_millis(100)); }
        }
        tray(false);
        Ok(())
    }
}

/// `--fotos carpeta`: pinta los estados principales en archivos, sin ventanas.
fn photos(dir: &str) -> Result<()> {
    use wheel::Kind::*;
    let path = |n: &str| format!("{dir}\\{n}.bmp");
    let back = |l: Look| if l == Look::Dark { 0x191919 } else { 0xffffff };
    let look = |l: bool| if l { Look::Light } else { Look::Dark };
    let easy = std::cell::Cell::new(false);
    let shot = |name: &str, k, title: &str, to: &[(f32, f32)], light: bool| -> Result<()> {
        let mut c = Canvas::new((CANVAS, CANVAS), 1.0, look(light))?;
        let mut v = Wheel::new(wheel::menu(k, 1, easy.get()), title.into());
        if to.is_empty() && !title.contains('.') { v.keys = true; }
        for _ in 0..90 { v.step(0.016); }
        for p in to { v.aim(p.0, p.1); for _ in 0..90 { v.step(0.016); } }
        c.wheel(&v)?;
        let _ = c.save(&path(name), back(look(light)));
        Ok(())
    };
    shot("1", Video, "3 archivos", &[], false)?;
    shot("2", Video, "x", &[(0.0, -90.0)], false)?;
    shot("3", Video, "x", &[(90.0, 0.0), (180.0, -64.0)], false)?;
    shot("4", Video, "x", &[(0.0, 90.0)], true)?;
    shot("5", Image, "portada_con_un_nombre_muy_largo.png", &[], true)?;
    shot("9", Link, "Enlace copiado", &[(0.0, -90.0)], true)?;
    easy.set(true);
    shot("12", Video, "Fija", &[], true)?;
    shot("13", Image, "Fija", &[], false)?;
    easy.set(false);
    shot("14", Video, "x", &[(0.0, -60.0), (45.0, -45.0), (68.0, -68.0)], true)?;
    shot("6", Audio, "x", &[(0.0, -90.0)], false)?;
    let px: Vec<u8> = (0..404 * 52).flat_map(|i| [(i % 404 / 2) as u8, 90, 140, 255]).collect();
    let pills = [
        ("7", false, Pill { title: "45 %  Convertir a MP4".into(), detail: "Archivo 1 de 3  ·  quedan 2 pedidos más".into(), progress: Some(0.45), buttons: vec!["Cancelar este", "Cancelar todo"], alt: true, ..Default::default() }),
        ("8", true, Pill { title: short("entrevista_con_nombre_larguísimo_para_probar.mp3", 21), detail: "184,0 → 8,2 MB  ·  en Videos".into(), buttons: vec!["Mostrar", "Deshacer"], hover: Some(0), alt: true, ..Default::default() }),
        ("10", true, Pill { title: "12 %  Transcribir a texto".into(), progress: Some(0.32), buttons: vec!["Cancelar"], ..Default::default() }),
        ("15", true, Pill { title: "8 listos, 2 no se pudieron".into(), detail: "toma 4.mov: No se pudo leer el archivo: está dañado o no es compatible.\nentrevista.mp4: El video es demasiado largo (95 min) para caber en 16 MB. Córtalo o elige un tamaño mayor.".into(), buttons: vec!["Mostrar", "Deshacer", "Reintentar"], ..Default::default() }),
        ("16", false, welcome_pill(0, true)),
        ("17", true, welcome_pill(1, true)),
        ("18", true, Pill { title: "Cancelado: 3 de 8 hechos".into(), detail: "12,0 → 4,1 MB  ·  en Fotos\nSin hacer: playa 4.jpg, playa 5.jpg, playa 6.jpg, playa 7.jpg, playa 8.jpg\nSe dejó fuera: informe.docx".into(), buttons: vec!["Mostrar", "Deshacer", "Continuar"], alt: true, ..Default::default() }),
        ("11", false, Pill { title: "Arrastra las asas o usa ← →  ·  entrevista.mp4".into(), buttons: vec!["Cancelar", "Cortar"], focus: Some(1), trim: Some(Trim { seconds: 95.0, range: [12.4, 61.0], image: Some((px, 404, 52)), video: true, view: None, active: 0 }), ..Default::default() }),
    ];
    for (n, l, p) in pills {
        let mut c = Canvas::new(p.canvas(), 1.0, look(l))?;
        c.pill(&p)?;
        let _ = c.save(&path(n), back(look(l)));
    }
    Ok(())
}

/// Cierra la Rueda que esté en marcha y espera a que acabe (instalador).
fn quit_running() {
    unsafe {
        let Ok(h) = FindWindowW(w!("MXP_Rueda"), w!("MXP Rueda")) else { return };
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, false, pid) else { return };
        let _ = PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0));
        // Con un menú abierto no atiende: pasado un rato, se cierra a la fuerza.
        if WaitForSingleObject(p, 8000) != WAIT_OBJECT_0 { let _ = TerminateProcess(p, 0); WaitForSingleObject(p, 2000); }
        let _ = CloseHandle(p);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--self-test") {
        mxp_core::platform::init_process();
        let _log = mxp_core::logs::init();
        mxp_core::platform::attach_parent_console();
        std::process::exit(mxp_core::selftest::run_cli(&args, None));
    }
    let r = match args.iter().map(|s| s.as_str()).collect::<Vec<_>>()[1..] {
        ["--fotos", dir] => photos(dir),
        ["--seleccion", h] => unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let t = Instant::now();
            let r = shell::view(HWND(h.parse::<isize>().unwrap_or(0) as _));
            log(&format!("seleccion {:?} en {:.1} ms", r, t.elapsed().as_secs_f64() * 1e3));
            Ok(())
        },
        ["--aqui"] => run(true),
        ["--salir"] => { quit_running(); Ok(()) }
        ["--desinstalar"] => {
            quit_running();
            shell::autostart(false);
            shell::context_menu(false);
            Ok(())
        }
        _ => run(false),
    };
    if let Err(e) = r { log(&format!("error: {e}")); draw::message("MXP Rueda no pudo arrancar", &HSTRING::from(e.message()).to_string()); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_center_is_where_the_key_was_pressed() {
        let p = |x, t| (POINT { x, y: 0 }, t);
        assert_eq!(place_at(&[p(1, 100), p(2, 200), p(90, 5010)], 5000).unwrap().x, 2, "quieto casi 5 s y luego rápido");
        assert!(place_at(&[p(1, 100), p(2, 200)], 5000).is_none(), "no se ha movido: vale el cursor");
        assert_eq!(place_at(&[p(7, 5005), p(90, 5010)], 5000).unwrap().x, 7, "sin puntos de antes, el más cercano");
        assert!(place_at(&[], 5000).is_none());
    }
    #[test]
    fn the_whole_trail_counts() {
        let p = |x, y, time| MOUSEMOVEPOINT { x, y, time, ..Default::default() };
        // Del más nuevo al más viejo, con una pantalla a la izquierda (x negativa).
        let l = [p(65436, 40, 130), p(10, 30, 120), p(10, 20, 110), p(10, 10, 100)];
        let got: Vec<_> = follow(&l, (105, None)).into_iter().map(|(p, t)| (p.x, p.y, t)).collect();
        assert_eq!(got, [(10, 20, 110), (10, 30, 120), (-100, 40, 130)]);
        // Misma hora que el último leído: los que llegaron después no se pierden.
        let same = [p(9, 9, 100), p(6, 6, 100), p(3, 3, 100), p(1, 1, 90)];
        let got: Vec<_> = follow(&same, (100, Some(POINT { x: 3, y: 3 }))).into_iter().map(|(p, _)| p.x).collect();
        assert_eq!(got, [6, 9]);
        assert!(follow(&same, (100, Some(POINT { x: 9, y: 9 }))).is_empty(), "nada nuevo");
        // El reloj de Windows vuelve a cero cada 49 días.
        assert_eq!(follow(&[p(1, 1, 5), p(1, 1, u32::MAX - 3)], (u32::MAX - 10, None)).len(), 2);
    }
}
