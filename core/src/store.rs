//! Ajustes e historial en %APPDATA%\MXP_Downloader, con el MISMO formato que
//! la 3.x: quien actualice conserva su carpeta, sus formatos y su historial.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::paths;

const HISTORY_LIMIT: usize = 500;

// Varias descargas pueden terminar a la vez: sin este cerrojo dos escrituras
// simultáneas pisaban entradas (bug real de la 3.x).
static LOCK: Mutex<()> = Mutex::new(());

/// El mismo cerrojo, pero también entre MXP Suite y MXP Rueda: son dos programas
/// que escriben el mismo historial. Windows lo suelta solo si uno se cierra.
fn guard() -> (std::sync::MutexGuard<'static, ()>, Option<std::fs::File>) {
    let g = LOCK.lock().unwrap();
    let f = std::fs::File::create(paths::app_data_dir().join("store.lock")).ok().filter(|f| f.lock().is_ok());
    (g, f)
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Escritura atómica: si se corta la luz a mitad, el archivo viejo sigue entero.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(&serde_json::to_vec(value)?)?;
    f.sync_all()?; // sin esto, un apagón puede dejar el archivo nuevo vacío
    drop(f);
    std::fs::rename(&tmp, path)
}

fn settings_path() -> PathBuf {
    paths::app_data_dir().join("settings.json")
}

fn history_path() -> PathBuf {
    paths::app_data_dir().join("history.json")
}

/// Los ajustes son un objeto libre: la interfaz decide qué guarda.
pub fn load_settings() -> Value {
    match read_json(&settings_path()) {
        Some(v @ Value::Object(_)) => v,
        _ => Value::Object(Default::default()),
    }
}

pub fn save_settings(v: &Value) {
    let _g = guard();
    if let Err(e) = write_json(&settings_path(), v) {
        tracing::warn!("No se pudieron guardar los ajustes: {e}");
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub title: String,
    pub url: String,
    pub format: String,
    pub date: String,
    /// Nuevo en la 4.0: ruta del archivo, para "Abrir" desde el historial.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
}

pub fn history() -> Vec<HistoryEntry> {
    read_json(&history_path()).unwrap_or_default()
}

pub fn add_history(title: &str, url: &str, format: &str, file: &Path) {
    let _g = guard();
    let mut list = history();
    list.insert(0, HistoryEntry {
        title: title.into(),
        url: url.into(),
        format: format.to_uppercase(),
        date: chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        file: Some(file.display().to_string()),
    });
    list.truncate(HISTORY_LIMIT);
    let _ = write_json(&history_path(), &list);
}

pub fn clear_history() {
    let _g = guard();
    let _ = write_json(&history_path(), &Vec::<HistoryEntry>::new());
}
