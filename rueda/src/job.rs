//! Ejecuta lo elegido en la rueda con el motor de MXP Suite.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use mxp_core::proc::{Cancel, CANCELLED};
use mxp_core::transcribe::{self, export, library, models};
use mxp_core::{download, media, paths, store};
use serde_json::json;

use crate::wheel::{Act, Action};

/// Un pedido: una acción sobre uno o varios archivos, o sobre un enlace.
#[derive(Clone)]
pub struct Order { pub action: Action, pub files: Vec<PathBuf>, pub link: Option<String>, pub folder: Option<PathBuf>, pub range: Option<[f64; 2]>,
    /// Lo que estaba marcado y no se puede tratar: se dice al terminar.
    pub skipped: Vec<String> }

#[derive(Default)]
pub struct State { pub progress: f64, pub message: String, pub done: Option<Outcome> }
#[derive(Default)]
pub struct Outcome { pub made: Vec<PathBuf>, pub failed: Vec<Failure>, pub before: u64, pub after: u64,
    /// Lo que faltaba cuando se canceló.
    pub left: Vec<PathBuf> }
/// Qué archivo falló (si fue uno concreto) y por qué.
#[derive(Clone, Debug)]
pub struct Failure { pub file: Option<PathBuf>, pub why: String }
impl Failure {
    pub fn name(&self) -> String { self.file.as_ref().and_then(|f| f.file_name()).unwrap_or_default().to_string_lossy().into_owned() }
}

pub struct Job { pub order: Order, pub cancel: Cancel, pub state: Mutex<State> }

/// El modelo elegido en la Suite si está en el disco; si no, el mejor que haya.
fn model() -> Option<&'static models::ModelInfo> {
    let chosen = store::load_settings()["transcribe_model"].as_str().unwrap_or_default().to_string();
    [chosen.as_str(), "cohere2", "nano", "turbo", "turbo-q5"].iter().filter_map(|k| models::find(k)).chain(models::MODELS).find(|m| models::is_installed(m))
}
/// Hace falta bajar un modelo antes de poder hacer esto.
pub fn needs_model(a: Act) -> bool { matches!(a, Act::Text(_) | Act::Subtitle) && model().is_none() }
pub const MODEL: &str = "nano";

type Report<'a> = &'a mut dyn FnMut(f64, &str);

fn listen(source: String, c: &Cancel, on: Report) -> Result<(transcribe::model::Transcript, &'static models::ModelInfo), String> {
    let m = model().ok_or("Falta un modelo de transcripción.")?;
    let set = store::load_settings();
    let lang = set["transcribe_language"].as_str().filter(|l| m.supports(l)).unwrap_or("auto");
    let o = serde_json::from_value(json!({ "source": source, "model": m.key, "language": lang, "session": session(&set) })).map_err(|e| e.to_string())?;
    transcribe::transcribe(&o, c, &mut |msg, pct| on(pct / 100.0, msg)).map(|t| (t, m))
}

/// La misma sesión que se eligió en la Suite para las descargas.
fn session(set: &serde_json::Value) -> serde_json::Value {
    let s = |k: &str| set[k].as_str().filter(|v| !v.is_empty() && *v != "ninguno");
    json!({ "browser": s("cookies_browser"), "file": s("cookies_file") })
}

/// Transcribe, lo guarda en la biblioteca de la Suite y deja el archivo en `dir`.
fn text(source: String, dir: &Path, ext: &str, c: &Cancel, on: Report) -> Result<PathBuf, String> {
    let (t, m) = listen(source, c, on)?;
    library::save_new(&t, m.key)?;
    let name: String = t.source.chars().map(|x| if "<>:\"/\\|?*".contains(x) || x.is_control() { '_' } else { x }).take(150).collect();
    let out = download::unique(&dir.join(format!("{}.{ext}", name.trim().trim_end_matches('.'))));
    export::export(&t, ext, &out, export::default_granularity(ext), false).map(|_| out)
}

fn convert(input: &Path, extra: serde_json::Value, c: &Cancel, on: Report) -> Result<PathBuf, String> {
    let mut j = extra;
    j["input"] = json!(input);
    let j = serde_json::from_value(j).map_err(|e| e.to_string())?;
    media::process(&j, c, &mut |q| on(q, ""))
}

fn one(input: &Path, o: &Order, c: &Cancel, on: Report) -> Result<PathBuf, String> {
    let dir = input.parent().unwrap_or(Path::new("."));
    match o.action.act {
        Act::Format(f) => convert(input, json!({ "format": f }), c, on),
        Act::Level(l) => convert(input, json!({ "level": l }), c, on),
        Act::Fit(mb) => convert(input, json!({ "target_mb": mb }), c, on),
        Act::Cut => { let [a, b] = o.range.ok_or("Falta el tramo.")?; convert(input, json!({ "start": a, "end": b }), c, on) }
        Act::Fix(e) => media::extra::extra(input, e, c, &mut |q| on(q, "")),
        Act::Text(ext) => text(input.display().to_string(), dir, ext, c, on),
        Act::Subtitle => {
            let (t, m) = listen(input.display().to_string(), c, &mut |q, s| on(q * 0.6, s))?;
            let id = library::save_new(&t, m.key)?;
            convert(input, json!({ "subtitles": id }), c, &mut |q, _| on(0.6 + q * 0.4, "Poniendo los subtítulos…"))
        }
        _ => Err("Eso no se puede hacer con este archivo.".into()),
    }
}

fn link(url: &str, o: &Order, c: &Cancel, on: Report) -> Result<PathBuf, String> {
    let set = store::load_settings();
    let dir = o.folder.clone().filter(|d| d.is_dir()).unwrap_or_else(|| set["output_dir"].as_str().map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(paths::default_download_dir));
    let (kind, format, quality) = match o.action.act {
        Act::Text(ext) => return text(url.into(), &dir, ext, c, on),
        Act::GetVideo(q) => ("video", "mp4", Some(q)),
        _ => ("audio", "mp3", None),
    };
    let r: download::Request = serde_json::from_value(json!({ "url": url, "kind": kind, "format": format, "quality": quality, "output_dir": dir, "session": session(&set) })).map_err(|e| e.to_string())?;
    let id = format!("rueda{}", std::process::id());
    let d = download::download(&id, &r, c, &mut |p| on(p.percent / 100.0, p.title.as_deref().unwrap_or("Descargando…"))).map_err(|e| if e.category == CANCELLED { CANCELLED.into() } else { e.full_text() });
    // La Suite pone al día el motor de descarga al abrirse; sin ella, le toca a la Rueda.
    std::thread::spawn(|| if let Err(e) = mxp_core::update::update_ytdlp_if_stale(false) { tracing::warn!("No se pudo comprobar yt-dlp: {e}"); });
    let d = d?;
    store::add_history(d.title.as_deref().unwrap_or(url), url, format, &d.file);
    Ok(d.file)
}

fn work(j: &Job, on: Report) -> Outcome {
    let (o, c) = (&j.order, &j.cancel);
    let size = |p: &Path| p.metadata().map_or(0, |m| m.len());
    let (mut out, mut left) = (Outcome::default(), vec![]);
    let mut add = |r: Result<PathBuf, String>, from: u64, file: Option<&PathBuf>| match r {
        Ok(f) => {
            if from > 0 { out.before += from; out.after += size(&f); }
            out.made.push(f);
        }
        Err(e) if e == CANCELLED => {}
        Err(why) => {
            tracing::warn!("{} {}: {why}", o.action.name, file.map(|f| f.display().to_string()).unwrap_or_default());
            out.failed.push(Failure { file: file.cloned(), why });
        }
    };
    if let Some(url) = &o.link {
        add(link(url, o, c, on), 0, None);
    } else if o.action.act == Act::Pdf {
        // El Explorador pone primero el último que tocaste: las páginas van por nombre.
        let mut pages = o.files.clone();
        pages.sort_by(|a, b| crate::shell::by_name(a, b));
        add(media::extra::pdf(&pages, c, &mut |q| on(q, "")), 0, None);
    } else {
        let n = o.files.len();
        for (i, f) in o.files.iter().enumerate() {
            // Un fallo inesperado en un archivo no se lleva por delante los demás.
            let mut tell = |q: f64, m: &str| on((i as f64 + q.clamp(0.0, 1.0)) / n as f64, &if n > 1 { format!("Archivo {} de {n}  {m}", i + 1) } else { m.to_string() });
            let r = if c.is_set() { Err(CANCELLED.into()) } else { std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| one(f, o, c, &mut tell))).unwrap_or_else(|_| Err("Error inesperado con este archivo.".into())) };
            if r.as_ref().is_err_and(|e| e == CANCELLED) { left = o.files[i..].to_vec(); break; }
            // Comparar pesos solo tiene sentido si el resultado es del mismo tipo.
            add(r, if matches!(o.action.act, Act::Text(_)) { 0 } else { size(f) }, Some(f));
        }
    }
    out.left = left;
    out
}

/// `notify` se llama desde el hilo del trabajo cada vez que hay algo que pintar.
pub fn start(order: Order, notify: impl Fn() + Send + 'static) -> Arc<Job> {
    let job = Arc::new(Job { order, cancel: Cancel::default(), state: Mutex::default() });
    let j = job.clone();
    std::thread::spawn(move || {
        let mut last = std::time::Instant::now();
        let mut on = |q: f64, m: &str| {
            let mut s = j.state.lock().unwrap();
            if last.elapsed().as_millis() < 60 && s.message == m { return; }
            last = std::time::Instant::now();
            (s.progress, s.message) = (q.clamp(0.0, 1.0), m.into());
            drop(s);
            notify();
        };
        // Si el motor falla de forma inesperada, se avisa: la cola no se atasca.
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&j, &mut on))).unwrap_or_else(|_| Outcome { failed: vec![Failure { file: None, why: "Error inesperado. Vuelve a intentarlo.".into() }], ..Default::default() });
        j.state.lock().unwrap_or_else(|e| e.into_inner()).done = Some(r);
        notify();
    });
    job
}

/// Baja el modelo recomendado; al terminar, el resultado va sin archivos.
pub fn get_model(order: Order, notify: impl Fn() + Send + 'static) -> Arc<Job> {
    let job = Arc::new(Job { order, cancel: Cancel::default(), state: Mutex::default() });
    let j = job.clone();
    std::thread::spawn(move || {
        let r = models::download(MODEL, &j.cancel, &mut |a, b| {
            let mut s = j.state.lock().unwrap();
            let q = a as f64 / b.max(1) as f64;
            if q - s.progress < 0.004 && q < 1.0 { return; }
            (s.progress, s.message) = (q, format!("{} de {} MB", a / 1_000_000, b / 1_000_000));
            drop(s);
            notify();
        });
        j.state.lock().unwrap().done = Some(Outcome { failed: r.err().map(|why| Failure { file: None, why }).into_iter().collect(), ..Default::default() });
        notify();
    });
    job
}
