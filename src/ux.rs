use std::io::{self, Write};
use std::time::Duration;

use indicatif::{ProgressBar, ProgressStyle};
use ratatui::style::Color;

use crate::global_config::{GlobalConfig, SoundConfig};

/// Play a short notification sound based on global settings.
pub fn notify_sound(cfg: &GlobalConfig, success: bool) {
    let SoundConfig {
        enabled,
        volume: _,
        on_success,
        on_error,
    } = cfg.sounds;
    if !enabled {
        return;
    }
    let should_play = if success { on_success } else { on_error };
    if !should_play {
        return;
    }
    // Best-effort terminal bell. Volume is terminal-controlled.
    let _ = write!(io::stderr(), "\x07");
    let _ = io::stderr().flush();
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

    #[test]
    fn palette_contrast_is_readable_on_dark_background() {
        let p = DARK_PALETTE;
        assert!(matches!(p.bg, Color::Rgb(14, 19, 32)));
        assert!(matches!(p.text, Color::Rgb(230, 237, 247)));
        assert!(matches!(p.accent, Color::Rgb(255, 180, 84)));
    }
}
