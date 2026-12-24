//! Log a %APPDATA%\MXP_Downloader\logs (rota a diario, se guardan 7 días).
//! Es lo que se pide cuando alguien dice "no me funciona".

use std::sync::OnceLock;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};

pub fn init() -> Option<WorkerGuard> {
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("mxp-suite")
        .filename_suffix("log")
        .max_log_files(7)
        .build(crate::paths::logs_dir())
        .ok()?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    tracing_subscriber::fmt().with_writer(writer).with_ansi(false).with_target(false).try_init().ok()?;
    Some(guard)
}

/// Quita lo que va tras "?" en cada enlace: ahí viajan las claves de los
/// enlaces privados, y estos registros se mandan a soporte.
pub fn redact(text: &str) -> String {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(https?://[^\s?#]+)[?#]\S+").expect("regex"));
    re.replace_all(text, "$1?…").into_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn private_part_of_links_is_removed() {
        let s = super::redact("falló https://x.com/v/1?token=abc#z y https://y.com/a fin");
        assert_eq!(s, "falló https://x.com/v/1?… y https://y.com/a fin");
    }
}
