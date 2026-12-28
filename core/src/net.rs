//! Red: descargas verificadas y errores en lenguaje llano.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::proc::{Cancel, CANCELLED};

fn explain(e: &ureq::Error) -> String {
    let raw = e.to_string();
    let low = raw.to_lowercase();
    if low.contains("certificate") && (low.contains("expired") || low.contains("not yet valid")) {
        "la fecha u hora de tu PC está mal y la conexión segura falla (ajústala en Configuración → Hora e idioma)".into()
    } else if low.contains("certificate") || low.contains("tls") || low.contains("ssl") {
        format!("conexión segura rechazada (¿antivirus o proxy de empresa inspeccionando HTTPS?): {raw}")
    } else if low.contains("dns") || low.contains("resolve") || low.contains("no such host") {
        "sin conexión a internet (no se encuentra el servidor)".into()
    } else if low.contains("timed out") || low.contains("timeout") {
        "la conexión tardó demasiado; revisa tu internet".into()
    } else if let ureq::Error::StatusCode(code) = e {
        format!("el servidor respondió con error {code}")
    } else {
        format!("error de red: {raw}")
    }
}

/// Cliente HTTP de la app. TLS del propio Windows (SChannel): usa los
/// certificados del sistema, así funciona tras proxies de empresa o antivirus
/// que inspeccionan HTTPS con su propio certificado raíz (sin PlatformVerifier,
/// ureq usaba una lista propia y esas conexiones fallaban). Nunca baja a HTTP.
fn agent(timeout: Duration) -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    ureq::Agent::config_builder()
        .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
        .https_only(true)
        .timeout_global(Some(timeout))
        .timeout_connect(Some(Duration::from_secs(20)))
        .user_agent(concat!("MXP-Suite/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

pub fn get_text(url: &str) -> Result<String, String> {
    agent(Duration::from_secs(30)).get(url).call().map_err(|e| explain(&e))?.into_body().read_to_string().map_err(|e| e.to_string())
}

/// Tamaño de cada petición y tiempo que se le da: aguanta conexiones de 60 KB/s.
const CHUNK: u64 = 16 << 20;
const CHUNK_TIME: Duration = Duration::from_secs(280);

/// Baja un archivo de cualquier tamaño por trozos, sin tenerlo en memoria.
/// Retoma lo que hubiera en `dest` y reintenta los cortes. `sha256` es
/// obligatorio: lo que no coincide se borra.
pub fn download(url: &str, dest: &Path, sha256: &str, cancel: &Cancel, on: &mut dyn FnMut(u64, u64)) -> Result<(), String> {
    let agent = agent(CHUNK_TIME);
    let mut have = std::fs::metadata(dest).map(|m| m.len()).unwrap_or(0);
    let (mut total, mut fails) = (u64::MAX, 0);
    while have < total {
        cancel.check()?;
        match chunk(&agent, url, dest, &mut have, &mut total, cancel, on) {
            Ok(()) => fails = 0,
            Err(e) if e == CANCELLED => return Err(e),
            Err(e) => {
                fails += 1;
                if fails == 5 {
                    return Err(e);
                }
                std::thread::sleep(Duration::from_secs(1 << fails));
            }
        }
    }
    let mut hasher = Sha256::new();
    std::fs::File::open(dest).and_then(|mut f| std::io::copy(&mut f, &mut hasher)).map_err(|e| e.to_string())?;
    if format!("{:x}", hasher.finalize()) != sha256.to_lowercase() {
        let _ = std::fs::remove_file(dest);
        return Err("la descarga no coincide con su huella publicada y se ha descartado; vuelve a intentarlo".into());
    }
    Ok(())
}

fn chunk(agent: &ureq::Agent, url: &str, dest: &Path, have: &mut u64, total: &mut u64, cancel: &Cancel, on: &mut dyn FnMut(u64, u64)) -> Result<(), String> {
    let resp = match agent.get(url).header("Range", &format!("bytes={have}-{}", *have + CHUNK - 1)).call() {
        // 416: ya estaba entero de un intento anterior; lo dirá la huella.
        Err(ureq::Error::StatusCode(416)) if *have > 0 => {
            *total = *have;
            return Ok(());
        }
        r => r.map_err(|e| explain(&e))?,
    };
    let header = |k: &str| resp.headers().get(k).and_then(|v| v.to_str().ok()).map(String::from);
    if resp.status() == 206 {
        *total = header("content-range").and_then(|v| v.rsplit('/').next()?.parse().ok()).ok_or("respuesta incompleta del servidor")?;
    } else {
        // El servidor no admite trozos: manda el archivo entero desde el principio.
        *have = 0;
        *total = header("content-length").and_then(|v| v.parse().ok()).ok_or("el servidor no dice el tamaño del archivo")?;
    }
    let disk = |e: std::io::Error| format!("no se puede guardar la descarga: {e}");
    let mut file = std::fs::OpenOptions::new().create(true).write(true).truncate(*have == 0).open(dest).map_err(disk)?;
    file.seek(SeekFrom::Start(*have)).map_err(disk)?;
    let mut body = resp.into_body().into_reader();
    let mut buf = vec![0u8; 1 << 18];
    let before = *have;
    loop {
        cancel.check()?;
        let n = body.read(&mut buf).map_err(|e| format!("se cortó la descarga: {e}"))?;
        if n == 0 {
            // Sin avanzar nada cuenta como fallo: si no, se reintentaría sin fin.
            return if *have > before { Ok(()) } else { Err("el servidor cortó la descarga".into()) };
        }
        file.write_all(&buf[..n]).map_err(disk)?;
        *have += n as u64;
        on(*have, *total);
    }
}
