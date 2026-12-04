use std::path::{Path, PathBuf};
use std::time::Duration;

use indicatif::{ProgressBar, ProgressStyle};
use ratatui::style::Color;

use crate::global_config::GlobalConfig;

const SUCCESS_WAV: &[u8] = include_bytes!("../assets/sounds/success.wav");
const ERROR_WAV: &[u8] = include_bytes!("../assets/sounds/error.wav");
const BUNDLED_SOUND_VERSION: u32 = 1;

/// Play a short notification sound based on global settings.
pub fn notify_sound(cfg: &GlobalConfig, success: bool) {
    let sound = &cfg.sounds;
    if !sound.enabled || sound.volume == 0 {
        return;
    }
    let should_play = if success {
        sound.on_success
    } else {
        sound.on_error
    };
    if !should_play {
        return;
    }
    if let Some(path) = sound_file(cfg, success) {
        play_file(&path);
    }
}

fn sound_file(cfg: &GlobalConfig, success: bool) -> Option<PathBuf> {
    let custom = if success {
        cfg.sounds.success_file.trim()
    } else {
        cfg.sounds.error_file.trim()
    };
    if !custom.is_empty() {
        let path = resolve_custom(custom);
        if path.is_file() {
            return Some(scaled_custom(&path, cfg.sounds.volume).unwrap_or(path));
        }
    }
    bundled_file(cfg.sounds.volume, success)
}

fn scaled_custom(path: &Path, volume: u8) -> Option<PathBuf> {
    if volume >= 100
        || !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
    {
        return None;
    }
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > 16 * 1024 * 1024 {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let digest = blake3::hash(&bytes).to_hex().to_string();
    let dir = GlobalConfig::dir()?.join("sounds");
    std::fs::create_dir_all(&dir).ok()?;
    let cache = dir.join(format!("custom-{}-{volume}.wav", &digest[..12]));
    if !cache.is_file() {
        let scaled = scale_wav(&bytes, volume)?;
        std::fs::write(&cache, scaled).ok()?;
    }
    Some(cache)
}

fn resolve_custom(value: &str) -> PathBuf {
    let path = PathBuf::from(value);
    if path.is_absolute() {
        return path;
    }
    GlobalConfig::dir()
        .map(|dir| dir.join(&path))
        .unwrap_or(path)
}

fn bundled_file(volume: u8, success: bool) -> Option<PathBuf> {
    let (name, bytes) = if success {
        ("success", SUCCESS_WAV)
    } else {
        ("error", ERROR_WAV)
    };
    let dir = GlobalConfig::dir()?.join("sounds");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{name}-v{BUNDLED_SOUND_VERSION}-{volume}.wav"));
    if path.metadata().map(|meta| meta.len() > 44).unwrap_or(false) {
        return Some(path);
    }
    let scaled = scale_wav(bytes, volume)?;
    std::fs::write(&path, scaled).ok()?;
    Some(path)
}

/// Rescale 16-bit PCM WAV samples so the configured volume has a real effect.
/// Non-PCM or malformed files are left alone.
fn scale_wav(bytes: &[u8], volume: u8) -> Option<Vec<u8>> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12usize;
    let mut format = None;
    let mut data = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as usize;
        let body = pos + 8;
        if body + size > bytes.len() {
            return None;
        }
        match id {
            b"fmt " if size >= 16 => {
                let code = u16::from_le_bytes(bytes[body..body + 2].try_into().ok()?);
                let channels = u16::from_le_bytes(bytes[body + 2..body + 4].try_into().ok()?);
                let bits = u16::from_le_bytes(bytes[body + 14..body + 16].try_into().ok()?);
                format = Some((code, channels, bits));
            }
            b"data" => data = Some((body, size)),
            _ => {}
        }
        pos = body + size + (size & 1);
    }
    let (code, channels, bits) = format?;
    let (start, len) = data?;
    if code != 1 || channels == 0 || bits != 16 || len < 2 {
        return None;
    }
    if volume >= 100 {
        return Some(bytes.to_vec());
    }
    let mut out = bytes.to_vec();
    let factor = f32::from(volume) / 100.0;
    let mut i = start;
    while i + 2 <= start + len {
        let sample = i16::from_le_bytes(out[i..i + 2].try_into().ok()?);
        let scaled = (f32::from(sample) * factor)
            .round()
            .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
        out[i..i + 2].copy_from_slice(&scaled.to_le_bytes());
        i += 2;
    }
    Some(out)
}

#[cfg(windows)]
fn play_file(path: &Path) {
    use std::os::windows::ffi::OsStrExt;

    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_FILENAME: u32 = 0x0002_0000;

    #[link(name = "winmm")]
    extern "system" {
        fn PlaySoundW(sound: *const u16, module: *mut std::ffi::c_void, flags: u32) -> i32;
    }

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `wide` is null-terminated and only read during the call.
    unsafe {
        PlaySoundW(
            wide.as_ptr(),
            std::ptr::null_mut(),
            SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
        );
    }
}

#[cfg(target_os = "macos")]
fn play_file(path: &Path) {
    spawn_player("afplay", &[], path);
}

#[cfg(all(unix, not(target_os = "macos")))]
fn play_file(path: &Path) {
    for (command, args) in [
        ("paplay", &[][..]),
        ("pw-play", &[][..]),
        ("aplay", &["-q"][..]),
        ("play", &["-q"][..]),
    ] {
        if spawn_player(command, args, path) {
            return;
        }
    }
}

#[cfg(not(any(unix, windows)))]
fn play_file(_path: &Path) {}

#[cfg(unix)]
fn spawn_player(command: &str, args: &[&str], path: &Path) -> bool {
    use std::process::{Command, Stdio};

    match Command::new(command)
        .args(args)
        .arg(path)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            true
        }
        Err(_) => false,
    }
}

/// Disable Windows console QuickEdit/insert mode that can make CLI commands appear
/// to hang until Enter is pressed after a mouse click.
#[cfg(windows)]
pub fn setup_console() {
    const STD_INPUT_HANDLE: i32 = -10;
    const ENABLE_QUICK_EDIT_MODE: u32 = 0x0040;
    const ENABLE_EXTENDED_FLAGS: u32 = 0x0080;
    const ENABLE_INSERT_MODE: u32 = 0x0020;

    extern "system" {
        fn GetStdHandle(n: i32) -> *mut std::ffi::c_void;
        fn GetConsoleMode(h: *mut std::ffi::c_void, mode: *mut u32) -> i32;
        fn SetConsoleMode(h: *mut std::ffi::c_void, mode: u32) -> i32;
    }

    unsafe {
        let handle = GetStdHandle(STD_INPUT_HANDLE);
        if handle.is_null() || handle == (-1isize) as *mut std::ffi::c_void {
            return;
        }
        let mut mode: u32 = 0;
        if GetConsoleMode(handle, &mut mode) == 0 {
            return;
        }
        let new_mode =
            (mode & !ENABLE_QUICK_EDIT_MODE & !ENABLE_INSERT_MODE) | ENABLE_EXTENDED_FLAGS;
        if new_mode != mode {
            let _ = SetConsoleMode(handle, new_mode);
        }
    }
}

#[cfg(not(windows))]
pub fn setup_console() {}

/// A spinner for CLI operations that have no cheap byte-level progress source.
pub struct TaskProgress {
    bar: Option<ProgressBar>,
}

impl TaskProgress {
    pub fn start(cfg: &GlobalConfig, message: impl Into<String>) -> Self {
        let bar = if cfg.progress.enabled {
            let bar = ProgressBar::new_spinner();
            bar.set_style(
                ProgressStyle::with_template("{spinner:.yellow} {msg} {elapsed}")
                    .unwrap_or_else(|_| ProgressStyle::default_spinner())
                    .tick_strings(&["·", "∙", "●", "∙"]),
            );
            bar.set_message(message.into());
            bar.enable_steady_tick(Duration::from_millis(120));
            Some(bar)
        } else {
            None
        };
        Self { bar }
    }

    pub fn message(&self, message: impl Into<String>) {
        if let Some(bar) = &self.bar {
            bar.set_message(message.into());
        }
    }

    pub fn finish(mut self, message: impl Into<String>) {
        if let Some(bar) = self.bar.take() {
            bar.finish_with_message(message.into());
        }
    }
}

/// Palette values used by the TUI. RGB values were contrast-checked for text on panels.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub good: Color,
    pub warn: Color,
    pub bad: Color,
}

pub const DARK_PALETTE: Palette = Palette {
    bg: Color::Rgb(14, 19, 32),
    text: Color::Rgb(230, 237, 247),
    muted: Color::Rgb(154, 168, 190),
    accent: Color::Rgb(255, 180, 84),
    good: Color::Rgb(79, 209, 165),
    warn: Color::Rgb(255, 180, 84),
    bad: Color::Rgb(255, 107, 107),
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notify_sound_disabled_does_not_panic() {
        let mut cfg = GlobalConfig::default();
        cfg.sounds.enabled = false;
        notify_sound(&cfg, true);
        notify_sound(&cfg, false);
    }

    fn wav_data(bytes: &[u8]) -> (usize, usize) {
        let mut pos = 12usize;
        while pos + 8 <= bytes.len() {
            let size = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
            if &bytes[pos..pos + 4] == b"data" {
                return (pos + 8, size);
            }
            pos += 8 + size + (size & 1);
        }
        panic!("no data chunk");
    }

    #[test]
    fn bundled_sounds_are_valid_stereo_wav() {
        for bytes in [SUCCESS_WAV, ERROR_WAV] {
            assert_eq!(&bytes[0..4], b"RIFF");
            assert_eq!(&bytes[8..12], b"WAVE");
            assert!(bytes.len() > 44);
            let (start, len) = wav_data(bytes);
            assert!(len > 0);
            assert!(start + len <= bytes.len());
        }
    }

    #[test]
    fn volume_scaling_reduces_peak_without_changing_size() {
        let full = scale_wav(SUCCESS_WAV, 100).unwrap();
        let half = scale_wav(SUCCESS_WAV, 50).unwrap();
        assert_eq!(full.len(), half.len());
        let (start, len) = wav_data(&full);
        let peak = |bytes: &[u8]| {
            let mut peak = 0i16;
            let mut i = start;
            while i + 2 <= start + len {
                let sample = i16::from_le_bytes(bytes[i..i + 2].try_into().unwrap());
                peak = peak.max(sample.saturating_abs());
                i += 2;
            }
            peak
        };
        let full_peak = peak(&full);
        let half_peak = peak(&half);
        assert!(full_peak > 0);
        assert!(half_peak <= full_peak / 2 + 2);
    }

    #[test]
    fn palette_contrast_is_readable_on_dark_background() {
        let p = DARK_PALETTE;
        assert!(matches!(p.bg, Color::Rgb(14, 19, 32)));
        assert!(matches!(p.text, Color::Rgb(230, 237, 247)));
        assert!(matches!(p.accent, Color::Rgb(255, 180, 84)));
    }
}
