//! Biblioteca de transcripciones: cada una se guarda en cuanto termina, con
//! las correcciones del usuario, y no se pierde al cerrar la app.
//!
//! Dos archivos por transcripción: `<id>.json` (palabras y correcciones) y
//! `<id>.meta.json` (ficha y texto, para listar y buscar sin leer lo grande).

use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use super::model::Transcript;
use crate::{paths, store};

// Escribir una corrección mientras se exporta o se borra: de uno en uno.
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Meta {
    pub id: String,
    pub title: String,
    pub date: String,
    pub duration: f64,
    pub language: String,
    pub model: String,
    /// En disco, el texto entero; al listar, solo el principio.
    pub text: String,
}

/// Los id los pone la app (números): cualquier otra cosa no toca el disco.
fn path(id: &str, meta: bool) -> Result<PathBuf, String> {
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
        return Err("Transcripción desconocida.".into());
    }
    Ok(paths::transcripts_dir().join(format!("{id}.{}", if meta { "meta.json" } else { "json" })))
}

fn write(id: &str, t: &Transcript, meta: &Meta) -> Result<(), String> {
    let err = |e: std::io::Error| format!("No se pudo guardar la transcripción: {e}");
    store::write_json(&path(id, false)?, t).map_err(err)?;
    store::write_json(&path(id, true)?, meta).map_err(err)
}

fn full_text(t: &Transcript) -> String {
    t.sentences().iter().map(|s| s.text()).collect::<Vec<_>>().join(" ")
}

pub fn save_new(t: &Transcript, model: &str) -> Result<String, String> {
    let _g = LOCK.lock().unwrap();
    let now = chrono::Local::now();
    let mut id = now.format("%Y%m%d-%H%M%S-%3f").to_string();
    while path(&id, false)?.exists() {
        id.push('0');
    }
    let meta = Meta {
        id: id.clone(), title: t.source.clone(), date: now.format("%Y-%m-%d %H:%M").to_string(),
        duration: t.duration, language: t.language.clone(), model: model.into(), text: full_text(t),
    };
    write(&id, t, &meta)?;
    Ok(id)
}

pub fn open(id: &str) -> Result<Transcript, String> {
    store::read_json(&path(id, false)?).ok_or_else(|| "Esa transcripción ya no está.".into())
}

/// Guarda la corrección de una frase.
pub fn edit(id: &str, sentence: usize, text: &str) -> Result<(), String> {
    let _g = LOCK.lock().unwrap();
    let mut t = open(id)?;
    t.edit(sentence, text)?;
    let mut meta: Meta = store::read_json(&path(id, true)?).ok_or("Esa transcripción ya no está.")?;
    meta.text = full_text(&t);
    write(id, &t, &meta)
}

/// De la más nueva a la más vieja; con `query`, solo las que la contienen
/// (sin distinguir mayúsculas ni acentos).
pub fn list(query: &str) -> Vec<Meta> {
    let q = fold(query.trim());
    let mut v: Vec<Meta> = std::fs::read_dir(paths::transcripts_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".meta.json"))
        .filter_map(|e| store::read_json::<Meta>(&e.path()))
        .filter(|m| q.is_empty() || fold(&m.title).contains(&q) || fold(&m.text).contains(&q))
        .collect();
    v.sort_by(|a, b| b.id.cmp(&a.id));
    for m in &mut v {
        m.text = m.text.chars().take(160).collect();
    }
    v
}

fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            c => c,
        })
        .collect()
}

pub fn delete(ids: &[String]) -> Result<(), String> {
    let _g = LOCK.lock().unwrap();
    for id in ids {
        for p in [path(id, true)?, path(id, false)?] {
            match std::fs::remove_file(p) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
                _ => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_edit_search_delete() {
        let mut t = super::super::model::tests::sample();
        t.source = "Prueba biblioteca zzqx".into();
        let id = save_new(&t, "tiny").unwrap();
        edit(&id, 0, "Canción corregida.").unwrap();
        assert_eq!(open(&id).unwrap().sentences()[0].text(), "Canción corregida.");
        assert!(list("cancion CORREGIDA").iter().any(|m| m.id == id));
        assert!(edit(&id, 99, "x").is_err());
        assert!(open("..\\settings").is_err());
        delete(std::slice::from_ref(&id)).unwrap();
        assert!(open(&id).is_err());
    }
}
