//! Qué hay detrás de un enlace: vista previa inmediata, análisis completo
//! (que la descarga reutiliza) y listas que llegan poco a poco.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::errors::{classify, DownloadError};
use super::{base_args, photos, run, with_fallbacks, Session};
use crate::net;
use crate::proc::Cancel;

/// Los enlaces directos de YouTube caducan a las 6 h; con 1 h hay margen.
const CACHE_AGE: Duration = Duration::from_secs(3600);

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Info {
    pub title: Option<String>,
    #[serde(default)]
    pub thumbnail: Option<String>,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub uploader: Option<String>,
    #[serde(default)]
    pub extractor_key: Option<String>,
    /// El enlace es una lista, un canal o una publicación con varios videos.
    #[serde(default)]
    pub is_playlist: bool,
    /// Calidades que existen de verdad (lado corto), de mayor a menor.
    #[serde(default)]
    pub qualities: Vec<u32>,
    /// No es un video: cuántas fotos tiene (hasta 100).
    #[serde(default)]
    pub photos: u32,
}

#[derive(Default)]
struct Known {
    full: HashMap<String, (Instant, PathBuf, Info)>,
}

static KNOWN: Mutex<Option<Known>> = Mutex::new(None);

fn key(url: &str, s: &Session) -> String {
    format!("{:x}", Sha256::digest(format!("{url}\n{:?}\n{:?}", s.browser, s.file)))[..24].to_string()
}

fn known(url: &str, s: &Session) -> Option<(PathBuf, Info)> {
    let g = KNOWN.lock().unwrap();
    let (at, path, info) = g.as_ref()?.full.get(&key(url, s))?;
    (at.elapsed() < CACHE_AGE && path.is_file()).then(|| (path.clone(), info.clone()))
}

/// Cuántas fotos tenía el enlace al analizarlo (0 = no se sabe).
pub fn photos(url: &str, s: &Session) -> u32 {
    known(url, s).map(|(_, i)| i.photos).unwrap_or(0)
}

fn remember(url: &str, s: &Session, json: &str, info: &Info) {
    let path = cache_dir().join(format!("{}.json", key(url, s)));
    if std::fs::create_dir_all(cache_dir()).and_then(|_| std::fs::write(&path, json)).is_ok() {
        KNOWN.lock().unwrap().get_or_insert_default().full.insert(key(url, s), (Instant::now(), path, info.clone()));
    }
}

/// Análisis ya hecho y reciente de este enlace, listo para --load-info-json.
pub fn cached(url: &str, s: &Session) -> Option<PathBuf> {
    known(url, s).filter(|(_, i)| !i.is_playlist && i.photos == 0).map(|(p, _)| p)
}

fn cache_dir() -> PathBuf {
    std::env::temp_dir().join("mxp_info")
}

/// Al arrancar: lo de sesiones anteriores ya no sirve.
pub fn clear_cache() {
    let _ = std::fs::remove_dir_all(cache_dir());
}

fn summarize(v: &serde_json::Value) -> Info {
    let mut i: Info = serde_json::from_value(v.clone()).unwrap_or_default();
    i.is_playlist = v["_type"] == "playlist";
    let mut q: Vec<u32> = v["formats"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["vcodec"].as_str().is_some_and(|c| c != "none"))
        .filter_map(|f| Some(f["height"].as_u64()?.min(f["width"].as_u64().unwrap_or(u64::MAX)) as u32))
        .collect();
    q.sort_unstable_by(|a, b| b.cmp(a));
    q.dedup();
    i.qualities = q;
    i
}

/// Análisis completo con yt-dlp. Para una lista solo mira el primer elemento:
/// lo justo para saber que es una lista y cómo se llama.
pub fn analyze(url: &str, session: &Session, cancel: &Cancel) -> Result<Info, DownloadError> {
    if let Some((_, i)) = known(url, session) {
        return Ok(i);
    }
    let json = with_fallbacks(cancel, |exe, imp| {
        let mut a = base_args(session, imp);
        a.extend(["-J", "--no-playlist", "--flat-playlist", "-I", "1:1", "--", url].map(String::from));
        let mut out = String::new();
        run(exe, &a, cancel, &mut |l| {
            let ours = l.starts_with('{');
            if ours {
                out = l.to_string();
            }
            ours
        })?;
        Ok(out)
    });
    let json = match json {
        Ok(j) => j,
        // Sin video: ¿serán fotos?
        Err(e) if ["no_video", "unsupported", "no_formats", "unknown"].contains(&e.category.as_str()) => {
            return match photos::analyze(url, session, cancel) {
                Ok(i) => {
                    remember(url, session, "", &i);
                    Ok(i)
                }
                Err(p) if p.category == "session" => Err(p),
                Err(_) => Err(e),
            };
        }
        Err(e) => return Err(e),
    };
    let v: serde_json::Value = serde_json::from_str(&json).map_err(|e| classify(&e.to_string()))?;
    let info = summarize(&v);
    remember(url, session, &json, &info);
    Ok(info)
}

fn percent_encode(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// Título y miniatura en décimas de segundo, preguntando al propio sitio por
/// su servicio público de incrustar (oEmbed). None = no lo ofrece.
pub fn quick(url: &str) -> Option<Info> {
    const SITES: &[(&[&str], &str)] = &[
        (&["youtube.com", "youtu.be"], "https://www.youtube.com/oembed?format=json&url="),
        (&["tiktok.com"], "https://www.tiktok.com/oembed?url="),
        (&["vimeo.com"], "https://vimeo.com/api/oembed.json?url="),
        (&["soundcloud.com"], "https://soundcloud.com/oembed?format=json&url="),
        (&["dailymotion.com"], "https://www.dailymotion.com/services/oembed?format=json&url="),
    ];
    let host = host_of(url)?;
    let (_, api) = SITES.iter().find(|(hosts, _)| hosts.iter().any(|h| host == *h || host.ends_with(&format!(".{h}"))))?;
    let body = net::get_text(&format!("{api}{}", percent_encode(url))).map_err(|e| tracing::info!("Sin vista previa rápida: {e}")).ok()?;
    let v: serde_json::Value = serde_json::from_str(&body).ok()?;
    let text = |k: &str| v[k].as_str().filter(|s| !s.is_empty()).map(String::from);
    Some(Info { title: Some(text("title")?), thumbnail: text("thumbnail_url"), uploader: text("author_name"), ..Default::default() })
}

pub fn host_of(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?.split(':').next()?;
    (!host.is_empty()).then(|| host.to_lowercase())
}

/// Un video de una lista, tal como lo enseña el selector.
#[derive(Clone, Debug, Serialize)]
pub struct Entry {
    pub url: String,
    pub title: String,
    pub duration: Option<f64>,
    pub item: Option<u32>,
}

#[derive(Deserialize)]
struct RawEntry {
    #[serde(rename = "_type")]
    kind: Option<String>,
    url: Option<String>,
    title: Option<String>,
    duration: Option<f64>,
    playlist_index: Option<u32>,
}

fn parse_entry(line: &str, page: &str) -> Option<Entry> {
    let e: RawEntry = serde_json::from_str(line.strip_prefix("MXPITEM ")?).ok()?;
    // Con enlace propio se descarga suelto. Los de un carrusel comparten la
    // página: se distinguen por su posición.
    let own = matches!(e.kind.as_deref(), Some("url" | "url_transparent"));
    let url = e.url.filter(|u| own && u.starts_with("http"));
    Some(Entry {
        item: if url.is_some() { None } else { e.playlist_index },
        title: e.title.unwrap_or_else(|| url.clone().unwrap_or_else(|| format!("Elemento {}", e.playlist_index.unwrap_or(1)))),
        url: url.unwrap_or_else(|| page.to_string()),
        duration: e.duration,
    })
}

/// Recorre una lista o canal entregando cada video en cuanto se conoce.
pub fn playlist(url: &str, session: &Session, cancel: &Cancel, on: &mut dyn FnMut(Entry)) -> Result<(), DownloadError> {
    let mut any = false;
    with_fallbacks(cancel, |exe, imp| {
        let mut a = base_args(session, imp);
        a.extend(
            ["--yes-playlist", "--flat-playlist", "--lazy-playlist", "--ignore-errors", "--print",
             "MXPITEM %(.{_type,url,title,duration,playlist_index})j", "--", url]
                .map(String::from),
        );
        let r = run(exe, &a, cancel, &mut |l| match parse_entry(l, url) {
            Some(e) => {
                any = true;
                on(e);
                true
            }
            None => false,
        });
        // Un video privado en medio de la lista no invalida los demás.
        if any && !cancel.is_set() { Ok(()) } else { r }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        assert_eq!(host_of("https://www.YouTube.com/watch?v=1").as_deref(), Some("www.youtube.com"));
        assert_eq!(host_of("http://a@b.com:80/x").as_deref(), Some("b.com"));
        assert_eq!(host_of("file:///c:/x"), None);
    }

    #[test]
    fn vertical_qualities_use_the_short_side() {
        let i = summarize(&serde_json::json!({"title":"t","formats":[
            {"vcodec":"avc1","width":1080,"height":1920},{"vcodec":"avc1","width":608,"height":1080},{"vcodec":"none","height":null}]}));
        assert_eq!(i.qualities, [1080, 608]);
        assert!(!i.is_playlist);
    }

    #[test]
    fn entries() {
        let e = parse_entry(r#"MXPITEM {"_type":"url","url":"https://y.com/1","title":"Uno","duration":3,"playlist_index":1}"#, "p").unwrap();
        assert_eq!((e.url.as_str(), e.item), ("https://y.com/1", None));
        let e = parse_entry(r#"MXPITEM {"_type":"video","url":"https://cdn/x.mp4","title":"Foto","playlist_index":2}"#, "https://i.com/p/1").unwrap();
        assert_eq!((e.url.as_str(), e.item), ("https://i.com/p/1", Some(2)));
    }
}

#[cfg(test)]
mod net_tests {
    #[test]
    #[ignore]
    fn photo_posts_are_downloaded_whole() {
        let dir = std::env::temp_dir().join("mxp fotos ñ");
        let _ = std::fs::remove_dir_all(&dir);
        let url = std::env::var("MXP_PHOTO_URL").unwrap_or("https://www.pinterest.com/pin/99360735500167749/".into());
        let i = super::analyze(&url, &Default::default(), &Default::default()).unwrap();
        println!("{i:?}");
        assert!(i.photos > 0);
        let r = serde_json::from_value(serde_json::json!({"url": url, "kind": "photos", "format": "fotos", "output_dir": dir})).unwrap();
        let d = crate::download::download("t", &r, &Default::default(), &mut |_| {}).unwrap();
        let n = if d.file.is_dir() { std::fs::read_dir(&d.file).unwrap().count() } else { 1 };
        println!("{:?} {n}", d.file);
        assert_eq!(n, i.photos as usize);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "quedaron restos");
    }

    use super::*;

    #[test]
    #[ignore]
    fn video_with_mix_list_is_one_video() {
        let u = "https://www.youtube.com/watch?v=R0kBGOYid_o&list=RDR0kBGOYid_o";
        assert!(quick(u).unwrap().title.unwrap().contains("Farruko"));
        let i = analyze(u, &Session::default(), &Cancel::default()).unwrap();
        assert!(!i.is_playlist && i.qualities.contains(&720), "{i:?}");
        assert!(cached(u, &Session::default()).is_some());
    }

    #[test]
    #[ignore]
    fn channel_streams_entries() {
        let u = "https://www.youtube.com/@YouTube/videos";
        assert!(analyze(u, &Session::default(), &Cancel::default()).unwrap().is_playlist);
        let c = Cancel::default();
        let mut n = 0;
        let _ = playlist(u, &Session::default(), &c, &mut |_| {
            n += 1;
            if n == 40 {
                c.cancel();
            }
        });
        assert!(n >= 40);
    }
}
