//! Fotos y carruseles con gallery-dl (GPL-2.0, siempre como programa aparte).
//!
//! yt-dlp solo entiende de video. Cuando un enlace no lo tiene, o el usuario
//! pide "Fotos", se usa este motor: baja todas las imágenes de la publicación.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use super::errors::{classify, DownloadError};
use super::info::{self, Info};
use super::{cancelled, engine_missing, safe_name, unique, Done, Progress, Request, Session};
use crate::proc::{self, Cancel, CANCELLED};
use crate::tools::{self, Tool};
use crate::{logs, platform};

/// Un perfil puede tener miles: más que esto de una vez hace que el sitio bloquee.
const MAX: u32 = 500;

fn command(session: &Session, args: &[&str]) -> Result<Command, DownloadError> {
    let mut cmd = Command::new(tools::path(Tool::GalleryDl).map_err(engine_missing)?);
    cmd.args(["--config-ignore", "--no-input", "--no-colors"]).env("PYTHONUTF8", "1").env("PYTHONIOENCODING", "utf-8");
    if let Some(f) = session.file.as_ref().filter(|f| f.is_file()) {
        cmd.arg("--cookies").arg(f);
    } else if let Some(b) = session.browser.as_ref().filter(|b| !b.is_empty()) {
        cmd.args(["--cookies-from-browser", b]);
    }
    cmd.args(args);
    Ok(cmd)
}

fn failed(e: String) -> DownloadError {
    if e == CANCELLED { cancelled() } else { engine_missing(e) }
}

fn nothing_found() -> DownloadError {
    classify("no media found")
}

/// Título de la publicación o, si no tiene, quién la hizo.
fn title_of(meta: &Value) -> Option<String> {
    let text = |v: &Value| v.as_str().map(|s| s.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|s| !s.is_empty());
    ["title", "content", "description", "text", "caption"].iter().find_map(|k| text(&meta[*k])).or_else(|| author_of(meta))
}

fn author_of(meta: &Value) -> Option<String> {
    ["author", "user", "username", "fullname", "uploader"].iter().find_map(|k| {
        let v = &meta[*k];
        let v = if v.is_object() { ["name", "handle", "nick", "username"].iter().map(|n| &v[*n]).find(|x| x.is_string())? } else { v };
        v.as_str().filter(|s| !s.is_empty()).map(String::from)
    })
}

/// Resume la salida de `gallery-dl -j`: [[2, carpeta], [3, url, archivo], [-1, error]…].
fn summarize(json: &str) -> Result<Info, DownloadError> {
    let v: Value = serde_json::from_str(json).map_err(|_| nothing_found())?;
    let rows = v.as_array().map(Vec::as_slice).unwrap_or_default();
    let of = |kind: i64| rows.iter().filter(move |r| r[0] == kind);
    let files: Vec<&Value> = of(3).collect();
    let Some(first) = files.first() else {
        return Err(match of(-1).next() {
            Some(e) => classify(&format!("{}: {}", e[1]["error"].as_str().unwrap_or_default(), e[1]["message"].as_str().unwrap_or_default())),
            None => nothing_found(),
        });
    };
    let is_image = |r: &&&Value| r[2]["extension"].as_str().is_some_and(|e| matches!(e, "jpg" | "jpeg" | "png" | "webp" | "gif"));
    Ok(Info {
        title: title_of(&first[2]).map(|t| t.chars().take(160).collect()),
        uploader: author_of(&first[2]),
        thumbnail: files.iter().find(is_image).and_then(|r| r[1].as_str()).map(String::from),
        extractor_key: first[2]["category"].as_str().map(|c| c[..1].to_uppercase() + &c[1..]),
        photos: files.len() as u32,
        ..Default::default()
    })
}

pub fn analyze(url: &str, session: &Session, cancel: &Cancel) -> Result<Info, DownloadError> {
    let mut out = String::new();
    // -q: sin avisos mezclados con el JSON (los errores vienen dentro de él).
    let mut cmd = command(session, &["-q", "-j", "--range", "1-100", "--", url])?;
    proc::run(&mut cmd, cancel, &mut |l| {
        out.push_str(l);
        true
    })
    .map_err(failed)?;
    summarize(&out)
}

/// Baja las fotos a `work` y las deja en su sitio: sueltas si es una, en una
/// carpeta con el título si son varias.
pub fn download(r: &Request, work: &Path, cancel: &Cancel, on: &mut dyn FnMut(&Progress)) -> Result<Done, DownloadError> {
    let total = info::photos(&r.url, &r.session).max(1);
    let mut p = Progress::default();
    on(&p);
    let mut got = 0;
    let range = format!("1-{MAX}");
    let mut cmd = command(&r.session, &["--windows-filenames", "--write-info-json", "--range", &range, "-D"])?;
    cmd.arg(work).arg("--").arg(&r.url);
    let exit = proc::run(&mut cmd, cancel, &mut |l| {
        // Cada archivo terminado se anuncia con su ruta.
        let ours = Path::new(l.trim_start_matches("# ")).starts_with(work);
        if ours {
            got += 1;
            p.percent = (got as f64 / total.max(got) as f64 * 100.0).min(99.0);
            on(&p);
        }
        ours
    })
    .map_err(failed)?;

    let meta: Value = crate::store::read_json(&work.join("info.json")).unwrap_or_default();
    let mut files: Vec<PathBuf> = std::fs::read_dir(work)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|f| f.is_file() && f.file_name().is_some_and(|n| n != "info.json") && f.extension().is_some_and(|e| e != "part"))
        .collect();
    files.sort();
    if files.is_empty() {
        tracing::warn!("gallery-dl falló: {}", logs::redact(&exit.tail.join(" | ")));
        return Err(match exit.tail.iter().rev().find(|l| l.contains("[error]")) {
            Some(l) => classify(l),
            None if exit.ok => nothing_found(),
            None => engine_missing(exit.code.and_then(platform::explain_exit_code).unwrap_or("se cerró sin dar explicaciones").into()),
        });
    }
    let title = title_of(&meta).or_else(|| info::host_of(&r.url)).unwrap_or_else(|| "Fotos".into());
    let short: String = title.chars().take(80).collect();
    let io = |e: std::io::Error| classify(&e.to_string());
    let file = if let [one] = files.as_slice() {
        let to = unique(&r.output_dir.join(one.file_name().unwrap_or_default()));
        std::fs::rename(one, &to).map_err(io)?;
        to
    } else {
        let folder = unique(&r.output_dir.join(safe_name(&short)));
        std::fs::create_dir_all(&folder).map_err(io)?;
        for f in &files {
            std::fs::rename(f, folder.join(f.file_name().unwrap_or_default())).map_err(io)?;
        }
        folder
    };
    Ok(Done { title: Some(short), file })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn carousel_error_and_empty() {
        let i = summarize(
            r#"[[2,{"category":"bluesky"}],[3,"https://x/v.mp4",{"extension":"mp4","category":"bluesky","text":"Hola\n mundo","author":{"handle":"nasa"}}],
               [3,"https://x/2.jpg",{"extension":"jpg"}]]"#,
        )
        .unwrap();
        assert_eq!((i.photos, i.title.as_deref(), i.uploader.as_deref()), (2, Some("Hola mundo"), Some("nasa")));
        assert_eq!((i.thumbnail.as_deref(), i.extractor_key.as_deref()), (Some("https://x/2.jpg"), Some("Bluesky")));
        let e = summarize(r#"[[-1,{"error":"AuthRequired","message":"'authenticated cookies' needed"}]]"#).unwrap_err();
        assert_eq!(e.category, "session");
        assert_eq!(summarize("[]").unwrap_err().category, "no_video");
    }
}
