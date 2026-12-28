//! Descargas con yt-dlp (el oficial, sin Python instalado).
//!
//! yt-dlp corre como proceso aparte y nos habla por líneas con prefijo
//! (MXPPROG, MXPFILE…) que pedimos con --progress-template y --print. Así el
//! progreso no depende de su salida "humana", que cambia entre versiones.

pub mod errors;
pub mod info;
pub mod photos;

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::proc::{self, Cancel, CANCELLED};
use crate::tools::{self, Tool};
use crate::{logs, platform, update};
use errors::{classify, DownloadError};

/// Contenedores donde yt-dlp sabe incrustar la miniatura.
const THUMBNAIL_FORMATS: &[&str] = &["mp3", "m4a", "mp4", "m4v", "mov", "mkv", "mka", "flac", "ogg", "opus"];

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Video,
    Audio,
    Photos,
}

/// Sesión del usuario: las cookies de su navegador o un cookies.txt.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Session {
    #[serde(default)]
    pub browser: Option<String>,
    #[serde(default)]
    pub file: Option<PathBuf>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Request {
    pub url: String,
    pub kind: Kind,
    /// Calidad máxima (1080, 720…) medida en el lado corto: un vertical de
    /// 1080×1920 también es "1080p". None = la mejor disponible.
    #[serde(default)]
    pub quality: Option<u32>,
    /// mp4, mkv, webm, mov / mp3, m4a, wav, flac, opus…
    pub format: String,
    /// kbps para audio con pérdida (320, 192…).
    #[serde(default = "default_bitrate")]
    pub audio_bitrate: u32,
    pub output_dir: PathBuf,
    /// Recorte en segundos.
    #[serde(default)]
    pub start: Option<f64>,
    #[serde(default)]
    pub end: Option<f64>,
    #[serde(default)]
    pub session: Session,
    /// Posición dentro de una publicación con varios videos (carrusel).
    #[serde(default)]
    pub item: Option<u32>,
    /// Cuántos enlaces se añadieron juntos: las listas largas van con pausas
    /// para que el sitio no bloquee al usuario.
    #[serde(default)]
    pub batch: u32,
    /// Bajar los subtítulos originales, en estos idiomas ("es,en").
    #[serde(default)]
    pub subtitles: Option<String>,
    /// Quitar patrocinios (SponsorBlock).
    #[serde(default)]
    pub skip_sponsors: bool,
    /// Un archivo por capítulo.
    #[serde(default)]
    pub split_chapters: bool,
}

fn default_bitrate() -> u32 {
    320
}

/// Lo que va contando una descarga mientras corre.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub processing: bool,
    pub percent: f64,
    /// Bytes por segundo.
    pub speed: Option<f64>,
    /// Segundos restantes.
    pub eta: Option<f64>,
    pub title: Option<String>,
    file: Option<PathBuf>,
}

pub struct Done {
    pub title: Option<String>,
    pub file: PathBuf,
}

fn engine_missing(problem: String) -> DownloadError {
    DownloadError {
        category: "engine_missing".into(),
        message: "El motor de descarga no funciona en este PC.".into(),
        hint: problem,
        raw: String::new(),
    }
}

fn cancelled() -> DownloadError {
    DownloadError { category: CANCELLED.into(), message: CANCELLED.into(), hint: String::new(), raw: String::new() }
}

/// Argumentos comunes a toda llamada a yt-dlp.
fn base_args(session: &Session, impersonate: bool) -> Vec<String> {
    let mut a: Vec<String> = [
        // Ni configuraciones del usuario ni avisos de actualización: siempre igual.
        "--ignore-config", "--no-update", "--encoding", "utf-8", "--socket-timeout", "30",
        // Un corte momentáneo o un 5xx pasajero no debe tumbar la descarga.
        "--retries", "5", "--fragment-retries", "10", "--extractor-retries", "3", "--retry-sleep", "http:exp=1:30",
    ]
    .map(String::from)
    .to_vec();
    if let Ok(ff) = tools::path(Tool::Ffmpeg) {
        a.extend(["--ffmpeg-location".into(), ff.display().to_string()]);
    }
    // Runtime JS para los retos de YouTube: sin él hay menos formatos o 403.
    if let Ok(deno) = tools::path(Tool::Deno) {
        a.extend(["--js-runtimes".into(), format!("deno:{}", deno.display())]);
    }
    // El archivo manda: quien lo elige es porque el navegador no le funcionó.
    if let Some(f) = session.file.as_ref().filter(|f| f.is_file()) {
        a.extend(["--cookies".into(), f.display().to_string()]);
    } else if let Some(b) = session.browser.as_ref().filter(|b| !b.is_empty()) {
        a.extend(["--cookies-from-browser".into(), b.clone()]);
    }
    if impersonate {
        // Parecer Chrome a nivel TLS (el yt-dlp oficial trae curl_cffi).
        a.extend(["--impersonate".into(), "chrome".into()]);
    }
    a
}

/// Argumentos propios de una descarga. Función pura: se prueba sin red.
/// `work` es la carpeta privada del trabajo, donde nada puede chocar.
fn download_args(r: &Request, work: &Path) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let mut push = |v: &[&str]| a.extend(v.iter().map(|x| x.to_string()));
    let fmt = r.format.to_lowercase();
    match r.kind {
        Kind::Audio => {
            // El códec de destino primero: si el sitio ya lo da, se copia sin recodificar.
            let first = match fmt.as_str() {
                "m4a" => "bestaudio[ext=m4a]/",
                "opus" => "bestaudio[acodec=opus]/",
                _ => "",
            };
            push(&["-f", &format!("{first}bestaudio/best"), "-x", "--audio-format", &fmt, "--audio-quality", &format!("{}K", r.audio_bitrate)]);
        }
        Kind::Photos => {} // van por gallery-dl (photos.rs)
        Kind::Video => {
            // WEBM solo admite VP9/AV1 + Opus; si el sitio no los tiene, sale en MKV.
            let webm = fmt == "webm";
            let (v, au) = if webm { ("webm", "webm") } else { ("mp4", "m4a") };
            push(&["-f", &format!("bestvideo[ext={v}]+bestaudio[ext={au}]/bestvideo+bestaudio/best")]);
            // "res" es el lado corto: así un vertical a 1080p no baja a 608×1080.
            let res = r.quality.map(|q| format!("res:{q}")).unwrap_or_else(|| "res".into());
            let codecs = if webm { "vcodec:vp9,acodec:opus" } else { "vcodec:h264,acodec:aac" };
            push(&["-S", &format!("{res},{codecs},tbr")]);
            push(&["--merge-output-format", &if webm { "webm/mkv".to_string() } else { fmt.clone() }]);
            if matches!(fmt.as_str(), "mp4" | "mkv") {
                push(&["--remux-video", &fmt]); // un solo archivo en otro contenedor
            }
        }
    }

    push(&["--embed-metadata"]);
    if THUMBNAIL_FORMATS.contains(&fmt.as_str()) {
        push(&["--embed-thumbnail"]);
    }
    if r.start.is_some() || r.end.is_some() {
        // yt-dlp baja SOLO ese tramo y corta en el fotograma exacto.
        let s = r.start.unwrap_or(0.0);
        let e = r.end.map(|e| e.to_string()).unwrap_or_else(|| "inf".into());
        push(&["--download-sections", &format!("*{s}-{e}"), "--force-keyframes-at-cuts"]);
    }
    if let Some(langs) = r.subtitles.as_ref().filter(|l| !l.is_empty()) {
        push(&["--write-subs", "--write-auto-subs", "--sub-langs", langs, "--convert-subs", "srt"]);
    }
    if r.skip_sponsors {
        push(&["--sponsorblock-remove", "sponsor,selfpromo,interaction"]);
    }
    if r.split_chapters {
        push(&["--split-chapters", "-o", &format!("chapter:{}", template(work, "%(title).90s - %(section_number)03d %(section_title).40s.%(ext)s"))]);
    }
    match r.item {
        Some(n) => push(&["--playlist-items", &n.to_string()]),
        None => push(&["--no-playlist"]),
    }
    if r.batch > 1 {
        push(&["--sleep-requests", "0.5"]);
    }
    if r.batch > 50 {
        push(&["--sleep-interval", "3", "--max-sleep-interval", "8"]);
    }
    push(&[
        "--no-mtime", "--windows-filenames",
        "-N", "4",
        // Nombre largo + carpeta profunda superaba los 260 caracteres. No vale
        // --trim-filenames: recorta la ruta entera y se lía con los puntos.
        "-o", &template(work, "%(title).120s.%(ext)s"),
        "--quiet", "--progress", "--newline", "--progress-delta", "0.2",
        "--progress-template", "download:MXPPROG %(progress.{status,downloaded_bytes,total_bytes,total_bytes_estimate,speed,eta})j",
        "--progress-template", "postprocess:MXPPP %(progress.status)s",
        // En JSON (j): un título con saltos de línea no puede colar otra orden.
        "--print", "before_dl:MXPTITLE %(title)j",
        "--print", "after_move:MXPFILE %(filepath)j",
    ]);
    a
}

/// Plantilla de salida dentro de `dir`. Un % en la carpeta del usuario se
/// duplica: si no, yt-dlp lo toma por un campo.
fn template(dir: &Path, name: &str) -> String {
    format!("{}\\{name}", dir.display().to_string().replace('%', "%%"))
}

fn command(exe: &Path, args: &[String]) -> Command {
    let mut cmd = Command::new(exe);
    // Los complementos de yt-dlp del usuario son código sin revisar: no se cargan.
    cmd.args(args).env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8").env("YTDLP_NO_PLUGINS", "1");
    cmd
}

#[derive(Deserialize)]
struct RawProgress {
    status: Option<String>,
    downloaded_bytes: Option<f64>,
    total_bytes: Option<f64>,
    total_bytes_estimate: Option<f64>,
    speed: Option<f64>,
    eta: Option<f64>,
}

/// Interpreta una línea de salida. Devuelve false si no es nuestra.
fn parse_line(line: &str, p: &mut Progress) -> bool {
    if let Some(json) = line.strip_prefix("MXPPROG ") {
        let Ok(raw) = serde_json::from_str::<RawProgress>(json) else { return false };
        p.processing = raw.status.as_deref() == Some("finished");
        if p.processing {
            p.percent = 100.0;
        } else {
            let total = raw.total_bytes.or(raw.total_bytes_estimate).unwrap_or(0.0);
            if total > 0.0 {
                p.percent = (raw.downloaded_bytes.unwrap_or(0.0) / total * 100.0).min(100.0);
            }
        }
        (p.speed, p.eta) = (raw.speed, raw.eta);
        true
    } else if line.starts_with("MXPPP ") {
        p.processing = true;
        p.percent = 100.0;
        true
    } else if let Some(t) = line.strip_prefix("MXPTITLE ") {
        p.title = serde_json::from_str(t).ok();
        true
    } else if let Some(f) = line.strip_prefix("MXPFILE ") {
        p.file = serde_json::from_str(f).ok();
        true
    } else {
        false
    }
}

/// Lanza yt-dlp y traduce el fallo, si lo hay.
fn run(exe: &Path, args: &[String], cancel: &Cancel, on_line: &mut dyn FnMut(&str) -> bool) -> Result<(), DownloadError> {
    let exit = proc::run(&mut command(exe, args), cancel, on_line).map_err(|e| if e == CANCELLED { cancelled() } else { engine_missing(e) })?;
    if exit.ok {
        return Ok(());
    }
    tracing::warn!("yt-dlp falló: {}", logs::redact(&exit.tail.join(" | ")));
    // Lo más útil es la última línea "ERROR:"; si no hay, la última a secas.
    let raw = exit.tail.iter().rev().find(|l| l.contains("ERROR")).or(exit.tail.last()).cloned();
    Err(match (raw, exit.code) {
        (Some(raw), _) => classify(&raw),
        (None, code) => engine_missing(code.and_then(platform::explain_exit_code).unwrap_or("se cerró sin dar explicaciones").into()),
    })
}

/// Prueba estrategias por orden hasta que una funcione: la normal, parecer
/// Chrome si el sitio rechaza la petición y, si el fallo huele a motor
/// anticuado, la versión de yt-dlp de hoy. Si todas fallan se informa del
/// PRIMER error: es el que explica qué pasa (en la 3.2.0 el último lo tapaba).
fn with_fallbacks<T>(cancel: &Cancel, mut go: impl FnMut(&Path, bool) -> Result<T, DownloadError>) -> Result<T, DownloadError> {
    let exe = tools::path(Tool::YtDlp).map_err(engine_missing)?;
    let first = match go(&exe, false) {
        Err(e) if !cancel.is_set() => e,
        done => return done,
    };
    if errors::try_impersonate(&first) {
        tracing::info!("Reintento con otra identidad");
        if let Ok(v) = go(&exe, true) {
            return Ok(v);
        }
    }
    if errors::try_newer_engine(&first) && !cancel.is_set() {
        match update::nightly_ytdlp() {
            Ok(newer) => {
                tracing::info!("Reintento con el yt-dlp de hoy");
                if let Ok(v) = go(&newer, false) {
                    return Ok(v);
                }
            }
            Err(e) => tracing::warn!("Sin yt-dlp de reserva: {e}"),
        }
    }
    Err(if cancel.is_set() { cancelled() } else { first })
}

pub fn work_dir(id: &str, r: &Request) -> PathBuf {
    r.output_dir.join(format!(".mxp-{id}"))
}

/// Descarga completa. Trabaja en una carpeta oculta y propia junto al destino:
/// así nada choca, cancelar es borrarla y una descarga cortada se puede retomar.
pub fn download(id: &str, r: &Request, cancel: &Cancel, on: &mut dyn FnMut(&Progress)) -> Result<Done, DownloadError> {
    let work = work_dir(id, r);
    std::fs::create_dir_all(&work).map_err(|e| classify(&e.to_string()))?;
    platform::hide_path(&work);
    if r.kind == Kind::Photos {
        let done = photos::download(r, &work, cancel, on);
        let _ = std::fs::remove_dir_all(&work);
        return done;
    }
    let extra = download_args(r, &work);

    let mut attempt = |exe: &Path, impersonate: bool, source: &[String]| {
        let mut p = Progress::default();
        on(&p);
        let args = [base_args(&r.session, impersonate), extra.clone(), source.to_vec()].concat();
        run(exe, &args, cancel, &mut |line| {
            let ours = parse_line(line, &mut p);
            if ours {
                on(&p);
            }
            ours
        })?;
        Ok(p)
    };

    // Si el enlace se acaba de analizar, no se analiza otra vez.
    let known = info::cached(&r.url, &r.session).filter(|_| r.item.is_none());
    let result = known
        .and_then(|json| {
            let exe = tools::path(Tool::YtDlp).ok()?;
            attempt(&exe, false, &["--load-info-json".into(), json.display().to_string()]).ok()
        })
        .map(Ok)
        .unwrap_or_else(|| with_fallbacks(cancel, |exe, imp| attempt(exe, imp, &["--".into(), r.url.clone()])));

    let outcome = result.and_then(|p| {
        let file = p.file.as_ref().ok_or_else(|| classify("No video formats found"))?;
        let moved = publish(&work, &r.output_dir, file, r.split_chapters).map_err(|e| classify(&e.to_string()))?;
        Ok(Done { title: p.title, file: moved })
    });
    // Un enlace pegado en lote sin analizar puede ser solo de fotos.
    let outcome = match outcome {
        Err(e) if r.kind == Kind::Video && r.item.is_none() && matches!(e.category.as_str(), "no_video" | "unsupported" | "no_formats") => {
            photos::download(r, &work, cancel, on).map_err(|p| if p.category == CANCELLED || p.category == "session" { p } else { e })
        }
        other => other,
    };
    let _ = std::fs::remove_dir_all(&work);
    outcome
}

/// Saca lo terminado de la carpeta de trabajo sin pisar nunca un archivo.
fn publish(work: &Path, dest: &Path, main: &Path, chapters: bool) -> std::io::Result<PathBuf> {
    let mut result = dest.to_path_buf();
    for entry in std::fs::read_dir(work)?.flatten() {
        let from = entry.path();
        let ext = from.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        if !from.is_file() || matches!(ext.as_str(), "part" | "ytdl" | "temp" | "webp" | "jpg" | "png") && from != main {
            continue;
        }
        let to = unique(&dest.join(entry.file_name()));
        std::fs::rename(&from, &to)?;
        if from == main && !chapters {
            result = to;
        }
    }
    Ok(result)
}

/// Título → nombre de archivo o carpeta válido en Windows.
pub fn safe_name(title: &str) -> String {
    let s: String = title.chars().map(|c| if c.is_control() || "\\/:*?\"<>|".contains(c) { '_' } else { c }).take(120).collect();
    let s = s.trim().trim_end_matches(['.', ' ']);
    if s.is_empty() { "Sin título".into() } else { s.into() }
}

/// "video.mp4" → "video (2).mp4" si ya existe.
pub fn unique(p: &Path) -> PathBuf {
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    std::iter::once(p.to_path_buf())
        .chain((2..).map(|n| p.with_file_name(format!("{stem} ({n}){ext}"))))
        .find(|c| !c.exists())
        .expect("siempre hay un nombre libre")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(kind: Kind, format: &str) -> Request {
        serde_json::from_value(serde_json::json!({
            "url": "https://youtu.be/x", "kind": kind, "quality": 1080, "format": format, "output_dir": "C:\\100% Iván"
        }))
        .unwrap()
    }

    fn after<'a>(a: &'a [String], flag: &str) -> &'a str {
        &a[a.iter().position(|x| x == flag).unwrap_or_else(|| panic!("falta {flag}")) + 1]
    }

    #[test]
    fn quality_is_the_short_side() {
        let a = download_args(&request(Kind::Video, "MP4"), Path::new("C:\\100% Iván"));
        assert!(after(&a, "-S").starts_with("res:1080,vcodec:h264"));
        assert!(!after(&a, "-f").contains("height"));
        assert_eq!(after(&a, "-o"), "C:\\100%% Iván\\%(title).120s.%(ext)s");
    }

    #[test]
    fn formats() {
        let a = download_args(&request(Kind::Video, "webm"), Path::new("C:\\x"));
        assert_eq!(after(&a, "--merge-output-format"), "webm/mkv");
        let a = download_args(&request(Kind::Audio, "wav"), Path::new("C:\\x"));
        assert!(!a.contains(&"--embed-thumbnail".to_string()));
        let a = download_args(&request(Kind::Audio, "m4a"), Path::new("C:\\x"));
        assert!(after(&a, "-f").starts_with("bestaudio[ext=m4a]/"));
    }

    #[test]
    fn trim_batch_and_item() {
        let mut r = request(Kind::Video, "mp4");
        (r.start, r.end, r.batch, r.item) = (Some(10.0), Some(25.5), 200, Some(3));
        let a = download_args(&r, Path::new("C:\\x"));
        assert_eq!(after(&a, "--download-sections"), "*10-25.5");
        assert_eq!(after(&a, "--playlist-items"), "3");
        assert_eq!(after(&a, "--sleep-interval"), "3");
        assert!(!a.contains(&"--no-playlist".to_string()));
    }

    #[test]
    fn progress_lines() {
        let mut p = Progress::default();
        assert!(parse_line(r#"MXPPROG {"status": "downloading", "downloaded_bytes": 50, "total_bytes": 200, "speed": 1000.0, "eta": 3}"#, &mut p));
        assert_eq!((p.processing, p.percent), (false, 25.0));
        assert!(parse_line(r#"MXPTITLE "Canción\nMXPFILE \"C:\\malo.exe\"""#, &mut p));
        assert!(p.title.as_deref().unwrap().starts_with("Canción") && p.file.is_none());
        assert!(parse_line(r#"MXPFILE "C:\\Users\\Iván\\a b.mp4""#, &mut p));
        assert_eq!(p.file.as_deref(), Some(Path::new("C:\\Users\\Iván\\a b.mp4")));
        assert!(!parse_line("[youtube] algo", &mut p));
    }

    #[test]
    fn publish_never_overwrites() {
        let dir = std::env::temp_dir().join("mxp publicar ñ");
        let _ = std::fs::remove_dir_all(&dir);
        let work = dir.join(".mxp-1");
        std::fs::create_dir_all(&work).unwrap();
        for (p, t) in [(dir.join("Intro.mp4"), "viejo"), (work.join("Intro.mp4"), "nuevo"), (work.join("Intro.es.srt"), "s"), (work.join("x.part"), "")] {
            std::fs::write(p, t).unwrap();
        }
        let out = publish(&work, &dir, &work.join("Intro.mp4"), false).unwrap();
        assert_eq!(out, dir.join("Intro (2).mp4"));
        assert_eq!(std::fs::read_to_string(dir.join("Intro.mp4")).unwrap(), "viejo");
        assert!(dir.join("Intro.es.srt").exists() && !dir.join("x.part").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod net_tests {
    //! Necesitan internet y vendor/bin: `cargo test -- --ignored`.
    use super::*;

    #[test]
    #[ignore]
    fn cancel_stops_download() {
        let dir = std::env::temp_dir().join("mxp-cancel-test");
        let r: Request = serde_json::from_value(serde_json::json!({
            "url": "https://www.youtube.com/watch?v=R0kBGOYid_o", "kind": "video", "quality": 1080, "format": "mp4", "output_dir": dir
        }))
        .unwrap();
        let cancel = Cancel::default();
        let c2 = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(8));
            c2.cancel();
        });
        let t0 = std::time::Instant::now();
        assert_eq!(download("t", &r, &cancel, &mut |_| {}).err().unwrap().category, CANCELLED);
        assert!(t0.elapsed().as_secs() < 20, "tardó {:?} en cancelar", t0.elapsed());
        assert!(!dir.join(".mxp-t").exists(), "quedaron restos");
    }
}
