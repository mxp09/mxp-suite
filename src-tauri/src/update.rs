//! Actualizaciones: de la app (instalador nuevo) y del motor yt-dlp.
//!
//! App: mismo contrato que la 3.x (mxp_common/updater.py) para que ambas
//! convivan en el repo compartido: solo cuentan los releases con un
//! instalador "MXP_Downloader_Setup*.exe", y nada se ejecuta si su SHA-256 no
//! coincide con el SHA256SUMS.txt publicado (falla en cerrado). Desde la 5.0
//! ese archivo además va firmado: aunque alguien robara la cuenta donde se
//! publica, sin la clave privada no puede colar otro instalador.
//!
//! yt-dlp: los sitios cambian cada pocas semanas; un motor viejo = errores
//! 403. Se comprueba como mucho cada 6 h y la copia nueva va a la carpeta del
//! usuario (la del instalador puede no ser escribible).

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::proc::{self, Cancel};
use crate::{net, paths, tools};

const REPO: &str = "mxp09/mxp-suite";
const ASSET_PREFIX: &str = "MXP_Downloader_Setup";
/// Clave pública de scripts/sign.py (Ed25519).
const PUBLIC_KEY: &str = "MPyiULpVFi65k7V8EMMNk2sVOmBTCbnmi/ibs09hMpM=";
const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Busca el hash de `name` en un archivo de sumas "hash  nombre".
fn find_sum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        let (h, n) = (it.next()?, it.next()?);
        (n.trim_start_matches('*') == name).then(|| h.trim_start_matches('\u{feff}').to_lowercase())
    })
}

fn parse_version(s: &str) -> Vec<u64> {
    s.trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    let (mut a, mut b) = (parse_version(candidate), parse_version(current));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}

// ── App ──────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Serialize)]
pub struct UpdateInfo {
    pub version: String,
    pub notes: String,
    pub size: u64,
    #[serde(skip)]
    url: String,
    #[serde(skip)]
    asset: String,
    #[serde(skip)]
    sums_url: Option<String>,
    #[serde(skip)]
    sig_url: Option<String>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
}

fn parse_release(r: Release) -> Option<UpdateInfo> {
    if r.draft || r.prerelease {
        return None;
    }
    let installer = r.assets.iter().find(|a| a.name.starts_with(ASSET_PREFIX) && a.name.to_lowercase().ends_with(".exe"))?;
    let re = regex::Regex::new(r"(\d+(?:\.\d+)+)").unwrap();
    let asset_url = |name: &str| r.assets.iter().find(|a| a.name == name).map(|a| a.browser_download_url.clone());
    let version = re.captures(&r.tag_name).or_else(|| re.captures(&installer.name))?[1].to_string();
    Some(UpdateInfo {
        version,
        notes: r.body.as_deref().unwrap_or_default().trim().to_string(),
        size: installer.size,
        url: installer.browser_download_url.clone(),
        asset: installer.name.clone(),
        sums_url: asset_url("SHA256SUMS.txt"),
        sig_url: asset_url("SHA256SUMS.txt.sig"),
    })
}

/// La versión más nueva publicada para esta app, si es más nueva que la actual.
pub fn check_app() -> Result<Option<UpdateInfo>, String> {
    let body = net::get_text(&format!("https://api.github.com/repos/{REPO}/releases?per_page=30"))?;
    let releases: Vec<Release> = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let best = releases
        .into_iter()
        .filter_map(parse_release)
        .filter(|u| is_newer(&u.version, env!("CARGO_PKG_VERSION")))
        .max_by(|a, b| parse_version(&a.version).cmp(&parse_version(&b.version)));
    Ok(best)
}

fn signature_ok(data: &[u8], sig: &str, key: &str) -> bool {
    use base64::{prelude::BASE64_STANDARD, Engine};
    use ed25519_dalek::{Signature, VerifyingKey};
    let decode = |s: &str| BASE64_STANDARD.decode(s.trim()).ok();
    (|| {
        let key = VerifyingKey::from_bytes(&decode(key)?.try_into().ok()?).ok()?;
        let sig = Signature::from_slice(&decode(sig)?).ok()?;
        key.verify_strict(data, &sig).ok()
    })()
    .is_some()
}

/// Descarga el instalador, lo verifica y lo lanza. Quien llame debe cerrar la
/// app justo después (no se puede sobrescribir un .exe en ejecución).
pub fn install_app(u: &UpdateInfo, on: &mut dyn FnMut(u64, u64)) -> Result<(), String> {
    const NOT_SIGNED: &str = "La actualización no lleva la firma de MXP Suite: no se instala.";
    let (sums_url, sig_url) = u.sums_url.as_ref().zip(u.sig_url.as_ref()).ok_or(NOT_SIGNED)?;
    let sums = net::get_text(sums_url)?;
    if !signature_ok(sums.as_bytes(), &net::get_text(sig_url)?, PUBLIC_KEY) {
        return Err(NOT_SIGNED.into());
    }
    // Un instalador viejo pero bien firmado no puede hacerse pasar por nuevo.
    if !u.asset.contains(&format!("v{}.exe", u.version)) {
        return Err("El instalador publicado no corresponde a esa versión.".into());
    }
    let expected = find_sum(&sums, &u.asset).ok_or("El instalador no aparece en SHA256SUMS.txt.")?;
    // Carpeta nueva y propia: nadie ha podido dejar ahí una DLL esperando.
    let dir = proc::TempDir::new("update")?;
    let dest = dir.0.join(&u.asset);
    net::download(&u.url, &dest, &expected, &Cancel::default(), on)?;
    std::process::Command::new(&dest).current_dir(&dir.0).spawn().map_err(|e| format!("No se pudo abrir el instalador: {e}"))?;
    std::mem::forget(dir); // el instalador aún la necesita
    Ok(())
}

// ── yt-dlp ───────────────────────────────────────────────────────────────────

#[derive(Serialize, Deserialize, Default)]
struct EngineState {
    last_check: u64,
    #[serde(default)]
    nightly_check: u64,
    #[serde(default)]
    photos_check: u64,
}

fn state_path() -> PathBuf {
    paths::app_data_dir().join("engine-update.json")
}

fn load_state() -> EngineState {
    crate::store::read_json(&state_path()).unwrap_or_default()
}

fn save_state(st: &EngineState) {
    let _ = crate::store::write_json(&state_path(), st);
}

fn latest_tag(repo: &str) -> Result<String, String> {
    let j: serde_json::Value =
        serde_json::from_str(&net::get_text(&format!("https://api.github.com/repos/{repo}/releases/latest"))?).map_err(|e| e.to_string())?;
    j["tag_name"].as_str().map(String::from).ok_or_else(|| "respuesta inesperada de GitHub".into())
}

/// Baja yt-dlp (versión en carpeta), lo comprueba y lo deja en `target`.
fn install_ytdlp(repo: &str, tag: &str, target: &Path) -> Result<(), String> {
    const ASSET: &str = "yt-dlp_win.zip";
    let base = format!("https://github.com/{repo}/releases/download/{tag}/");
    let expected = find_sum(&net::get_text(&format!("{base}SHA2-256SUMS"))?, ASSET).ok_or("sin huella publicada para yt-dlp")?;
    let work = proc::TempDir::new("ytdlp")?;
    let zip = work.0.join(ASSET);
    net::download(&format!("{base}{ASSET}"), &zip, &expected, &Cancel::default(), &mut |_, _| {})?;
    let fresh = target.with_extension("new");
    let _ = std::fs::remove_dir_all(&fresh);
    std::fs::create_dir_all(&fresh).map_err(|e| e.to_string())?;
    // tar.exe viene con Windows desde 2018 y sabe abrir ZIP.
    let tar = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into())).join("System32\\tar.exe");
    let mut cmd = std::process::Command::new(tar);
    cmd.arg("-xf").arg(&zip).arg("-C").arg(&fresh);
    let ok = proc::run(&mut cmd, &Cancel::default(), &mut |_| false)?.ok;
    // Solo se queda si arranca de verdad aquí (antivirus, CPU, lo que sea).
    let checked = if ok { tools::probe(&fresh.join("yt-dlp.exe"), &["--version"], Duration::from_secs(30)).map(drop) } else { Err("no se pudo descomprimir".into()) };
    if let Err(e) = checked {
        let _ = std::fs::remove_dir_all(&fresh);
        return Err(format!("el yt-dlp nuevo no arranca: {e}"));
    }
    // Apartar y no borrar: con una descarga en marcha, borrar se quedaría a
    // medias y dejaría un yt-dlp roto. Renombrar es todo o nada.
    let old = target.with_extension("old");
    let _ = std::fs::remove_dir_all(&old);
    if target.exists() {
        std::fs::rename(target, &old).map_err(|e| format!("hay una descarga usándolo: {e}"))?;
    }
    let r = std::fs::rename(&fresh, target).map_err(|e| e.to_string());
    if r.is_err() {
        let _ = std::fs::rename(&old, target);
    }
    let _ = std::fs::remove_dir_all(&old);
    r
}

/// Actualiza yt-dlp si hay versión nueva. Sin red o si algo falla, no pasa
/// nada: se sigue con el que hay.
pub fn update_ytdlp_if_stale(force: bool) -> Result<Option<String>, String> {
    let _ = std::fs::remove_file(paths::user_bin_dir().join("yt-dlp.exe")); // el de la 3.x y la 4.0
    let mut st = load_state();
    if !force && now().saturating_sub(st.last_check) < CHECK_EVERY.as_secs() {
        return Ok(None);
    }
    let current = tools::check(tools::Tool::YtDlp).version.unwrap_or_default();
    let tag = latest_tag("yt-dlp/yt-dlp")?;
    st.last_check = now();
    save_state(&st);
    if !is_newer(&tag, &current) {
        return Ok(None);
    }
    install_ytdlp("yt-dlp/yt-dlp", &tag, &paths::user_bin_dir().join("yt-dlp"))?;
    tools::forget(tools::Tool::YtDlp);
    tracing::info!("yt-dlp actualizado a {tag}");
    Ok(Some(tag))
}

/// Lo mismo para gallery-dl, que publica en Codeberg y es un solo exe.
pub fn update_gallerydl_if_stale() -> Result<(), String> {
    let mut st = load_state();
    if now().saturating_sub(st.photos_check) < CHECK_EVERY.as_secs() {
        return Ok(());
    }
    const API: &str = "https://codeberg.org/api/v1/repos/mikf/gallery-dl/releases/latest";
    let j: serde_json::Value = serde_json::from_str(&net::get_text(API)?).map_err(|e| e.to_string())?;
    let tag = j["tag_name"].as_str().ok_or("respuesta inesperada de Codeberg")?;
    st.photos_check = now();
    save_state(&st);
    let current = tools::check(tools::Tool::GalleryDl).version.unwrap_or_default();
    if !is_newer(tag, &current) {
        return Ok(());
    }
    const ASSET: &str = "gallery-dl.exe";
    let base = format!("https://codeberg.org/mikf/gallery-dl/releases/download/{tag}/");
    let expected = find_sum(&net::get_text(&format!("{base}SHA256SUMS"))?, ASSET).ok_or("sin huella publicada para gallery-dl")?;
    let target = paths::user_bin_dir().join(ASSET);
    let fresh = paths::user_bin_dir().join("gallery-dl.new.exe");
    std::fs::create_dir_all(paths::user_bin_dir()).map_err(|e| e.to_string())?;
    net::download(&format!("{base}{ASSET}"), &fresh, &expected, &Cancel::default(), &mut |_, _| {})?;
    if let Err(e) = tools::probe(&fresh, &["--version"], Duration::from_secs(30)) {
        let _ = std::fs::remove_file(&fresh);
        return Err(format!("el gallery-dl nuevo no arranca: {e}"));
    }
    std::fs::rename(&fresh, &target).map_err(|e| e.to_string())?;
    tools::forget(tools::Tool::GalleryDl);
    tracing::info!("gallery-dl actualizado a {tag}");
    Ok(())
}

/// El yt-dlp de hoy ("nightly"): trae los arreglos días antes. Se baja solo si
/// el normal ha fallado, y se renueva como mucho una vez al día.
pub fn nightly_ytdlp() -> Result<PathBuf, String> {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = ONE_AT_A_TIME.lock().unwrap();
    let dir = paths::user_bin_dir().join("yt-dlp-nightly");
    let exe = dir.join("yt-dlp.exe");
    let mut st = load_state();
    if exe.is_file() && now().saturating_sub(st.nightly_check) < 24 * 3600 {
        return Ok(exe);
    }
    const REPO: &str = "yt-dlp/yt-dlp-nightly-builds";
    let r = latest_tag(REPO).and_then(|tag| install_ytdlp(REPO, &tag, &dir));
    st.nightly_check = now();
    save_state(&st);
    match r {
        Err(e) if !exe.is_file() => Err(e),
        _ => Ok(exe), // mejor el de ayer que ninguno
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(is_newer("4.0.0", "3.2.1"));
        assert!(is_newer("3.10.0", "3.9.9"));
        assert!(is_newer("v1.33.0", "1.32.23") && !is_newer("v1.32.23", "1.32.23")); // gallery-dl
        assert!(!is_newer("3.2.1", "3.2.1"));
        assert!(is_newer("3.2.1.1", "3.2.1"));
    }

    #[test]
    fn only_our_signature_is_accepted() {
        use base64::{prelude::BASE64_STANDARD, Engine};
        use ed25519_dalek::{Signer, SigningKey};
        let k = SigningKey::from_bytes(&[7; 32]);
        let public = BASE64_STANDARD.encode(k.verifying_key().to_bytes());
        let sig = BASE64_STANDARD.encode(k.sign(b"datos").to_bytes());
        assert!(signature_ok(b"datos", &format!("{sig}\n"), &public));
        assert!(!signature_ok(b"otros", &sig, &public));
        assert!(!signature_ok(b"datos", &sig, PUBLIC_KEY)); // firmado por otro
        assert!(!signature_ok(b"datos", "basura", PUBLIC_KEY));
    }

    #[test]
    fn sums() {
        let s = "\u{feff}abc123  MXP_Downloader_Setup_v4.0.0.exe\nfff  *otro.exe";
        assert_eq!(find_sum(s, "MXP_Downloader_Setup_v4.0.0.exe").as_deref(), Some("abc123"));
        assert_eq!(find_sum(s, "otro.exe").as_deref(), Some("fff"));
        assert_eq!(find_sum(s, "nada.exe"), None);
    }

    #[test]
    fn releases_of_other_apps_are_ignored() {
        let r = |tag: &str, asset: &str| Release {
            tag_name: tag.into(), body: None, draft: false, prerelease: false,
            assets: vec![Asset { name: asset.into(), browser_download_url: "u".into(), size: 1 }],
        };
        assert!(parse_release(r("v4.0.0", "MXP_Downloader_Setup_v4.0.0.exe")).is_some());
        assert!(parse_release(r("denoiser-v1.1.0", "MXP_Denoiser_Setup_v1.1.0.exe")).is_none());
        assert!(parse_release(r("v3.0.1", "MXP_Suite_Pro_v3.0.1.zip")).is_none());
    }
}

#[cfg(test)]
mod net_tests {
    use super::*;

    #[test]
    #[ignore]
    fn real_github() {
        // No hay nada más nuevo que la versión en desarrollo…
        assert!(check_app().unwrap().is_none());
        // …y la 3.2.1 publicada se reconoce como release de esta app.
        let body = net::get_text(&format!("https://api.github.com/repos/{REPO}/releases?per_page=30")).unwrap();
        let rel: Vec<Release> = serde_json::from_str(&body).unwrap();
        assert!(rel.into_iter().filter_map(parse_release).any(|u| u.version == "3.2.1"));
        // yt-dlp: forzar comprobación (descarga solo si hay versión nueva).
        println!("yt-dlp: {:?}", update_ytdlp_if_stale(true));
    }
}
