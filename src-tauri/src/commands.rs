//! Comandos que la interfaz llama con `invoke(...)`. Aquí no hay lógica: solo
//! se comprueba lo que llega y se pasa al módulo que sabe.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::download::{errors::DownloadError, info, Session};
use crate::jobs::{Job, NewJob, Queue};
use crate::proc::{Cancel, CANCELLED};
use crate::transcribe::{self, export, library, model::Granularity, models};
use crate::{media, paths, platform, store, tools, update};

/// Trabajo que tarda, fuera del hilo de la ventana.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tauri::async_runtime::spawn_blocking(f).await.expect("hilo de trabajo")
}

/// Cancelaciones con nombre: el análisis en curso, la lista abierta, un modelo.
/// Pedir otro con el mismo nombre cancela el anterior.
#[derive(Default)]
pub struct Active(Mutex<HashMap<String, Cancel>>);

impl Active {
    fn replace(&self, name: &str) -> Cancel {
        let c = Cancel::default();
        if let Some(old) = self.0.lock().unwrap().insert(name.into(), c.clone()) {
            old.cancel();
        }
        c
    }
    fn stop(&self, name: &str) {
        if let Some(c) = self.0.lock().unwrap().remove(name) {
            c.cancel();
        }
    }
}

// ── App ──────────────────────────────────────────────────────────────────────

#[derive(Serialize)]
pub struct AppInfo {
    version: &'static str,
    os: String,
    data_dir: PathBuf,
    download_dir: PathBuf,
}

#[tauri::command]
pub fn app_info() -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        os: platform::os_version().0,
        data_dir: paths::app_data_dir(),
        download_dir: paths::default_download_dir(),
    }
}

#[tauri::command]
pub async fn tools_status() -> Vec<tools::ToolStatus> {
    blocking(tools::check_all).await
}

#[tauri::command]
pub fn settings_load() -> serde_json::Value {
    store::load_settings()
}

#[tauri::command]
pub fn settings_save(settings: serde_json::Value) {
    store::save_settings(&settings)
}

#[tauri::command]
pub fn history_list() -> Vec<store::HistoryEntry> {
    store::history()
}

#[tauri::command]
pub fn history_clear() {
    store::clear_history()
}

/// Abre un resultado con su programa, o una carpeta. Solo multimedia y documentos: la
/// interfaz nunca puede usar esto para ejecutar un programa.
#[tauri::command]
pub fn open_file(app: AppHandle, path: PathBuf) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let ext = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let folder = path.is_dir();
    if !folder && media::media_type(&path).is_none() && !export::FORMATS.contains(&ext.as_str()) {
        return Err("Ese tipo de archivo no se abre desde aquí.".into());
    }
    if !folder && !path.is_file() {
        return Err("El archivo ya no está en su sitio.".into());
    }
    app.opener().open_path(path.display().to_string(), None::<&str>).map_err(|e| e.to_string())
}

// ── Enlaces ──────────────────────────────────────────────────────────────────

/// Título y miniatura casi al instante (None si el sitio no lo ofrece).
#[tauri::command]
pub async fn link_quick(url: String) -> Option<info::Info> {
    blocking(move || info::quick(&url)).await
}

/// Análisis completo. Al pedir otro enlace, el anterior se corta.
#[tauri::command]
pub async fn link_analyze(active: State<'_, Active>, url: String, session: Session) -> Result<info::Info, DownloadError> {
    let cancel = active.replace("analyze");
    blocking(move || info::analyze(&url, &session, &cancel)).await
}

#[derive(Clone, Serialize)]
struct PlaylistEvent {
    url: String,
    items: Vec<info::Entry>,
    done: bool,
    error: Option<DownloadError>,
}

/// Recorre una lista; los videos llegan en tandas por el evento "playlist".
#[tauri::command]
pub fn playlist_open(app: AppHandle, active: State<'_, Active>, url: String, session: Session) {
    let cancel = active.replace("playlist");
    std::thread::spawn(move || {
        let mut batch = Vec::new();
        let mut last = std::time::Instant::now();
        let send = |items, done, error| {
            let _ = app.emit("playlist", PlaylistEvent { url: url.clone(), items, done, error });
        };
        let r = info::playlist(&url, &session, &cancel, &mut |e| {
            batch.push(e);
            if last.elapsed().as_millis() > 200 {
                last = std::time::Instant::now();
                send(std::mem::take(&mut batch), false, None);
            }
        });
        if !cancel.is_set() {
            send(batch, true, r.err());
        }
    });
}

#[tauri::command]
pub fn playlist_close(active: State<'_, Active>) {
    active.stop("playlist");
}

// ── Cola ─────────────────────────────────────────────────────────────────────

type SharedQueue<'a> = State<'a, Arc<Queue>>;

#[tauri::command]
pub fn queue_list(q: SharedQueue) -> Vec<Job> {
    q.list()
}

#[tauri::command]
pub fn queue_add(q: SharedQueue, jobs: Vec<NewJob>) -> Vec<u64> {
    q.add(jobs)
}

#[tauri::command]
pub fn queue_cancel(q: SharedQueue, ids: Vec<u64>) {
    q.cancel(&ids)
}

#[tauri::command]
pub fn queue_retry(q: SharedQueue, ids: Vec<u64>, session: Option<Session>) {
    q.retry(&ids, session)
}

#[tauri::command]
pub fn queue_remove(q: SharedQueue, ids: Vec<u64>) {
    q.remove(&ids)
}

// ── Transcripciones ──────────────────────────────────────────────────────────

#[tauri::command]
pub fn transcribe_languages() -> Vec<(&'static str, &'static str)> {
    transcribe::LANGUAGES.to_vec()
}

/// Nombre de la gráfica con la que se transcribe, si la hay.
#[tauri::command]
pub async fn transcribe_gpu() -> Option<&'static str> {
    blocking(transcribe::gpu).await
}

#[tauri::command]
pub async fn library_list(query: String) -> Vec<library::Meta> {
    blocking(move || library::list(&query)).await
}

#[derive(Serialize)]
pub struct Sentence {
    start: f64,
    end: f64,
    text: String,
}

#[tauri::command]
pub async fn library_open(id: String) -> Result<Vec<Sentence>, String> {
    blocking(move || Ok(library::open(&id)?.sentences().iter().map(|s| Sentence { start: s.start, end: s.end, text: s.text() }).collect())).await
}

#[tauri::command]
pub async fn library_edit(id: String, sentence: usize, text: String) -> Result<(), String> {
    blocking(move || library::edit(&id, sentence, &text)).await
}

#[tauri::command]
pub async fn library_delete(ids: Vec<String>) -> Result<(), String> {
    blocking(move || library::delete(&ids)).await
}

/// Exporta una (a `path`) o varias (dentro de la carpeta `path`, con su título).
#[tauri::command]
pub async fn library_export(ids: Vec<String>, format: String, path: PathBuf, granularity: Option<Granularity>, stamps: bool) -> Result<(), String> {
    blocking(move || {
        let g = granularity.unwrap_or_else(|| export::default_granularity(&format));
        let many = path.is_dir();
        for id in &ids {
            let t = library::open(id)?;
            let to = if many { crate::download::unique(&path.join(format!("{}.{format}", safe_name(&t.source)))) } else { path.clone() };
            // El formato manda sobre la extensión: esto solo escribe documentos.
            if !export::FORMATS.contains(&format.as_str()) || !has_extension(&to, &format) {
                return Err("El nombre del archivo no corresponde al formato elegido.".into());
            }
            export::export(&t, &format, &to, g, stamps)?;
        }
        Ok(())
    })
    .await
}

fn has_extension(p: &Path, ext: &str) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn safe_name(title: &str) -> String {
    let s: String = title.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '_' } else { c }).take(120).collect();
    let s = s.trim().trim_end_matches('.');
    if s.is_empty() { "transcripción".into() } else { s.into() }
}

#[tauri::command]
pub fn models_list() -> Vec<models::ModelStatus> {
    models::list()
}

#[derive(Clone, Serialize)]
struct ModelEvent {
    key: String,
    /// downloading | done | error | cancelled
    status: &'static str,
    done: u64,
    total: u64,
    error: Option<String>,
}

#[tauri::command]
pub fn model_download(app: AppHandle, active: State<'_, Active>, key: String) {
    let cancel = active.replace(&format!("model:{key}"));
    std::thread::spawn(move || {
        let send = |status, done, total, error| {
            let _ = app.emit("model", ModelEvent { key: key.clone(), status, done, total, error });
        };
        let mut last = std::time::Instant::now();
        let r = models::download(&key, &cancel, &mut |done, total| {
            if last.elapsed().as_millis() > 250 {
                last = std::time::Instant::now();
                send("downloading", done, total, None);
            }
        });
        match r {
            Ok(()) => send("done", 0, 0, None),
            Err(e) if e == CANCELLED => send("cancelled", 0, 0, None),
            Err(e) => send("error", 0, 0, Some(e)),
        }
    });
}

#[tauri::command]
pub fn model_cancel(active: State<'_, Active>, key: String) {
    active.stop(&format!("model:{key}"));
}

#[tauri::command]
pub fn model_delete(key: String) -> Result<(), String> {
    models::delete(&key).map_err(|e| e.to_string())
}

// ── Actualizaciones ──────────────────────────────────────────────────────────

#[derive(Default)]
pub struct Updates(Mutex<Option<update::UpdateInfo>>);

#[tauri::command]
pub async fn update_check(updates: State<'_, Updates>) -> Result<Option<update::UpdateInfo>, String> {
    let found = blocking(update::check_app).await?;
    *updates.0.lock().unwrap() = found.clone();
    Ok(found)
}

#[tauri::command]
pub async fn update_install(app: AppHandle, updates: State<'_, Updates>) -> Result<(), String> {
    let info = updates.0.lock().unwrap().clone().ok_or("No hay ninguna actualización pendiente.")?;
    let handle = app.clone();
    blocking(move || {
        update::install_app(&info, &mut |done, total| {
            let _ = handle.emit("update", (done, total));
        })
    })
    .await?;
    // El instalador no puede sustituir un .exe abierto: la app se cierra ya.
    app.state::<Arc<Queue>>().save();
    app.exit(0);
    Ok(())
}
