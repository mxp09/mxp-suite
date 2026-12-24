//! ¿Hay encoder de GPU que funcione? No se adivina por la marca: se prueba
//! codificando de verdad un clip mínimo, y solo se confía en el que responde.
//! El resultado se guarda una semana (por si cambias de tarjeta).

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::{paths, tools};

const CANDIDATES: &[(&str, &[&str])] = &[
    ("h264", &["h264_nvenc", "h264_qsv", "h264_amf"]),
    ("hevc", &["hevc_nvenc", "hevc_qsv", "hevc_amf"]),
    ("av1", &["av1_nvenc", "av1_qsv", "av1_amf"]),
];
const CACHE_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

pub fn cpu_encoder(codec: &str) -> &'static str {
    match codec {
        "hevc" => "libx265",
        "av1" => "libsvtav1",
        "vp9" => "libvpx-vp9",
        _ => "libx264",
    }
}

/// Parámetros de calidad/velocidad correctos para cada encoder. `crf` está en
/// la escala de x264: los de gráfica gastan más bits con el mismo número
/// (medido en AMF: 1,8x), así que se les pide un poco menos.
pub fn encoder_args(encoder: &str, crf: u32) -> Vec<String> {
    let q = &crf.to_string();
    let g = &(crf + 5).to_string();
    let v: Vec<&str> = match encoder {
        "libsvtav1" => vec!["-preset", "8", "-crf", g],
        "libvpx-vp9" => vec!["-b:v", "0", "-crf", g, "-row-mt", "1", "-deadline", "good", "-cpu-used", "4"],
        e if e.ends_with("_nvenc") => vec!["-preset", "p4", "-rc", "vbr", "-cq", g],
        e if e.ends_with("_qsv") => vec!["-global_quality", g],
        e if e.ends_with("_amf") => vec!["-quality", "balanced", "-rc", "cqp", "-qp_i", g, "-qp_p", g],
        _ => vec!["-preset", "veryfast", "-crf", q],
    };
    v.into_iter().map(String::from).collect()
}

#[derive(Serialize, Deserialize, Default)]
struct Cache {
    checked_at: u64,
    working: HashMap<String, String>,
}

/// 320×240 a propósito: con 64×64 AMF daba un falso "no hay GPU" (resolución
/// por debajo de su mínimo), medido en una RX 6700 XT real en la 3.x.
fn probe(encoder: &str) -> bool {
    let Ok(ff) = tools::path(tools::Tool::Ffmpeg) else { return false };
    let args = ["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=black:s=320x240:d=0.2", "-frames:v", "5", "-c:v", encoder, "-f", "null", "-"];
    tools::probe(&ff, &args, Duration::from_secs(8)).is_ok()
}

fn detect() -> HashMap<String, String> {
    let path = paths::app_data_dir().join("gpu-encoders.json");
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Some(c) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Cache>(&b).ok()) {
        if now.saturating_sub(c.checked_at) < CACHE_MAX_AGE.as_secs() {
            return c.working;
        }
    }
    let mut working = HashMap::new();
    for (codec, encoders) in CANDIDATES {
        if let Some(e) = encoders.iter().find(|e| probe(e)) {
            working.insert(codec.to_string(), e.to_string());
        }
    }
    tracing::info!("Encoders de GPU que responden: {working:?}");
    let _ = std::fs::write(&path, serde_json::to_vec(&Cache { checked_at: now, working: working.clone() }).unwrap_or_default());
    working
}

pub fn best_encoder(codec: &str) -> Option<&'static str> {
    static CELL: OnceLock<HashMap<String, String>> = OnceLock::new();
    let found = CELL.get_or_init(detect).get(codec)?;
    CANDIDATES.iter().flat_map(|(_, e)| e.iter()).find(|e| *e == found).copied()
}
