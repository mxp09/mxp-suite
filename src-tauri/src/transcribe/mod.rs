//! Transcripción local con CrispASR (proceso aparte), que ejecuta tanto los
//! modelos de Cohere como los de Whisper.
//!
//! Decisiones medidas:
//!  · sin VAD: en Whisper los tiempos por palabra salían corridos y en Cohere
//!    empeora la precisión (lo dice su propia ficha);
//!  · con tarjeta gráfica dedicada se usa Vulkan (AMD, NVIDIA o Intel); si
//!    falla, se repite con el procesador sin que el usuario haga nada.

pub mod export;
pub mod library;
pub mod model;
pub mod models;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::download::{self, Session};
use crate::proc::{self, Cancel, TempDir, CANCELLED};
use crate::platform;
use crate::tools::{self, Tool};
use model::{Transcript, Word};
use models::{Family, ModelInfo};

pub const LANGUAGES: &[(&str, &str)] = &[
    ("auto", "Detectar automáticamente"), ("es", "Español"), ("en", "English"), ("pt", "Português"),
    ("fr", "Français"), ("de", "Deutsch"), ("it", "Italiano"), ("ca", "Català"), ("nl", "Nederlands"),
    ("pl", "Polski"), ("ru", "Русский"), ("ja", "日本語"), ("zh", "中文"), ("ko", "한국어"), ("ar", "العربية"),
    ("el", "Ελληνικά"), ("vi", "Tiếng Việt"),
];

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Options {
    /// Ruta local o URL.
    pub source: String,
    pub model: String,
    #[serde(default = "auto")]
    pub language: String,
    /// Al inglés; solo con los modelos de Whisper.
    #[serde(default)]
    pub translate: bool,
    /// Nombres propios o vocabulario (solo Whisper).
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub session: Session,
}

fn auto() -> String {
    "auto".into()
}

fn is_url(s: &str) -> bool {
    s.starts_with("http://") || s.starts_with("https://")
}

/// Segundos por trozo para Cohere: da progreso y mantiene la memoria a raya.
const PIECE_SECONDS: usize = 120;
const RATE: usize = 16_000;

/// Dónde empieza y acaba cada trozo, en muestras. Corta en los 0,1 s más
/// silenciosos de los últimos 15 s, para no partir una palabra.
fn split_points(samples: &[i16]) -> Vec<(usize, usize)> {
    let (piece, search, win) = (PIECE_SECONDS * RATE, 15 * RATE, RATE / 10);
    let mut out = vec![];
    let mut from = 0;
    while samples.len() - from > piece + search {
        let area = &samples[from + piece - search..from + piece];
        let quiet = area
            .chunks_exact(win)
            .map(|w| w.iter().map(|s| (*s as i64).abs()).sum::<i64>())
            .enumerate()
            .min_by_key(|(_, e)| *e)
            .map_or(0, |(i, _)| i);
        let to = from + piece - search + quiet * win + win / 2;
        out.push((from, to));
        from = to;
    }
    out.push((from, samples.len()));
    out
}

fn write_wav(path: &Path, samples: &[i16]) -> std::io::Result<()> {
    let bytes = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + bytes as usize);
    b.extend(b"RIFF");
    b.extend((36 + bytes).to_le_bytes());
    b.extend(b"WAVEfmt ");
    b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes()); // PCM
    b.extend(1u16.to_le_bytes()); // mono
    b.extend((RATE as u32).to_le_bytes());
    b.extend((RATE as u32 * 2).to_le_bytes());
    b.extend(2u16.to_le_bytes());
    b.extend(16u16.to_le_bytes());
    b.extend(b"data");
    b.extend(bytes.to_le_bytes());
    b.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    std::fs::File::create(path)?.write_all(&b)
}

/// Cualquier audio o video → trozos WAV de 16 kHz mono. Devuelve cada trozo
/// con su segundo de inicio, y la duración total.
fn prepare_audio(src: &Path, dir: &Path, split: bool, cancel: &Cancel) -> Result<(Vec<(PathBuf, f64)>, f64), String> {
    let raw = dir.join("audio.pcm");
    let mut cmd = Command::new(tools::path(Tool::Ffmpeg)?);
    cmd.args(["-y", "-nostdin", "-loglevel", "error", "-i"]).arg(src).args(["-vn", "-ar", "16000", "-ac", "1", "-f", "s16le"]).arg(&raw);
    let exit = proc::run(&mut cmd, cancel, &mut |_| false)?;
    let mut bytes = Vec::new();
    let _ = std::fs::File::open(&raw).and_then(|mut f| f.read_to_end(&mut bytes));
    let _ = std::fs::remove_file(&raw);
    if !exit.ok || bytes.len() < RATE / 5 {
        return Err(format!("No se pudo leer el audio: {}", exit.tail.last().map_or("el archivo no tiene sonido", |l| l)));
    }
    let samples: Vec<i16> = bytes.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    drop(bytes);
    let points = if split { split_points(&samples) } else { vec![(0, samples.len())] };
    let mut pieces = vec![];
    for (n, (from, to)) in points.into_iter().enumerate() {
        let p = dir.join(format!("{n:04}.wav"));
        write_wav(&p, &samples[from..to]).map_err(|e| e.to_string())?;
        pieces.push((p, from as f64 / RATE as f64));
    }
    Ok((pieces, samples.len() as f64 / RATE as f64))
}

#[derive(Deserialize)]
struct AsrJson {
    result: Option<AsrResult>,
    #[serde(default)]
    transcription: Vec<Segment>,
}
#[derive(Deserialize)]
struct AsrResult {
    language: Option<String>,
}
#[derive(Deserialize)]
struct Segment {
    /// Cohere: palabras con sus tiempos.
    #[serde(default)]
    words: Vec<Token>,
    /// Whisper: trozos de palabra.
    #[serde(default)]
    tokens: Vec<Token>,
}
#[derive(Deserialize)]
struct Token {
    text: String,
    offsets: Offsets,
    #[serde(default = "one")]
    p: f32,
}
#[derive(Deserialize)]
struct Offsets {
    from: i64,
    to: i64,
}
fn one() -> f32 {
    1.0
}

fn to_words(segments: Vec<Segment>, at: f64, spaced: bool) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    for s in segments {
        let whole = !s.words.is_empty();
        for tok in if whole { s.words } else { s.tokens } {
            if tok.text.is_empty() || tok.text.starts_with("[_") {
                continue; // [_BEG_], [_TT_123]… marcas internas de Whisper
            }
            let (start, end) = (at + tok.offsets.from as f64 / 1000.0, at + tok.offsets.to as f64 / 1000.0);
            match words.last_mut() {
                // En Whisper, sin espacio delante es continuación de la anterior.
                Some(last) if !whole && !tok.text.starts_with(' ') => {
                    last.text.push_str(&tok.text);
                    last.end = last.end.max(end);
                    last.p = last.p.min(tok.p);
                }
                _ => {
                    let text = if whole && spaced { format!(" {}", tok.text) } else { tok.text };
                    words.push(Word { start, end, text, p: tok.p });
                }
            }
        }
    }
    words
}

/// Tarjeta gráfica dedicada que responde de verdad, o None. Las integradas
/// ("uma: 1") comparten la memoria del equipo y no siempre ganan al procesador.
pub fn gpu() -> Option<&'static str> {
    static GPU: OnceLock<Option<String>> = OnceLock::new();
    GPU.get_or_init(|| {
        let mut found = None;
        let mut cmd = Command::new(tools::path(Tool::AsrGpu).ok()?);
        cmd.arg("--diagnostics");
        proc::run(&mut cmd, &Cancel::default(), &mut |l| {
            if found.is_none() && l.starts_with("ggml_vulkan:") && l.contains("| uma: 0 |") {
                found = l.split(" = ").nth(1).and_then(|r| r.split(" (").next()).map(String::from);
            }
            false
        })
        .ok()?;
        tracing::info!("Gráfica para transcribir: {found:?}");
        found
    })
    .as_deref()
}

fn run_engine(exe: &Path, m: &ModelInfo, o: &Options, pieces: &[(PathBuf, f64)], cancel: &Cancel, progress: &mut dyn FnMut(&str, f64)) -> Result<(), String> {
    // Hilos: los núcleos disponibles, máximo 8 (más no acelera).
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let mut cmd = Command::new(exe);
    cmd.arg("-m").arg(models::path(m)).args(["-l", &o.language, "-ojf", "-pp", "-t", &threads.to_string()]);
    if m.family == Family::Whisper {
        // Un solo trozo, y sin -of le pondría otro nombre (audio.wav.json).
        cmd.arg("-of").arg(pieces[0].0.with_extension(""));
        if o.translate {
            cmd.arg("-tr");
        }
        if !o.prompt.trim().is_empty() {
            cmd.args(["--prompt", o.prompt.trim()]);
        }
    }
    // Con rutas cortas: un audio de muchas horas son cientos de trozos y
    // Windows no admite órdenes de más de 32.000 caracteres.
    cmd.current_dir(pieces[0].0.parent().unwrap_or(Path::new("."))).args(pieces.iter().filter_map(|(p, _)| p.file_name()));
    let (total, mut done) = (pieces.len() as f64, 0.0);
    let exit = proc::run(&mut cmd, cancel, &mut |line| {
        // Whisper avisa por porcentaje; Cohere, al acabar cada trozo.
        let pct = if line.starts_with("crispasr: transcribed ") {
            done += 1.0;
            Some(done / total)
        } else {
            line.split_once("progress = ").and_then(|(_, r)| r.trim().trim_end_matches('%').parse::<f64>().ok()).map(|p| p / 100.0)
        };
        if let Some(p) = pct {
            progress("Transcribiendo…", 30.0 + p.min(1.0) * 70.0);
        }
        pct.is_some()
    })?;
    if exit.ok && pieces.iter().all(|(p, _)| p.with_extension("json").is_file()) {
        return Ok(());
    }
    tracing::error!("Transcripción fallida ({:?}): {}", exit.code, exit.tail.join(" | "));
    Err(exit.code.and_then(platform::explain_exit_code).map(String::from).or_else(|| exit.tail.last().cloned()).unwrap_or_default())
}

pub fn transcribe(o: &Options, cancel: &Cancel, progress: &mut dyn FnMut(&str, f64)) -> Result<Transcript, String> {
    let m = models::find(&o.model).ok_or("Modelo desconocido.")?;
    if !models::is_installed(m) {
        return Err(format!("El modelo «{}» no está descargado.", m.name));
    }
    if !m.supports(&o.language) || (o.translate && m.family != Family::Whisper) {
        return Err(format!("«{}» no sirve para lo que pides. Elige un modelo Whisper.", m.name));
    }
    let cpu = tools::path(Tool::Asr)?;
    let work = TempDir::new("tr")?;

    // 1. Origen: de una URL se baja solo el audio, tal cual, sin recodificar.
    let (source, title, audio_path) = if is_url(&o.source) {
        let req: download::Request = serde_json::from_value(serde_json::json!({
            "url": o.source, "kind": "audio", "format": "best", "output_dir": work.0, "session": o.session
        }))
        .map_err(|e| e.to_string())?;
        let d = download::download("tr", &req, cancel, &mut |p| progress("Descargando el audio…", p.percent * 0.25))
            .map_err(|e| if e.category == CANCELLED { CANCELLED.into() } else { e.full_text() })?;
        (d.file, d.title.unwrap_or_else(|| o.source.clone()), None)
    } else {
        let p = PathBuf::from(&o.source);
        if !p.is_file() {
            return Err("El archivo ya no está en su sitio.".into());
        }
        (p.clone(), p.file_stem().unwrap_or_default().to_string_lossy().to_string(), Some(o.source.clone()))
    };

    // 2. Audio a 16 kHz mono, que es lo que esperan los modelos.
    progress("Preparando el audio…", 27.0);
    let (pieces, duration) = prepare_audio(&source, &work.0, m.family == Family::Cohere, cancel)?;

    // 3. Gráfica primero, si la hay; el procesador siempre de reserva.
    progress("Transcribiendo…", 30.0);
    let on_gpu = gpu().is_some() && {
        let r = run_engine(&tools::path(Tool::AsrGpu)?, m, o, &pieces, cancel, progress);
        cancel.check()?;
        r.map_err(|e| tracing::warn!("Con la gráfica no pudo ser ({e}); sigue el procesador")).is_ok()
    };
    if !on_gpu {
        run_engine(&cpu, m, o, &pieces, cancel, progress).map_err(|e| if e == CANCELLED { e } else { format!("La transcripción falló: {e}") })?;
    }

    // 4. Un solo texto con los tiempos del audio completo.
    let mut words = vec![];
    let mut language = o.language.clone();
    for (p, at) in &pieces {
        let raw = std::fs::read(p.with_extension("json")).map_err(|e| e.to_string())?;
        // Un carácter partido entre dos trozos no debe tirar toda la transcripción.
        let data: AsrJson = serde_json::from_str(&String::from_utf8_lossy(&raw)).map_err(|e| e.to_string())?;
        words.extend(to_words(data.transcription, *at, !matches!(o.language.as_str(), "ja" | "zh")));
        if let Some(l) = data.result.and_then(|r| r.language) {
            language = l;
        }
    }
    if words.is_empty() {
        return Err("No se oye ninguna voz en este audio.".into());
    }
    Ok(Transcript { words, language, source: title, audio_path, duration, edits: vec![] })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(json: &str, at: f64) -> Vec<Word> {
        to_words(serde_json::from_str::<AsrJson>(json).unwrap().transcription, at, true)
    }

    #[test]
    fn whisper_tokens_join_into_words() {
        let w = words(
            r#"{"result":{"language":"es"},"transcription":[{"tokens":[
            {"text":"[_BEG_]","offsets":{"from":0,"to":0},"p":1.0},
            {"text":" Hol","offsets":{"from":0,"to":200},"p":0.9},
            {"text":"a","offsets":{"from":200,"to":400},"p":0.8},
            {"text":" mundo","offsets":{"from":400,"to":900},"p":0.95}]}]}"#,
            0.0,
        );
        assert_eq!(w.len(), 2);
        assert_eq!((w[0].text.as_str(), w[0].end, w[0].p), (" Hola", 0.4, 0.8));
    }

    #[test]
    fn cohere_words_keep_the_time_of_their_piece() {
        let w = words(
            r#"{"transcription":[{"words":[{"text":"Buenos","offsets":{"from":140,"to":450}},{"text":"días.","offsets":{"from":450,"to":740}}],
            "tokens":[{"text":"x","offsets":{"from":-10,"to":-10}}]}]}"#,
            120.0,
        );
        assert_eq!(w.iter().map(|w| w.text.as_str()).collect::<String>(), " Buenos días.");
        assert!((w[0].start - 120.14).abs() < 1e-9);
    }

    #[test]
    fn long_audio_is_cut_in_silence_and_nothing_is_lost() {
        // 300 s de ruido con un silencio en el segundo 110.
        let mut s = vec![1000i16; 300 * RATE];
        s[110 * RATE..110 * RATE + RATE / 2].fill(0);
        let p = split_points(&s);
        assert!((p[0].1 as f64 / RATE as f64 - 110.25).abs() < 0.3, "{p:?}");
        assert_eq!((p[0].0, p.last().unwrap().1), (0, s.len()));
        assert!(p.windows(2).all(|w| w[0].1 == w[1].0));
        assert_eq!(split_points(&s[..50 * RATE]).len(), 1);
    }
}
