// Sin consola en release; `--self-test` se engancha a la consola de quien lo lance.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod jobs;

// El motor vive en ..\core, compartido con MXP Rueda.
use mxp_core::{download, logs, media, paths, platform, proc, selftest, store, tools, transcribe, update};

// Las dos versiones van siempre juntas: el motor busca actualizaciones con la suya.
const _: () = {
    let (a, b) = (env!("CARGO_PKG_VERSION").as_bytes(), mxp_core::VERSION.as_bytes());
    assert!(a.len() == b.len(), "core y src-tauri tienen versiones distintas");
    let mut i = 0;
    while i < a.len() {
        assert!(a[i] == b[i], "core y src-tauri tienen versiones distintas");
        i += 1;
    }
};

use tauri::Manager;

fn webview2() -> Option<String> {
    tauri::webview_version().ok()
}

fn main() {
    platform::init_process();
    let _log_guard = logs::init();
    tracing::info!("=== MXP Suite {} ===", env!("CARGO_PKG_VERSION"));

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--self-test") {
        platform::attach_parent_console();
        std::process::exit(selftest::run_cli(&args, Some(webview2)));
    }

    if args.iter().any(|a| a == "--has-webview2") {
        std::process::exit(tauri::webview_version().is_err().into()); // lo pregunta el instalador
    }

    // Sin WebView2 Tauri no puede abrir la ventana: mejor un mensaje claro que un cierre mudo.
    if let Err(e) = platform::webview2_version(webview2) {
        tracing::error!("WebView2: {e}");
        platform::fatal_message(
            "MXP Suite necesita Microsoft Edge WebView2",
            &format!("Un componente de Windows (Microsoft Edge WebView2) {e}"),
        );
        std::process::exit(2);
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // Segunda instancia: se trae al frente la ventana que ya estaba abierta.
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_notification::init())
        .manage(jobs::Queue::load())
        .manage(commands::Active::default())
        .manage(commands::Updates::default())
        .setup(|app| {
            download::info::clear_cache();
            app.state::<std::sync::Arc<jobs::Queue>>().start(app.handle().clone());
            // Motor de descarga al día, en segundo plano: sin red no pasa nada.
            std::thread::spawn(|| {
                if let Err(e) = update::update_ytdlp_if_stale(false) {
                    tracing::warn!("No se pudo comprobar yt-dlp: {e}");
                }
                if let Err(e) = update::update_gallerydl_if_stale() {
                    tracing::warn!("No se pudo comprobar gallery-dl: {e}");
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app_info,
            commands::tools_status,
            commands::settings_load,
            commands::settings_save,
            commands::history_list,
            commands::history_clear,
            commands::open_file,
            commands::link_quick,
            commands::link_analyze,
            commands::playlist_open,
            commands::playlist_close,
            commands::queue_list,
            commands::queue_add,
            commands::queue_cancel,
            commands::queue_retry,
            commands::queue_remove,
            commands::transcribe_languages,
            commands::transcribe_gpu,
            commands::library_list,
            commands::library_open,
            commands::library_edit,
            commands::library_delete,
            commands::library_export,
            commands::models_list,
            commands::model_download,
            commands::model_cancel,
            commands::model_delete,
            commands::update_check,
            commands::update_install,
        ])
        .build(tauri::generate_context!())
        .unwrap_or_else(|e| {
            tracing::error!("Tauri no arrancó: {e:?}");
            platform::fatal_message("MXP Suite no pudo arrancar", &format!("{e}"));
            std::process::exit(1);
        })
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                app.state::<std::sync::Arc<jobs::Queue>>().save();
            }
        });
}
