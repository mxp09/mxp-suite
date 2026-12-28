//! Modelos de transcripción: catálogo, cuáles hay en disco y descarga verificada.
//! Misma carpeta que la 3.x y la 4.x: los modelos de Whisper ya bajados sirven.

use std::path::PathBuf;

use serde::Serialize;

use crate::proc::Cancel;
use crate::{net, paths};

/// Idiomas de Cohere Transcribe 2. Para el resto está Whisper.
const COHERE_LANGUAGES: &[&str] = &["ar", "de", "el", "en", "es", "fr", "it", "ja", "ko", "nl", "pl", "pt", "vi", "zh"];
const WHISPER_REPO: &str = "ggerganov/whisper.cpp";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    Cohere,
    Whisper,
}

#[derive(Clone, Copy, Serialize)]
pub struct ModelInfo {
    pub key: &'static str,
    pub file: &'static str,
    pub bytes: u64,
    #[serde(skip)]
    pub sha256: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    #[serde(skip)]
    pub repo: &'static str,
    pub family: Family,
}

impl ModelInfo {
    pub fn supports(&self, language: &str) -> bool {
        self.family == Family::Whisper || language == "auto" || COHERE_LANGUAGES.contains(&language)
    }
}

pub const MODELS: &[ModelInfo] = &[
    ModelInfo { key: "nano", file: "cohere-transcribe-2-nano-q8_0.gguf", bytes: 504_498_240,
        sha256: "190d17c4cc5eb57cea55d4b8dae41ec1c033c6f7e8a7bd1efcd526d0cc4e9037",
        name: "Rápido (Cohere 2 Nano)", description: "Muy rápido en cualquier PC, 14 idiomas",
        repo: "cstr/cohere-transcribe-2.0-nano-GGUF", family: Family::Cohere },
    ModelInfo { key: "cohere2", file: "cohere-transcribe-2-q4_k.gguf", bytes: 1_251_917_792,
        sha256: "1d20179c4e6a1025b88be8b688e0fd3889064d81e78ba035c5dc9d1e1a722960",
        name: "Máxima calidad (Cohere 2)", description: "El que menos se equivoca, 14 idiomas. Mejor con tarjeta gráfica",
        repo: "cstr/cohere-transcribe-2.0-GGUF", family: Family::Cohere },
    ModelInfo { key: "tiny", file: "ggml-tiny.bin", bytes: 77_691_713,
        sha256: "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21",
        name: "Whisper Tiny", description: "Pruebas o PCs muy lentos (poca precisión)",
        repo: WHISPER_REPO, family: Family::Whisper },
    ModelInfo { key: "base", file: "ggml-base.bin", bytes: 147_951_465,
        sha256: "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
        name: "Whisper Base", description: "Rápido, voz clara y notas",
        repo: WHISPER_REPO, family: Family::Whisper },
    ModelInfo { key: "small", file: "ggml-small.bin", bytes: 487_601_967,
        sha256: "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
        name: "Whisper Small", description: "Equilibrado",
        repo: WHISPER_REPO, family: Family::Whisper },
    ModelInfo { key: "turbo-q5", file: "ggml-large-v3-turbo-q5_0.bin", bytes: 574_041_195,
        sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
        name: "Whisper turbo comprimido", description: "Para idiomas que los de arriba no tienen",
        repo: WHISPER_REPO, family: Family::Whisper },
    ModelInfo { key: "medium", file: "ggml-medium.bin", bytes: 1_533_763_059,
        sha256: "6c14d5adee5f86394037b4e4e8b59f1673b6cee10e3cf0b11bbdbee79c156208",
        name: "Whisper Medium", description: "Alta precisión, más lento (pesado)",
        repo: WHISPER_REPO, family: Family::Whisper },
    ModelInfo { key: "turbo", file: "ggml-large-v3-turbo.bin", bytes: 1_624_555_275,
        sha256: "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
        name: "Whisper turbo", description: "Precisión máxima a buena velocidad (pesado)",
        repo: WHISPER_REPO, family: Family::Whisper },
    ModelInfo { key: "large", file: "ggml-large-v3.bin", bytes: 3_095_033_483,
        sha256: "64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2",
        name: "Whisper Large-v3", description: "Precisión máxima, el más lento (pesado)",
        repo: WHISPER_REPO, family: Family::Whisper },
];

pub fn find(key: &str) -> Option<&'static ModelInfo> {
    MODELS.iter().find(|m| m.key == key)
}

pub fn path(m: &ModelInfo) -> PathBuf {
    paths::models_dir().join(m.file)
}

/// Instalado = está y con el tamaño exacto (una descarga cortada no cuenta).
pub fn is_installed(m: &ModelInfo) -> bool {
    std::fs::metadata(path(m)).map(|md| md.len() == m.bytes).unwrap_or(false)
}

#[derive(Serialize)]
pub struct ModelStatus {
    #[serde(flatten)]
    pub info: ModelInfo,
    pub installed: bool,
    /// Idiomas que entiende; None = todos.
    pub languages: Option<&'static [&'static str]>,
}

pub fn list() -> Vec<ModelStatus> {
    MODELS.iter().map(|m| ModelStatus { info: *m, installed: is_installed(m), languages: (m.family == Family::Cohere).then_some(COHERE_LANGUAGES) }).collect()
}

pub fn delete(key: &str) -> std::io::Result<()> {
    match find(key) {
        Some(m) if path(m).exists() => std::fs::remove_file(path(m)),
        _ => Ok(()),
    }
}

/// Descarga (hasta 3 GB) que se retoma si se corta y se comprueba al final.
pub fn download(key: &str, cancel: &Cancel, progress: &mut dyn FnMut(u64, u64)) -> Result<(), String> {
    let m = find(key).ok_or("modelo desconocido")?;
    let part = path(m).with_extension("part");
    let url = format!("https://huggingface.co/{}/resolve/main/{}", m.repo, m.file);
    net::download(&url, &part, m.sha256, cancel, progress)?;
    std::fs::rename(&part, path(m)).map_err(|e| e.to_string())
}
