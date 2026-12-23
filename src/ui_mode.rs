//! Which interface starts: the classic egui one, or the Liquid Glass one.
//!
//! On the desktop the two are separate programs that ship side by side
//! (`butterpdf` and `butterpdf-glass`); switching saves the choice and
//! starts the other program with the same files. On Android both interfaces
//! live inside the one `libbutterpdf.so`, so switching saves the choice and
//! brings up a new activity running the other one. Glass needs a GPU with
//! Vulkan (what the Android build renders through), DirectX 12 or Metal, so
//! if it cannot start it hands control back to the classic interface.

use std::path::PathBuf;

/// The two interfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiMode {
    /// The egui interface.
    Classic,
    /// The Liquid Glass interface: the same features, glass chrome.
    Glass,
}

impl UiMode {
    /// File name of this interface's program, next to the running one
    /// (the desktop; Android has one program, not two).
    #[cfg(not(target_os = "android"))]
    pub fn exe_name(self) -> &'static str {
        match (self, cfg!(windows)) {
            (UiMode::Classic, true) => "butterpdf.exe",
            (UiMode::Classic, false) => "butterpdf",
            (UiMode::Glass, true) => "butterpdf-glass.exe",
            (UiMode::Glass, false) => "butterpdf-glass",
        }
    }

    fn word(self) -> &'static str {
        match self {
            UiMode::Classic => "classic",
            UiMode::Glass => "glass",
        }
    }
}

#[cfg(not(target_os = "android"))]
fn pref_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "ButterPDF").map(|d| d.config_dir().join("ui_mode"))
}

#[cfg(target_os = "android")]
fn pref_path() -> Option<PathBuf> {
    // NativeActivity sets no HOME, so the desktop per-user lookup has no
    // path to offer here. `android_main` registered the app's private
    // storage in `app::set_android_data_dir` — the same place the settings
    // live.
    crate::app::android_data_dir().map(|d| d.join("ui_mode"))
}

/// The interface the user chose last (Liquid Glass when nothing is saved).
pub fn saved() -> UiMode {
    let text = pref_path().and_then(|p| std::fs::read_to_string(p).ok());
    match text.as_deref().map(str::trim) {
        Some("classic") => UiMode::Classic,
        _ => UiMode::Glass,
    }
}

/// Remember the choice. Failing to write only means it is not remembered.
pub fn save(mode: UiMode) {
    if let Some(p) = pref_path() {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, mode.word());
    }
}

#[cfg(not(target_os = "android"))]
/// The program of `mode`, if it sits next to the running one.
pub fn sibling(mode: UiMode) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.join(mode.exe_name());
    path.is_file().then_some(path)
}

/// Is the other interface installed? (The settings only offer it when so.)
#[cfg(not(target_os = "android"))]
pub fn available(mode: UiMode) -> bool {
    sibling(mode).is_some()
}

/// On Android both interfaces are compiled into the one app; glass is
/// available whenever the build carries the feature (release APKs do).
#[cfg(target_os = "android")]
pub fn available(mode: UiMode) -> bool {
    matches!(mode, UiMode::Classic) || cfg!(feature = "glass")
}

/// Save `mode` and start its program with `files`. Returns `false` (and
/// leaves the saved choice alone) when it could not be started; the caller
/// closes its own window only on `true`.
#[cfg(not(target_os = "android"))]
pub fn switch_to(mode: UiMode, files: &[PathBuf]) -> bool {
    let Some(exe) = sibling(mode) else {
        return false;
    };
    let started = std::process::Command::new(exe).args(files).spawn().is_ok();
    if started {
        save(mode);
    }
    started
}

/// On Android both interfaces live in one library, and the windowing layer
/// can only build its event loop once per process: remember the choice and
/// ask for a restart. The caller then ends its own loop, and the app comes
/// back up in a fresh process running the other interface.
#[cfg(target_os = "android")]
pub fn switch_to(mode: UiMode, _files: &[PathBuf]) -> bool {
    save(mode);
    crate::platform_android::request_restart();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_os = "android"))]
    #[test]
    fn programs_have_distinct_names() {
        assert_ne!(UiMode::Classic.exe_name(), UiMode::Glass.exe_name());
        assert!(UiMode::Glass.exe_name().starts_with("butterpdf-glass"));
    }

    #[test]
    fn words_round_trip() {
        assert_eq!(Some("glass"), Some(UiMode::Glass.word()));
        assert_eq!(Some("classic"), Some(UiMode::Classic.word()));
    }
}
