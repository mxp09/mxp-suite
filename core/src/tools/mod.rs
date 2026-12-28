//! Herramientas externas (ffmpeg, yt-dlp, deno y el motor de transcripción).
//!
//! Regla de la casa desde la 3.x: una herramienta no cuenta como instalada
//! porque el archivo exista, sino porque **se ejecuta y responde**. Y si no
//! responde, se dice por qué en palabras que entienda cualquiera.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use wait_timeout::ChildExt;

use crate::{paths, platform};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tool {
    Ffmpeg,
    Ffprobe,
    YtDlp,
    Deno,
    /// Fotos y carruseles.
    GalleryDl,
    /// Motor de transcripción con el procesador.
    Asr,
    /// El mismo, con tarjeta gráfica (Vulkan).
    AsrGpu,
}

impl Tool {
    pub const ALL: [Tool; 7] = [Tool::Ffmpeg, Tool::Ffprobe, Tool::YtDlp, Tool::Deno, Tool::GalleryDl, Tool::Asr, Tool::AsrGpu];

    /// Sin gráfica compatible se transcribe con el procesador, y sin el motor
    /// de fotos funciona todo lo demás: no impiden instalar.
    pub fn essential(self) -> bool {
        !matches!(self, Tool::AsrGpu | Tool::GalleryDl)
    }

    pub fn exe(self) -> &'static str {
        match self {
            Tool::Ffmpeg => "ffmpeg/ffmpeg.exe",
            Tool::Ffprobe => "ffmpeg/ffprobe.exe",
            // En carpeta: arranca en 1,2 s; el .exe único se descomprime cada vez (2,5-4 s).
            Tool::YtDlp => "yt-dlp/yt-dlp.exe",
            Tool::Deno => "deno.exe",
            Tool::GalleryDl => "gallery-dl.exe",
            Tool::Asr if std::arch::is_x86_feature_detected!("avx2") => "asr/cpu/crispasr.exe",
            Tool::Asr => "asr/legacy/crispasr.exe", // procesadores antiguos
            Tool::AsrGpu => "asr/vulkan/crispasr.exe",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Tool::Ffmpeg => "FFmpeg (conversión de video y audio)",
            Tool::Ffprobe => "FFprobe (lectura de archivos de video)",
            Tool::YtDlp => "Motor de descarga (yt-dlp)",
            Tool::Deno => "Deno (necesario para YouTube)",
            Tool::GalleryDl => "Motor de fotos (gallery-dl)",
            Tool::Asr => "Motor de transcripción",
            Tool::AsrGpu => "Transcripción con tarjeta gráfica",
        }
    }

    fn version_args(self) -> &'static [&'static str] {
        match self {
            Tool::Ffmpeg | Tool::Ffprobe => &["-version"],
            _ => &["--version"],
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct ToolStatus {
    pub tool: Tool,
    pub label: &'static str,
    pub ok: bool,
    pub path: Option<PathBuf>,
    pub version: Option<String>,
    /// Por qué no funciona, en lenguaje llano. None si funciona.
    pub problem: Option<String>,
}

/// Sitios donde buscar, por orden. El PATH del sistema NO se usa a propósito:
/// en la 3.x un ffmpeg viejo del usuario podía colarse y romper conversiones.
///
/// Manda la copia del instalador, salvo yt-dlp y gallery-dl: esos se actualizan
/// solos (los sitios cambian cada pocas semanas) y su copia nueva vive en la
/// carpeta del usuario. La otra carpeta queda de reserva si la primera falla.
fn candidates(tool: Tool) -> Vec<PathBuf> {
    let user = paths::user_bin_dir().join(tool.exe());
    let bundled = paths::bundled_bin_dir().join(tool.exe());
    if matches!(tool, Tool::YtDlp | Tool::GalleryDl) { vec![user, bundled] } else { vec![bundled, user] }
}

/// Ejecuta `exe args` y devuelve la primera línea de salida, o el motivo del fallo.
pub fn probe(exe: &Path, args: &[&str], timeout: Duration) -> Result<String, String> {
    if !exe.is_file() {
        return Err("no está el archivo (¿lo borró el antivirus?)".into());
    }
    let mut cmd = Command::new(exe);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    platform::hide_console(&mut cmd);
    let mut child = cmd.spawn().map_err(|e| platform::explain_spawn_error(&e))?;
    let status = match child.wait_timeout(timeout).map_err(|e| e.to_string())? {
        Some(s) => s,
        None => {
            let _ = child.kill();
            return Err(format!("no respondió en {} s", timeout.as_secs()));
        }
    };
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !status.success() {
        let code = status.code().unwrap_or(-1);
        return Err(platform::explain_exit_code(code)
            .map(str::to_string)
            .unwrap_or_else(|| format!("terminó con error (código {code:#x})")));
    }
    // Unos escriben la versión por stdout y otros (whisper-cli) por stderr.
    let text = format!("{}
{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let line = text.lines().find(|l| l.to_lowercase().contains("version")).or_else(|| text.lines().find(|l| !l.trim().is_empty()));
    Ok(line.unwrap_or("").trim().to_string())
}

/// Herramientas ya comprobadas en esta sesión. Arrancar yt-dlp solo para
/// preguntarle la versión cuesta 2 s: se hace una vez, no en cada enlace.
static FOUND: Mutex<Option<HashMap<Tool, PathBuf>>> = Mutex::new(None);

/// Ruta lista para usar, o por qué no se puede.
pub fn path(tool: Tool) -> Result<PathBuf, String> {
    let known = FOUND.lock().unwrap().as_ref().and_then(|m| m.get(&tool).cloned());
    // Un antivirus puede llevársela a mitad de sesión: si falta, se vuelve a buscar.
    if let Some(p) = known.filter(|p| p.is_file()) {
        return Ok(p);
    }
    let s = check(tool);
    s.path.ok_or_else(|| format!("{} no funciona en este PC ({}). Reinstala MXP Suite.", tool.label(), s.problem.unwrap_or_default()))
}

/// Tras actualizarla: que se vuelva a buscar.
pub fn forget(tool: Tool) {
    if let Some(m) = FOUND.lock().unwrap().as_mut() {
        m.remove(&tool);
    }
}

/// Primera versión que funciona de la herramienta. Si ninguna, el motivo de la última.
pub fn check(tool: Tool) -> ToolStatus {
    let mut last_problem = None;
    for path in candidates(tool) {
        match probe(&path, tool.version_args(), Duration::from_secs(20)) {
            Ok(version) => {
                FOUND.lock().unwrap().get_or_insert_default().insert(tool, path.clone());
                return ToolStatus {
                    tool,
                    label: tool.label(),
                    ok: true,
                    path: Some(path),
                    version: Some(version),
                    problem: None,
                }
            }
            // Que no exista en la carpeta de usuario es lo normal; solo cuenta
            // el motivo si de verdad había algo que no arrancó.
            Err(p) if path.is_file() || last_problem.is_none() => last_problem = Some(p),
            Err(_) => {}
        }
    }
    tracing::warn!("{} no disponible: {:?}", tool.exe(), last_problem);
    ToolStatus { tool, label: tool.label(), ok: false, path: None, version: None, problem: last_problem }
}

pub fn check_all() -> Vec<ToolStatus> {
    // En paralelo: arrancar ffmpeg/yt-dlp en frío tarda ~1 s cada uno.
    let handles: Vec<_> = Tool::ALL.iter().map(|&t| std::thread::spawn(move || check(t))).collect();
    handles.into_iter().map(|h| h.join().expect("hilo de comprobación")).collect()
}
