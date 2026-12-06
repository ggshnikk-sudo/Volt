use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::i18n::Locale;

pub const GLOBAL_DIR_NAME: &str = ".voltconfig";
pub const GLOBAL_CONFIG_FILE: &str = "config.toml";
/// Desktop client settings. Kept beside the terminal config so both products
/// share one directory without overwriting each other.
pub const DESKTOP_CONFIG_FILE: &str = "desktop.toml";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GlobalConfig {
    /// Interface and CLI language. Invalid or missing values fall back to English.
    pub locale: Locale,
    pub ui: UiConfig,
    pub sounds: SoundConfig,
    pub progress: ProgressConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct UiConfig {
    /// TUI palette: "volt-dark" or "volt-light".
    pub theme: String,
    /// Show the help panel on TUI startup.
    pub show_help: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SoundConfig {
    /// Master switch.
    pub enabled: bool,
    /// Volume 0-100. Bundled WAV sounds are rescaled to this level.
    pub volume: u8,
    /// Sound on successful command completion.
    pub on_success: bool,
    /// Sound on command failure.
    pub on_error: bool,
    /// Optional custom WAV for successful completions. Relative paths are resolved
    /// against the directory that holds this config file.
    pub success_file: String,
    /// Optional custom WAV for failures. Relative paths are resolved against the
    /// directory that holds this config file.
    pub error_file: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProgressConfig {
    /// Live CLI progress bars for long operations.
    pub enabled: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: "volt-dark".to_string(),
            show_help: true,
        }
    }
}

impl Default for SoundConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            volume: 60,
            on_success: true,
            on_error: true,
            success_file: String::new(),
            error_file: String::new(),
        }
    }
}

impl Default for ProgressConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self {
            locale: Locale::En,
            ui: UiConfig::default(),
            sounds: SoundConfig::default(),
            progress: ProgressConfig::default(),
        }
    }
}

impl GlobalConfig {
    pub fn dir() -> Option<PathBuf> {
        home_dir().map(|home| home.join(GLOBAL_DIR_NAME))
    }

    pub fn path() -> Option<PathBuf> {
        Self::dir().map(|dir| dir.join(GLOBAL_CONFIG_FILE))
    }

    pub fn desktop_path() -> Option<PathBuf> {
        Self::dir().map(|dir| dir.join(DESKTOP_CONFIG_FILE))
    }

    /// Load the global config. A missing, unreadable or invalid file never breaks Volt:
    /// the user gets defaults with English as the locale.
    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(text) = fs::read_to_string(path) else {
            return Self::default();
        };
        Self::parse(&text).unwrap_or_default()
    }

    pub fn load_checked() -> Result<Self, String> {
        let path = Self::path().ok_or_else(|| "home directory not found".to_string())?;
        Self::load_checked_from(&path)
    }

    pub fn load_checked_from(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::parse(&text)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Self = toml::from_str(text).map_err(|e| e.to_string())?;
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.sounds.volume > 100 {
            return Err("sounds.volume must be 0..=100".to_string());
        }
        match self.ui.theme.as_str() {
            "volt-dark" | "volt-light" => Ok(()),
            other => Err(format!("unknown ui.theme {other:?}")),
        }
    }

    /// Environment override wins; invalid values are ignored by `Locale::from_env`.
    pub fn resolved_locale(&self) -> Locale {
        Locale::from_env().unwrap_or(self.locale)
    }

    pub fn ensure_exists() -> Option<PathBuf> {
        let path = Self::path()?;
        if path.exists() {
            return Some(path);
        }
        let dir = path.parent()?;
        fs::create_dir_all(dir).ok()?;
        let text = toml::to_string_pretty(&Self::default()).ok()?;
        fs::write(&path, text).ok()?;
        Some(path)
    }

    pub fn save(&self) -> Result<PathBuf, String> {
        let path = Self::path().ok_or_else(|| "home directory not found".to_string())?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<PathBuf, String> {
        self.validate()?;
        let dir = path
            .parent()
            .ok_or_else(|| "config path has no parent directory".to_string())?;
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let text = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(path.to_path_buf())
    }
}

fn home_dir() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("HOME") {
        if !home.is_empty() {
            return Some(PathBuf::from(home));
        }
    }
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        if !profile.is_empty() {
            return Some(PathBuf::from(profile));
        }
    }
    let drive = std::env::var_os("HOMEDRIVE")?;
    let path = std::env::var_os("HOMEPATH")?;
    let mut buf = PathBuf::from(drive);
    buf.push(path);
    Some(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_config_is_ignored_with_defaults() {
        assert!(GlobalConfig::parse("locale = \"xx\"\n").is_err());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "locale = \"xx\"\n").unwrap();
        let cfg = GlobalConfig::load_from(&path);
        assert_eq!(cfg.locale, Locale::En);
        assert!(!cfg.sounds.enabled);
        assert!(cfg.progress.enabled);
    }

    #[test]
    fn default_config_roundtrips() {
        let cfg = GlobalConfig::default();
        let text = toml::to_string_pretty(&cfg).unwrap();
        let parsed = GlobalConfig::parse(&text).unwrap();
        assert_eq!(parsed.sounds.volume, 60);
        assert_eq!(parsed.ui.theme, "volt-dark");
    }

    #[test]
    fn invalid_sound_volume_is_rejected() {
        let text = "[sounds]\nvolume = 101\n";
        assert!(GlobalConfig::parse(text).is_err());
    }

    #[test]
    fn custom_sound_files_are_parsed() {
        let text = "[sounds]\nenabled = true\nsuccess_file = \"ding.wav\"\nerror_file = \"C:/sounds/error.wav\"\n";
        let cfg = GlobalConfig::parse(text).unwrap();
        assert_eq!(cfg.sounds.success_file, "ding.wav");
        assert_eq!(cfg.sounds.error_file, "C:/sounds/error.wav");
    }

    #[test]
    fn save_to_writes_a_roundtrippable_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested").join(DESKTOP_CONFIG_FILE);
        let mut cfg = GlobalConfig::default();
        cfg.sounds.enabled = true;
        cfg.sounds.volume = 35;
        cfg.save_to(&path).unwrap();
        let parsed = GlobalConfig::load_checked_from(&path).unwrap();
        assert!(parsed.sounds.enabled);
        assert_eq!(parsed.sounds.volume, 35);
    }
}
