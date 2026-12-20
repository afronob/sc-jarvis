//! SC Jarvis desktop app: runs the admin server in-process and shows its page in a window.
//!
//! Data (commands.toml, .env, actions.json, the log and the downloaded speech components)
//! lives in %APPDATA%\sc-jarvis, which becomes the working folder, so the library's
//! relative paths work unchanged. jarvis.exe and the Vosk DLLs are installed next to
//! this executable, where the admin's supervisor looks for jarvis.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::time::Duration;

use sc_jarvis::admin_server::{self, Args};
use tauri::{WebviewUrl, WebviewWindowBuilder};

/// Preferred port: fixed, so the page's settings kept in the browser storage stay.
const PORT: u16 = 8788;

fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("sc-jarvis")
}

/// Makes the data folder the working folder, with a default config the first time.
fn prepare() -> anyhow::Result<()> {
    let dir = data_dir();
    std::fs::create_dir_all(&dir)?;
    std::env::set_current_dir(&dir)?;
    if !std::path::Path::new("commands.toml").exists() {
        // French until the setup asks; switching language swaps untouched default workflows.
        std::fs::write("commands.toml", sc_jarvis::i18n::Lang::Fr.default_config())?;
    }
    Ok(())
}

fn free_port() -> u16 {
    match std::net::TcpListener::bind(("127.0.0.1", PORT)) {
        Ok(_) => PORT,
        Err(_) => 0, // taken (another copy, or a dev jarvis-admin): any free port
    }
}

fn main() {
    let setup_error = prepare().err().map(|e| format!("{e:#}"));

    tauri::Builder::default()
        .setup(move |app| {
            let window = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                .title("SC Jarvis")
                .inner_size(1440.0, 920.0)
                .min_inner_size(900.0, 600.0)
                .build()?;
            if let Some(e) = &setup_error {
                let _ = window.eval(format!("document.body.textContent = {:?}", format!("Dossier de données inutilisable : {e}")));
                return Ok(());
            }

            let (ready, addr) = tokio::sync::oneshot::channel();
            let fs_window = window.clone();
            let args = Args {
                toggle_fullscreen: Some(std::sync::Arc::new(move || {
                    let full = fs_window.is_fullscreen().unwrap_or(false);
                    let _ = fs_window.set_fullscreen(!full);
                })),
                // Live when a passphrase is set (Réglages > Connexion au jeu); the game may
                // start later, the connection keeps trying.
                live: sc_jarvis::env_passphrase().is_some(),
                port: free_port(),
                connect_wait: Duration::from_secs(2),
                ..Args::default()
            };
            let failed = window.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = admin_server::serve(args, Some(ready)).await {
                    let msg = format!("Le serveur de Jarvis n'a pas démarré : {e:#}");
                    let _ = failed.eval(format!("document.body.textContent = {msg:?}"));
                }
            });
            tauri::async_runtime::spawn(async move {
                if let Ok(addr) = addr.await {
                    if let Ok(url) = format!("http://{addr}/").parse() {
                        let _ = window.navigate(url);
                    }
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("SC Jarvis n'a pas pu démarrer");
}
