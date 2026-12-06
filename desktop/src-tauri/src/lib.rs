use serde::Serialize;
use std::path::PathBuf;
use volt::global_config::GlobalConfig;

const APP_NAME: &str = "Volt Desktop";
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppStatus {
    app: &'static str,
    version: &'static str,
    platform: &'static str,
    config_dir: String,
    config_path: String,
    config_exists: bool,
    uses_defaults: bool,
}

fn config_dir() -> Result<PathBuf, String> {
    GlobalConfig::dir().ok_or_else(|| "home directory not found".to_string())
}

fn config_path() -> Result<PathBuf, String> {
    GlobalConfig::desktop_path().ok_or_else(|| "home directory not found".to_string())
}

#[tauri::command]
fn app_status() -> Result<AppStatus, String> {
    let dir = config_dir()?;
    let path = config_path()?;
    Ok(AppStatus {
        app: APP_NAME,
        version: APP_VERSION,
        platform: std::env::consts::OS,
        config_dir: dir.display().to_string(),
        config_path: path.display().to_string(),
        config_exists: path.exists(),
        uses_defaults: !path.exists(),
    })
}

#[tauri::command]
fn load_config() -> Result<GlobalConfig, String> {
    let path = config_path()?;
    if !path.exists() {
        return Ok(GlobalConfig::default());
    }
    GlobalConfig::load_checked_from(&path)
}

#[tauri::command]
fn save_config(config: GlobalConfig) -> Result<String, String> {
    let path = config_path()?;
    let saved = config.save_to(&path)?;
    Ok(saved.display().to_string())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            app_status,
            load_config,
            save_config
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
