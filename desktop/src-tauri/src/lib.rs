mod commands;
mod dto;

use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use volt::global_config::GlobalConfig;
use volt::repo::Repo;

const APP_NAME: &str = "Volt Desktop";
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct OpenRepo {
    pub repo: Repo,
}

pub struct AppState {
    pub open: Mutex<Option<OpenRepo>>,
}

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
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            open: Mutex::new(None),
        })
        .setup(|app| {
            use tauri::Manager;
            if let Some(path) = std::env::args().nth(1) {
                let path = PathBuf::from(path);
                if path.is_dir()
                    && let Ok(repo) = Repo::discover(&path)
                {
                    let state = app.state::<AppState>();
                    if let Ok(mut guard) = state.open.lock() {
                        *guard = Some(OpenRepo { repo });
                    }
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_status,
            load_config,
            save_config,
            commands::open_repo,
            commands::init_repo,
            commands::close_repo,
            commands::current_repo,
            commands::repo_status,
            commands::commit_log,
            commands::commit_detail,
            commands::list_files,
            commands::read_file,
            commands::stage_all,
            commands::commit_changes,
            commands::list_branches,
            commands::create_branch,
            commands::checkout_branch,
            commands::delete_branch,
            commands::list_tags,
            commands::create_tag,
            commands::delete_tag,
            commands::merge_branch,
            commands::resolve_conflicts,
            commands::merge_continue,
            commands::merge_abort
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
