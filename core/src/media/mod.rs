//! Convertir, comprimir, cortar y subtitular video, audio e imágenes con FFmpeg.
//!
//! Regla principal: si no hace falta recodificar, no se recodifica. Copiar es
//! unas 20 veces más rápido y no pierde calidad.

pub mod extra;
pub mod gpu;

use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::download::unique;
use crate::proc::{self, Cancel, TempDir, CANCELLED};
use crate::tools::{self, Tool};
use crate::transcribe::{export, library, model::Granularity};

pub const VIDEO_EXT: &[&str] = &["mp4", "mkv", "mov", "avi", "webm", "wmv", "flv", "m4v", "mpg", "mpeg", "3gp", "ts", "mts"];
pub const AUDIO_EXT: &[&str] = &["mp3", "wav", "flac", "m4a", "aac", "ogg", "opus", "wma", "aiff", "alac"];
pub const IMAGE_EXT: &[&str] = &["jpg", "jpeg", "png", "webp", "avif", "bmp", "tif", "tiff", "heic", "heif", "gif"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaType {
    Video,
    Audio,
    Image,
}

pub fn media_type(path: &Path) -> Option<MediaType> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    if VIDEO_EXT.contains(&ext.as_str()) {
        Some(MediaType::Video)
    } else if AUDIO_EXT.contains(&ext.as_str()) {
        Some(MediaType::Audio)
    } else if IMAGE_EXT.contains(&ext.as_str()) {
        Some(MediaType::Image)
    } else {
        None
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    #[serde(default)]
    pub input: PathBuf,
    /// Formato destino: "mp4", "mp4 (hevc)", "webm (av1)", "mp3", "webp"…
    /// Vacío = el mismo formato que el original.
    #[serde(default)]
    pub format: String,
    /// none | medium | high | extreme
    #[serde(default = "none")]
    pub level: String,
    /// Peso máximo en MB (WhatsApp, Discord…). Solo video.
    #[serde(default)]
    pub target_mb: Option<f64>,
    /// None = junto al original.
    #[serde(default)]
    pub output_dir: Option<PathBuf>,
    /// Quedarse solo con este tramo, en segundos.
    #[serde(default)]
    pub start: Option<f64>,
    #[serde(default)]
    pub end: Option<f64>,
    /// Transcripción de la biblioteca que se incrusta como subtítulos.
    #[serde(default)]
    pub subtitles: Option<String>,
    #[serde(default)]
    pub style: SubtitleStyle,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SubtitleStyle {
    /// small | medium | large
    #[serde(default)]
    pub size: String,
    /// bottom | middle | top
    #[serde(default)]
    pub position: String,
    #[serde(default)]
    pub yellow: bool,
    /// Caja oscura detrás en vez de borde.
    #[serde(default)]
    pub boxed: bool,
}

fn none() -> String {
    "none".into()
}

fn v(args: &[&str]) -> Vec<String> {
    args.iter().map(|x| x.to_string()).collect()
}

/// Lo que hay dentro del archivo.
#[derive(Debug, Default)]
struct Probe {
    duration: f64,
    bytes: u64,
    video: String,
    /// Códec de la primera pista de sonido; en `sounds`, el de todas.
    audio: String,
    sounds: Vec<String>,
    /// Más de 8 bits por color (HDR, cámaras).
    deep: bool,
    /// Formato de color exacto ("yuv422p10le"…).
    pixels: String,
    /// Ancho entre alto, tal como se ve (contando si el móvil lo grabó girado).
    aspect: f64,
}

fn probe(input: &Path) -> Result<Probe, String> {
    let mut cmd = Command::new(tools::path(Tool::Ffprobe)?);
    cmd.args(["-v", "error", "-of", "json", "-show_entries", "format=duration,size:stream=codec_type,codec_name,pix_fmt,width,height:stream_disposition=attached_pic:stream_side_data=rotation"]).arg(input);
    let mut out = String::new();
    proc::run(&mut cmd, &Cancel::default(), &mut |l| {
        out.push_str(l);
        true
    })?;
    let j: serde_json::Value = serde_json::from_str(&out).map_err(|_| "No se pudo leer el archivo: está dañado o no es compatible.")?;
    let num = |k: &str| j["format"][k].as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
    let stream = |kind: &str| {
        j["streams"]
            .as_array()
            .into_iter()
            .flatten()
            // La carátula de un MP3 también es "video": no cuenta.
            .find(|s| s["codec_type"] == kind && s["disposition"]["attached_pic"] != 1)
            .cloned()
            .unwrap_or_default()
    };
    let (v, a) = (stream("video"), stream("audio"));
    let codec = |s: &serde_json::Value| s["codec_name"].as_str().unwrap_or_default().to_string();
    let mut aspect = v["width"].as_f64().unwrap_or(16.0) / v["height"].as_f64().unwrap_or(9.0).max(1.0);
    let rotated = v["side_data_list"].as_array().into_iter().flatten().filter_map(|d| d["rotation"].as_f64()).any(|r| r.abs() % 180.0 == 90.0);
    if rotated {
        aspect = 1.0 / aspect;
    }
    let sounds = j["streams"].as_array().into_iter().flatten().filter(|s| s["codec_type"] == "audio").map(codec).collect();
    let deep = v["pix_fmt"].as_str().is_some_and(|f| ["10le", "10be", "12le", "12be", "p010"].iter().any(|x| f.contains(x)));
    Ok(Probe { sounds, deep, pixels: v["pix_fmt"].as_str().unwrap_or_default().into(), duration: num("duration"), bytes: num("size") as u64, video: codec(&v), audio: codec(&a), aspect })
}

/// La línea de ffmpeg que de verdad explica el fallo.
fn relevant_error(lines: &[String]) -> String {
    let keys = ["error", "invalid", "no such", "failed", "unable", "unknown encoder", "not supported"];
    lines
        .iter()
        .rev()
        .find(|l| keys.iter().any(|k| l.to_lowercase().contains(k)))
        .or(lines.last())
        .cloned()
        .unwrap_or_else(|| "error desconocido".into())
}

/// Un trabajo en marcha: lo que comparten todas las llamadas a ffmpeg.
struct Run<'a> {
    job: &'a Job,
    seconds: f64,
    cancel: &'a Cancel,
    on: &'a mut dyn FnMut(f64),
    /// Carpeta desde la que corre ffmpeg (los subtítulos van con ruta relativa).
    cwd: Option<PathBuf>,
}

impl Run<'_> {
    /// `-ss/-to` delante de `-i`: salta directo al tramo, sin leer lo anterior.
    fn input(&self) -> Vec<String> {
        let mut a = vec![];
        for (flag, t) in [("-ss", self.job.start), ("-to", self.job.end)] {
            if let Some(t) = t {
                a.extend([flag.to_string(), t.to_string()]);
            }
        }
        a.extend(["-i".into(), self.job.input.display().to_string()]);
        a
    }

    /// Ejecuta ffmpeg hacia `out`. Si falla o se cancela, no deja nada a medias.
    fn ffmpeg(&mut self, args: &[String], out: &Path) -> Result<(), String> {
        let mut cmd = Command::new(tools::path(Tool::Ffmpeg)?);
        cmd.args(["-y", "-nostdin", "-hide_banner", "-loglevel", "error", "-nostats", "-progress", "pipe:1"]).args(args).arg(out);
        if let Some(d) = &self.cwd {
            cmd.current_dir(d);
        }
        let (seconds, on) = (self.seconds, &mut *self.on);
        let r = proc::run(&mut cmd, self.cancel, &mut |l| {
            if let Some(us) = l.strip_prefix("out_time_us=").and_then(|x| x.parse::<f64>().ok()) {
                if seconds > 0.0 {
                    on((us / 1e6 / seconds).clamp(0.0, 1.0));
                }
            }
            // El resto del bloque de progreso son líneas clave=valor sin espacios.
            l.split_once('=').is_some_and(|(k, _)| !k.contains(' '))
        });
        // FFmpeg también dice "bien" cuando no ha escrito nada.
        let empty = out.metadata().map_or(true, |m| m.len() == 0);
        let r = r.and_then(|e| match e.ok {
            true if empty => Err("No salió nada: el archivo está dañado o incompleto.".into()),
            true => Ok(()),
            false => Err(relevant_error(&e.tail)),
        });
        if r.is_err() {
            let _ = std::fs::remove_file(out);
        }
        r
    }

    /// Nombre de salida que nunca pisa un archivo: "video_comprimido (2).mp4".
    fn out(&self, suffix: &str, ext: &str) -> PathBuf {
        let j = self.job;
        let dir = j.output_dir.clone().unwrap_or_else(|| j.input.parent().map(Path::to_path_buf).unwrap_or_default());
        let cut = if j.start.is_some() || j.end.is_some() { "_corte" } else { "" };
        let stem = j.input.file_stem().unwrap_or_default().to_string_lossy();
        unique(&dir.join(format!("{stem}{cut}{suffix}.{ext}")))
    }
}

/// Reduce hasta `short` píxeles por el lado corto, sea horizontal o vertical.
fn scale(short: u32) -> String {
    format!("scale=w='if(gt(iw,ih),-2,min({short},iw))':h='if(gt(iw,ih),min({short},ih),-2)'")
}

/// H.264 no admite medidas impares (capturas de pantalla, recortes…).
const EVEN: &str = "scale=trunc(iw/2)*2:trunc(ih/2)*2";

/// Lo transparente, en blanco.
const WHITE: &str = "format=rgba,split[im][x];[x]drawbox=c=white:t=fill:replace=1[bg];[bg][im]overlay=format=rgb,format=rgb24";

/// Calidad (CRF) y tamaño por nivel de compresión.
fn level_params(level: &str) -> (u32, Option<u32>) {
    match level {
        "medium" => (28, None),
        "high" => (32, Some(720)),
        "extreme" => (36, Some(480)),
        _ => (22, None),
    }
}

/// ¿Cabe este códec en el contenedor sin recodificar?
fn fits(container: &str, wanted: &str, video: &str, audio: &str) -> (bool, bool) {
    let audio_ok = |list: &[&str]| audio.is_empty() || list.contains(&audio);
    match container {
        "mkv" => (true, true),
        "webm" => (video == wanted, audio_ok(&["opus", "vorbis"])),
        // MP4 significa "se ve en todas partes": solo H.264 (o HEVC si se pidió).
        "mp4" | "m4v" => (video == wanted, audio_ok(&["aac", "mp3"])),
        "mov" => (matches!(video, "h264" | "hevc" | "prores"), audio_ok(&["aac", "alac"]) || audio.starts_with("pcm_")),
        _ => (false, false),
    }
}

fn subtitle_filter(j: &Job, id: &str, dir: &Path, aspect: f64) -> Result<String, String> {
    let mut t = library::open(id)?;
    // Si además se corta, los tiempos se cuentan desde el inicio del corte.
    let (from, to) = (j.start.unwrap_or(0.0), j.end.unwrap_or(f64::MAX));
    let mut spans = t.corrected_words();
    t.edits.clear(); // ya van dentro de las palabras
    spans.retain(|w| w.end > from && w.start < to);
    for w in &mut spans {
        (w.start, w.end) = ((w.start - from).max(0.0), w.end - from);
    }
    t.words = spans;
    export::export(&t, "srt", &dir.join("subs.srt"), Granularity::Subtitle, true)?;
    let st = &j.style;
    let size = match st.size.as_str() { "small" => 14, "large" => 24, _ => 18 };
    // El tamaño va según el alto: en un vertical ocuparía media pantalla.
    let size = size as f64 * aspect.min(1.0);
    // force_style usa la numeración antigua de SSA: 6 arriba, 10 al centro.
    let align = match st.position.as_str() { "top" => 6, "middle" => 10, _ => 2 };
    let color = if st.yellow { "&H0000E6FF" } else { "&H00FFFFFF" };
    let edge = if st.boxed { "BorderStyle=3,Outline=3,OutlineColour=&H60000000" } else { "BorderStyle=1,Outline=1.5,OutlineColour=&H00000000" };
    Ok(format!("subtitles=subs.srt:force_style='FontName=Arial,Bold=1,Fontsize={size:.1},Alignment={align},MarginV=20,PrimaryColour={color},Shadow=0,{edge}'"))
}

fn video(r: &mut Run, p: &Probe) -> Result<PathBuf, String> {
    let j = r.job;
    let src_ext = j.input.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let fmt = if j.format.is_empty() { src_ext.clone() } else { j.format.to_lowercase() };
    // Video → MP3/WAV/…: sacar el audio, que es lo que se busca.
    if AUDIO_EXT.contains(&fmt.as_str()) {
        return audio(r, p);
    }
    if fmt == "gif" {
        return gif(r);
    }
    // Cortar sin pedir otro formato: tiene que salir lo mismo que entró, con su
    // códec, sus bits de color y su sonido.
    let faithful = j.format.is_empty() && j.level == "none" && j.target_mb.is_none() && j.subtitles.is_none();
    let (container, codec) = match fmt.as_str() {
        "mp4 (hevc)" => ("mp4", "hevc"),
        "webm" => ("webm", "vp9"),
        "webm (av1)" => ("webm", "av1"),
        c @ ("mkv" | "mov" | "m4v") => (c, "h264"),
        // AVI, WMV, MPG, 3GP… no llevan bien H.264: al comprimir salen en MP4.
        _ => ("mp4", "h264"),
    };
    let codec = match p.video.as_str() {
        c @ ("hevc" | "av1" | "vp9") if faithful && (container != "webm" || c != "hevc") => ["hevc", "av1", "vp9"].into_iter().find(|x| *x == c).unwrap_or(codec),
        _ => codec,
    };
    let tmp = TempDir::new("subs")?;
    let mut filters = vec![];
    if let Some(id) = &j.subtitles {
        filters.push(subtitle_filter(j, id, &tmp.0, p.aspect)?);
        r.cwd = Some(tmp.0.clone());
    }
    let limit = j.target_mb.map(|mb| (mb * 1024.0 * 1024.0) as u64);
    let small_enough = limit.is_none_or(|l| p.bytes > 0 && p.bytes <= l);
    let container = if limit.is_some() { "mp4" } else { container };
    // Si sale en el mismo contenedor, todo lo que traía cabe por fuerza.
    let same = faithful && container == src_ext;
    let video_fits = same || fits(container, codec, &p.video, "").0;
    // Se copian todas las pistas: tienen que caber todas, no solo la primera.
    let audio_fits = same || p.sounds.iter().all(|a| fits(container, codec, "", a).1);
    let audio_args = match (audio_fits, container) {
        (true, _) => v(&["-c:a", "copy"]),
        (_, "webm") => v(&["-c:a", "libopus", "-b:a", "128k"]),
        _ => v(&["-c:a", "aac", "-b:a", "160k"]),
    };
    let mut tail = v(&["-map", "0:v:0", "-map", "0:a?"]);
    match container {
        "mp4" | "mov" | "m4v" => tail.extend(v(&["-movflags", "+faststart"])), // empieza a verse antes de bajarse entero
        // Los subtítulos de un MP4 o WebM no caben tal cual en un MKV.
        "mkv" => tail.extend(v(&["-map", "0:s?", "-c:s", if matches!(src_ext.as_str(), "mp4" | "m4v" | "mov" | "webm") { "srt" } else { "copy" }])),
        _ => {}
    }
    let suffix = match (&j.subtitles, j.target_mb, j.level.as_str()) {
        (_, Some(mb), _) => format!("_{}MB", mb.round()),
        (Some(_), ..) => "_subtitulado".into(),
        (_, _, "none") => String::new(),
        _ => "_comprimido".into(),
    };
    let out = r.out(&suffix, container);

    // 1. Copiar sin tocar la calidad, si nada obliga a recodificar.
    if video_fits && small_enough && filters.is_empty() && (j.level == "none" || limit.is_some()) {
        let args = [r.input(), v(&["-c:v", "copy"]), audio_args.clone(), tail.clone(), v(&["-avoid_negative_ts", "make_zero"])].concat();
        match r.ffmpeg(&args, &out) {
            // Copiando solo se puede empezar en un fotograma clave, que puede
            // caer varios segundos antes: si se nota, se recodifica ese trozo.
            Ok(()) if j.start.is_none() || probe(&out)?.duration <= r.seconds + if faithful { 0.1 } else { 0.3 } => return Ok(out),
            Ok(()) => {}
            Err(e) if e == CANCELLED => return Err(e),
            Err(e) => tracing::warn!("No se pudo copiar, se recodifica: {e}"),
        }
    }
    if let Some(limit) = limit {
        return to_size(r, p, limit, filters, &tail, &out).map(|_| out);
    }

    // 2. Recodificar: gráfica si respondió en la detección; si no, procesador.
    let (crf, short) = if faithful { (17, None) } else { level_params(&j.level) };
    filters.extend(short.map(scale));
    filters.push(EVEN.into());
    // Las gráficas solo llevan bien 4:2:0 (y 10 bits en HEVC o AV1): lo demás, por procesador.
    let special = faithful && !matches!((codec, p.pixels.as_str()), (_, "yuv420p" | "yuvj420p" | "") | ("hevc" | "av1", "yuv420p10le"));
    let mut encoders: Vec<&str> = gpu::best_encoder(codec).filter(|_| !special).into_iter().collect();
    encoders.push(gpu::cpu_encoder(codec));
    let mut last = String::new();
    for enc in encoders {
        let mut args = [r.input(), v(&["-c:v", enc]), gpu::encoder_args(enc, crf)].concat();
        if special && matches!(codec, "h264" | "hevc") {
            args.extend(v(&["-pix_fmt", &p.pixels]));
        } else if codec == "h264" {
            args.extend(v(&["-pix_fmt", "yuv420p"])); // un original de 10 bits no se vería en muchos reproductores
        } else if faithful && p.deep {
            args.extend(v(&["-pix_fmt", if enc.starts_with("lib") { "yuv420p10le" } else { "p010le" }]));
        }
        if codec == "hevc" && container != "mkv" {
            args.extend(v(&["-tag:v", "hvc1"])); // sin esta marca no se abre en Apple
        }
        args.extend(["-vf".into(), filters.join(",")]);
        args.extend([audio_args.clone(), tail.clone()].concat());
        match r.ffmpeg(&args, &out) {
            // Comprimir y que pese más no es comprimir.
            Ok(()) if j.level != "none" && j.format.is_empty() && out.metadata().is_ok_and(|m| m.len() >= p.bytes) && j.start.is_none() && j.end.is_none() => {
                let _ = std::fs::remove_file(&out);
                last = "Este video ya está muy comprimido: con este nivel pesaría más que ahora. Prueba uno más fuerte.".into();
            }
            Ok(()) => return Ok(out),
            Err(e) if e == CANCELLED => return Err(e),
            Err(e) => {
                tracing::warn!("{enc} falló, se prueba el siguiente: {e}");
                last = e;
            }
        }
    }
    Err(last)
}

/// Que quepa en `limit` bytes: una pasada con tope de caudal y, si aun así se
/// pasa, otra ajustada a lo que falló.
fn to_size(r: &mut Run, p: &Probe, limit: u64, filters: Vec<String>, tail: &[String], out: &Path) -> Result<(), String> {
    if r.seconds <= 0.0 {
        return Err("No se pudo leer la duración del video.".into());
    }
    const AUDIO_KBPS: f64 = 96.0;
    // 3 % de margen para el contenedor.
    let mut kbps = limit as f64 * 8.0 / 1000.0 * 0.97 / r.seconds - AUDIO_KBPS;
    // El límite es un tope, no una meta: a 720p más no se nota.
    // Y bastante más que el original solo engordaría el archivo.
    let source = p.bytes as f64 * 8.0 / 1000.0 / p.duration.max(1.0);
    kbps = kbps.min(4000.0).min((source * 1.5).max(200.0));
    for _ in 0..3 {
        if kbps < 80.0 {
            return Err(format!(
                "El video es demasiado largo ({:.0} min) para caber en {:.0} MB. Córtalo o elige un tamaño mayor.",
                r.seconds / 60.0, limit as f64 / 1048576.0
            ));
        }
        let mut f = filters.clone();
        f.push(scale(if kbps < 500.0 { 480 } else { 720 }));
        f.push(EVEN.into());
        let args = [
            r.input(),
            v(&["-c:v", "libx264", "-preset", "faster", "-pix_fmt", "yuv420p", "-vf", &f.join(",")]),
            v(&["-b:v", &format!("{kbps:.0}k"), "-maxrate", &format!("{kbps:.0}k"), "-bufsize", &format!("{:.0}k", kbps * 2.0)]),
            v(&["-c:a", "aac", "-b:a", "96k"]),
            // Una sola pista: el cálculo cuenta una, y WhatsApp solo reproduce la primera.
            tail.iter().map(|x| if x == "0:a?" { "0:a:0?".into() } else { x.clone() }).collect(),
        ]
        .concat();
        r.ffmpeg(&args, out)?;
        let size = out.metadata().map_err(|e| e.to_string())?.len();
        if size <= limit {
            return Ok(());
        }
        kbps *= limit as f64 / size as f64 * 0.97;
    }
    let _ = std::fs::remove_file(out);
    Err("No se ha conseguido que quepa en ese tamaño. Elige uno mayor.".into())
}

/// GIF: 12 fps y 480 px con paleta propia; si no, pesa una barbaridad. La
/// paleta va en una pasada aparte: de una vez, guardaba el video entero en memoria.
fn gif(r: &mut Run) -> Result<PathBuf, String> {
    let tmp = TempDir::new("gif")?;
    let palette = tmp.0.join("paleta.png");
    let base = format!("fps=12,{}:flags=lanczos", scale(480));
    r.ffmpeg(&[r.input(), v(&["-vf", &format!("{base},palettegen")])].concat(), &palette)?;
    let out = r.out(if r.job.level == "none" { "" } else { "_comprimido" }, "gif");
    let args = [r.input(), v(&["-i", &palette.display().to_string(), "-lavfi", &format!("{base}[x];[x][1:v]paletteuse")])].concat();
    r.ffmpeg(&args, &out).map(|_| out)
}

fn audio(r: &mut Run, p: &Probe) -> Result<PathBuf, String> {
    let j = r.job;
    if p.audio.is_empty() {
        return Err("Este archivo no tiene sonido.".into());
    }
    let src_ext = j.input.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    if j.format.is_empty() && j.level == "none" && AUDIO_EXT.contains(&src_ext.as_str()) && src_ext != "alac" {
        // Solo cortar: el sonido se copia tal cual, con sus bits.
        let out = r.out("", &src_ext);
        // FLAC guarda la duración en la cabecera y al copiar quedaría la antigua;
        // volver a escribirlo no pierde nada.
        return r.ffmpeg(&[r.input(), v(&["-map", "0:a:0", "-c:a", if src_ext == "flac" { "flac" } else { "copy" }])].concat(), &out).map(|_| out);
    }
    let fmt = match if j.format.is_empty() { src_ext } else { j.format.to_lowercase() } {
        f if matches!(f.as_str(), "mp3" | "m4a" | "aac" | "ogg" | "opus") => f,
        // Comprimir un WAV o FLAC dejándolo en WAV no lo haría más pequeño.
        f if matches!(f.as_str(), "wav" | "flac") && (j.level == "none" || !j.format.is_empty()) => f,
        // Un "video" que solo tiene sonido.
        f if f.starts_with("webm") => "opus".to_string(),
        f if VIDEO_EXT.iter().any(|x| f.starts_with(x)) => "m4a".to_string(),
        _ => "mp3".to_string(),
    };
    let kbps = match j.level.as_str() {
        "medium" => 160,
        "high" => 128,
        "extreme" => 96,
        _ => 320,
    };
    let same = matches!((fmt.as_str(), p.audio.as_str()), ("mp3", "mp3") | ("m4a" | "aac", "aac") | ("opus" | "ogg", "opus") | ("flac", "flac"))
        && !(fmt == "flac" && (j.start.is_some() || j.end.is_some()));
    let codec = if same && j.level == "none" {
        v(&["-c:a", "copy"])
    } else {
        let lossy = |c: &str, top: u32| v(&["-c:a", c, "-b:a", &format!("{}k", kbps.min(top))]);
        match fmt.as_str() {
            "mp3" => lossy("libmp3lame", 320),
            "wav" => v(&["-c:a", "pcm_s16le"]),
            "flac" => v(&["-c:a", "flac"]),
            "m4a" | "aac" => lossy("aac", 256),
            "ogg" | "opus" => lossy("libopus", 192),
            other => return Err(format!("Formato de audio no soportado: {other}")),
        }
    };
    let out = r.out(if j.level == "none" { "" } else { "_comprimido" }, &fmt);
    let args = [r.input(), v(&["-vn"]), codec].concat();
    r.ffmpeg(&args, &out).map(|_| out)
}

fn image(r: &mut Run) -> Result<PathBuf, String> {
    let j = r.job;
    let src_ext = j.input.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let fmt = match if j.format.is_empty() { src_ext.clone() } else { j.format.to_lowercase() }.as_str() {
        // FFmpeg lee HEIC (fotos de iPhone) pero no lo escribe: se guarda en JPG.
        "jpeg" | "heic" | "heif" => "jpg".to_string(),
        // PNG no pierde calidad, así que tampoco peso; WebP conserva la transparencia.
        "png" if j.level != "none" && j.format.is_empty() => "webp".to_string(),
        "bmp" | "tif" | "tiff" if j.level != "none" && j.format.is_empty() => "jpg".to_string(),
        other => other.to_string(),
    };
    // Un GIF animado sigue animado: si no, se quedaría en su primer fotograma.
    let animated = src_ext == "gif";
    if animated && fmt == "gif" {
        return gif(r);
    }
    let quality = match j.level.as_str() {
        "medium" => 70,
        "high" => 50,
        "extreme" => 30,
        _ => 90,
    };
    let mut args = r.input();
    let mut filters = vec![];
    if quality < 60 {
        filters.push(scale(1080));
    }
    if matches!(fmt.as_str(), "jpg" | "bmp") && matches!(src_ext.as_str(), "png" | "webp" | "avif" | "gif" | "tif" | "tiff") {
        // Lo transparente queda blanco: JPG no tiene transparencia y salía negro.
        filters.push(WHITE.into());
    }
    if !(animated && fmt == "webp") {
        args.extend(v(&["-frames:v", "1"]));
    }
    match fmt.as_str() {
        // -q:v de JPG va de 2 (mejor) a 31 (peor).
        "jpg" => args.extend(v(&["-q:v", &(2 + (100 - quality) * 29 / 100).to_string()])),
        "webp" if animated => args.extend(v(&["-c:v", "libwebp_anim", "-loop", "0", "-quality", &quality.to_string()])),
        "webp" => args.extend(v(&["-c:v", "libwebp", "-quality", &quality.to_string()])),
        "avif" => args.extend(v(&["-c:v", "libaom-av1", "-still-picture", "1", "-crf", &(63 - quality * 63 / 100).to_string()])),
        "png" => args.extend(v(&["-compression_level", "9"])),
        "bmp" | "tif" | "tiff" | "gif" => {}
        other => return Err(format!("Formato de imagen no soportado: {other}")),
    }
    if !filters.is_empty() {
        args.extend(["-vf".into(), filters.join(",")]);
    }
    let out = r.out(if j.level == "none" { "" } else { "_comprimido" }, &fmt);
    r.ffmpeg(&args, &out).map(|_| out)
}

pub fn process(job: &Job, cancel: &Cancel, on: &mut dyn FnMut(f64)) -> Result<PathBuf, String> {
    if !job.input.is_file() {
        return Err("El archivo ya no está en su sitio.".into());
    }
    let kind = media_type(&job.input).ok_or("Tipo de archivo no reconocido.")?;
    let mut r = Run { job, seconds: 0.0, cancel, on, cwd: None };
    if kind == MediaType::Image {
        return image(&mut r).and_then(|f| smaller(job, f));
    }
    let p = probe(&job.input)?;
    r.seconds = (job.end.unwrap_or(p.duration).min(p.duration) - job.start.unwrap_or(0.0)).max(0.0);
    if r.seconds <= 0.0 && job.start.is_some() {
        return Err("El corte empieza después del final del video.".into());
    }
    if kind == MediaType::Video && !p.video.is_empty() { video(&mut r, &p) } else { audio(&mut r, &p).and_then(|f| smaller(job, f)) }
}

/// Comprimir y que pese igual o más no es comprimir: se dice y no se deja.
fn smaller(j: &Job, out: PathBuf) -> Result<PathBuf, String> {
    let size = |p: &Path| p.metadata().map(|m| m.len()).unwrap_or(0);
    // Un corte o un formato pedido a propósito valen pesen lo que pesen.
    if j.level != "none" && j.format.is_empty() && size(&out) >= size(&j.input) {
        let _ = std::fs::remove_file(&out);
        return Err("Este archivo ya está muy comprimido: con este nivel pesaría más que ahora. Prueba uno más fuerte.".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_and_containers() {
        assert_eq!(media_type(Path::new("a.MP4")), Some(MediaType::Video));
        assert_eq!(media_type(Path::new("a.heic")), Some(MediaType::Image));
        assert_eq!(media_type(Path::new("a.txt")), None);
        assert_eq!(fits("mp4", "h264", "h264", "aac"), (true, true));
        assert_eq!(fits("mp4", "h264", "hevc", "opus"), (false, false));
        assert_eq!(fits("mkv", "h264", "vp9", "opus"), (true, true));
    }
}

#[cfg(test)]
mod ffmpeg_tests {
    //! Necesitan vendor/bin: `MXP_TOOLS_DIR=… cargo test -- --ignored`.
    use super::*;
    use std::time::Instant;

    fn job(input: &Path, extra: serde_json::Value) -> Job {
        let mut j = extra;
        j["input"] = input.display().to_string().into();
        serde_json::from_value(j).unwrap()
    }

    fn go(input: &Path, extra: serde_json::Value) -> PathBuf {
        let j = job(input, extra);
        process(&j, &Cancel::default(), &mut |_| {}).unwrap_or_else(|e| panic!("{j:?}: {e}"))
    }

    fn make(dir: &Path, name: &str, args: &str) -> PathBuf {
        let out = dir.join(name);
        let ok = Command::new(tools::path(Tool::Ffmpeg).unwrap()).args(["-y", "-loglevel", "error"]).args(args.split(' ')).arg(&out).status().unwrap();
        assert!(ok.success());
        out
    }

    #[test]
    #[ignore]
    fn every_kind_of_job() {
        let dir = std::env::temp_dir().join("mxp media 100% ñandú");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let clip = make(&dir, "clip.mov", "-f lavfi -i testsrc=s=1280x720:d=12 -f lavfi -i sine=d=12 -shortest -c:v libx264 -g 24 -c:a aac");

        // Cambiar de contenedor copia: mismo códec y casi instantáneo.
        let t = Instant::now();
        let mp4 = go(&clip, serde_json::json!({"format": "mp4"}));
        assert!(t.elapsed().as_secs_f64() < 3.0);
        assert!((mp4.metadata().unwrap().len() as f64 / clip.metadata().unwrap().len() as f64 - 1.0).abs() < 0.05);
        // Mismo nombre de salida: no se pisa.
        assert_eq!(go(&clip, serde_json::json!({"format": "mp4"})).file_name().unwrap(), "clip (2).mp4");

        let cut = go(&clip, serde_json::json!({"format": "mp4", "start": 2.0, "end": 5.0}));
        assert!((probe(&cut).unwrap().duration - 3.0).abs() < 0.3, "{:?}", probe(&cut));
        let cut = go(&clip, serde_json::json!({"format": "mp4", "start": 2.5, "end": 5.5})); // lejos de un fotograma clave
        assert!((probe(&cut).unwrap().duration - 3.0).abs() < 0.3, "{:?}", probe(&cut));

        for f in ["webm", "gif", "mp3", "mkv", "mp4 (hevc)"] {
            assert!(go(&clip, serde_json::json!({"format": f})).metadata().unwrap().len() > 1000, "{f}");
        }

        // 10 bits y vertical → MP4 que se ve en cualquier parte.
        let ten = make(&dir, "diez.mkv", "-f lavfi -i testsrc2=s=1080x1920:d=6 -c:v libx265 -pix_fmt yuv420p10le -crf 12");
        let sized = go(&ten, serde_json::json!({"target_mb": 1.0}));
        assert!(sized.metadata().unwrap().len() <= 1024 * 1024, "no cupo en 1 MB");
        assert_eq!(probe(&sized).unwrap().video, "h264");

        // Subtítulos incrustados desde la biblioteca.
        let mut t = crate::transcribe::model::tests::sample();
        t.source = "prueba subs".into();
        let id = library::save_new(&t, "x").unwrap();
        let subs = go(&clip, serde_json::json!({"format": "mp4", "subtitles": id, "style": {"yellow": true, "boxed": true}}));
        library::delete(&[id]).unwrap();
        assert!(subs.to_string_lossy().contains("_subtitulado"));

        // Contenedores antiguos y audio sin pérdida: salen en algo que se abre en todas partes.
        let avi = make(&dir, "viejo.avi", "-f lavfi -i testsrc=s=640x360:d=4 -f lavfi -i sine=d=4 -shortest -c:v mpeg4 -q:v 1 -c:a mp3");
        assert_eq!(go(&avi, serde_json::json!({"level": "high"})).extension().unwrap(), "mp4");
        let wav = make(&dir, "voz.wav", "-f lavfi -i sine=d=20 -ac 2");
        let small = go(&wav, serde_json::json!({"level": "medium"}));
        assert!(small.extension().unwrap() == "mp3" && small.metadata().unwrap().len() < wav.metadata().unwrap().len() / 2);
        let silent = make(&dir, "mudo.mp4", "-f lavfi -i testsrc=s=640x360:d=3 -c:v libx264");
        go(&silent, serde_json::json!({"format": "webm"}));
        assert!(process(&job(&silent, serde_json::json!({"format": "mp3"})), &Cancel::default(), &mut |_| {}).unwrap_err().contains("sonido"));

        // Cortar deja lo mismo que entró: códec, 10 bits, todas las pistas y PCM de 24.
        let look = |f: &Path| { let p = probe(f).unwrap(); (p.video, p.deep, p.sounds, (p.duration * 10.0).round() / 10.0) };
        let cut = serde_json::json!({"start": 1.3, "end": 3.3});
        let deep = make(&dir, "hdr.mp4", "-f lavfi -i testsrc2=s=320x180:d=5 -f lavfi -i sine=d=5 -map 0 -map 1 -map 1 -c:v libx265 -x265-params log-level=error -pix_fmt yuv420p10le -c:a aac -shortest");
        assert_eq!(look(&go(&deep, cut.clone())), ("hevc".into(), true, vec!["aac".into(); 2], 2.0));
        let prores = make(&dir, "camara.mov", "-f lavfi -i testsrc2=s=320x180:d=5 -f lavfi -i sine=d=5 -c:v prores_ks -c:a pcm_s24le -shortest");
        assert_eq!(look(&go(&prores, cut.clone())), ("prores".into(), true, vec!["pcm_s24le".into()], 2.0));
        // Cámaras y editores: 4:2:2 de 10 bits aunque haya que recodificar, DNxHR y PCM en MP4.
        for (name, args, video, sound) in [
            ("422.mp4", "-c:v libx264 -pix_fmt yuv422p10le -g 250 -c:a aac", "h264 yuv422p10le", "aac"),
            ("422h.mp4", "-c:v libx265 -x265-params log-level=error:keyint=250 -pix_fmt yuv422p10le -c:a aac", "hevc yuv422p10le", "aac"),
            ("dnx.mov", "-c:v dnxhd -profile:v dnxhr_hq -pix_fmt yuv422p -c:a pcm_s24le", "dnxhd yuv422p", "pcm_s24le"),
            ("pcm.mp4", "-c:v libx264 -pix_fmt yuv420p -g 250 -c:a pcm_s16le", "h264 yuv420p", "pcm_s16le"),
        ] {
            let f = make(&dir, name, &format!("-f lavfi -i testsrc2=s=320x180:d=5 -f lavfi -i sine=d=5 {args} -shortest"));
            let p = probe(&go(&f, cut.clone())).unwrap();
            assert_eq!((format!("{} {}", p.video, p.pixels), p.audio, (p.duration * 10.0).round() / 10.0), (video.into(), sound.into(), 2.0), "{name}");
        }
        for (name, codec) in [("estudio.wav", "pcm_s24le"), ("mac.aiff", "pcm_s24be"), ("voz.flac", "flac")] {
            let f = make(&dir, name, &format!("-f lavfi -i sine=d=5 -c:a {codec}"));
            let out = go(&f, cut.clone());
            assert_eq!((out.extension(), look(&out).2, look(&out).3), (f.extension(), vec![codec.to_string()], 2.0), "{name}");
        }
        // Cuatro pistas (OBS) que no caben juntas, y una segunda que MP4 no admite.
        let obs = make(&dir, "obs.mkv", "-f lavfi -i testsrc2=s=640x360:d=60 -f lavfi -i sine=d=60 -map 0 -map 1 -map 1 -map 1 -map 1 -c:v libx264 -b:v 3000k -c:a aac -b:a 160k -shortest");
        let sent = go(&obs, serde_json::json!({"target_mb": 2.0}));
        assert!(sent.metadata().unwrap().len() <= 2 << 20 && look(&sent).2.len() == 1);
        let mixed = make(&dir, "mezcla.mkv", "-f lavfi -i testsrc2=s=320x180:d=3 -f lavfi -i sine=d=3 -map 0 -map 1 -map 1 -c:v libx264 -c:a:0 aac -c:a:1 pcm_s16le -shortest");
        assert_eq!(look(&go(&mixed, serde_json::json!({"format": "mp4"}))).2, ["aac", "aac"]);

        // Medidas impares, solo sonido en un MP4 y subtítulos de MP4 a MKV.
        let odd = make(&dir, "impar.webm", "-f lavfi -i testsrc=s=641x481:d=3 -c:v libvpx-vp9");
        go(&odd, serde_json::json!({"format": "mp4"}));
        go(&odd, serde_json::json!({"target_mb": 0.2}));
        let sound = make(&dir, "solo sonido.mp4", "-f lavfi -i sine=d=3 -c:a aac");
        assert_eq!(go(&sound, serde_json::json!({"format": "mp4"})).extension().unwrap(), "m4a");
        std::fs::write(dir.join("s.srt"), "1\n00:00:00,000 --> 00:00:02,000\nhola\n").unwrap();
        let srt = dir.join("s.srt").display().to_string();
        let subbed = dir.join("con subs.mp4");
        assert!(Command::new(tools::path(Tool::Ffmpeg).unwrap()).args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", "testsrc=d=3", "-i", &srt, "-c:v", "libx264", "-c:s", "mov_text"]).arg(&subbed).status().unwrap().success());
        go(&subbed, serde_json::json!({"format": "mkv"}));
        // Lo que ya cabe se copia: no engorda.
        let fits = go(&mp4, serde_json::json!({"target_mb": 16.0, "level": "medium"}));
        assert!(fits.metadata().unwrap().len() < mp4.metadata().unwrap().len() * 11 / 10);
        // Un GIF animado sigue siéndolo.
        let anim = make(&dir, "anim.gif", "-f lavfi -i testsrc=s=900x700:d=2:r=25");
        let frames = |f: &Path| {
            let o = Command::new(tools::path(Tool::Ffprobe).unwrap()).args(["-v", "error", "-count_frames", "-show_entries", "stream=nb_read_frames", "-of", "csv=p=0"]).arg(f).output().unwrap();
            String::from_utf8_lossy(&o.stdout).trim().trim_end_matches(',').parse::<u32>().unwrap()
        };
        assert!(frames(&go(&anim, serde_json::json!({"level": "medium"}))) > 10);
        go(&anim, serde_json::json!({"format": "webp"}));
        // Transparente → JPG con fondo blanco.
        let clear = make(&dir, "clara.png", "-f lavfi -i color=black@0:s=64x64,format=rgba -frames:v 1");
        let white = go(&clear, serde_json::json!({"format": "jpg"}));
        let o = Command::new(tools::path(Tool::Ffmpeg).unwrap()).args(["-v", "error", "-i"]).arg(&white).args(["-f", "rawvideo", "-pix_fmt", "gray", "-"]).output().unwrap();
        assert!(o.stdout.iter().all(|b| *b > 240), "{:?}", &o.stdout[..4]);

        let png = make(&dir, "foto.png", "-f lavfi -i testsrc=s=640x480 -frames:v 1");
        for f in ["jpg", "webp", "avif"] {
            assert!(go(&png, serde_json::json!({"format": f, "level": "medium"})).is_file());
        }

        // Cancelar no deja restos.
        let (c, before) = (Cancel::default(), std::fs::read_dir(&dir).unwrap().count());
        let c2 = c.clone();
        std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(900)); c2.cancel(); });
        assert_eq!(process(&job(&ten, serde_json::json!({"format": "webm (av1)", "level": "high"})), &c, &mut |_| {}).unwrap_err(), CANCELLED);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), before);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
