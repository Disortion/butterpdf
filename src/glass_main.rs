//! ButterPDF, Liquid Glass edition — desktop entry point.
//!
//! The interface lives in `butterpdf::app_glass` (`src/app_glass.rs`): the
//! classic shell with its chrome re-drawn as liquid glass (butterglass on
//! the wgpu renderer). Android's entry point is `android_main`
//! (`src/platform_android.rs`), which starts the same shell on the same
//! renderer; this file is the desktop program only (see Cargo.toml: the
//! `butterpdf-glass` bin needs the `desktop-bin` feature).

// No console window on Windows — in every build. The PE header marks the
// exe as a GUI application, so double-clicking it never pops the black
// terminal; when started from an existing console (`cargo run`) it inherits
// that console and env_logger output still shows. Release or debug, no
// terminal of its own ever appears.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::PathBuf;

use butterpdf::app_glass;
use butterpdf::ui_mode::{self, UiMode};

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .format_timestamp_millis()
        .init();
    let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let fallback = files.clone();
    // Liquid glass is a wgpu paint callback: this window always asks for
    // the wgpu renderer, and if that cannot start (no Vulkan / DX12 /
    // Metal) we fall back to the classic program rather than show a
    // black screen.
    let options = app_glass::glass_options();
    let result = eframe::run_native(
        "ButterPDF",
        options,
        Box::new(move |cc| {
            app_glass::bootstrap_glass(files.clone(), cc)
                .map(|a| Box::new(a) as Box<dyn eframe::App>)
                .map_err(std::convert::Into::into)
        }),
    );
    if let Err(e) = result {
        log::error!("the glass interface could not start: {e}");
        ui_mode::switch_to(UiMode::Classic, &fallback);
    }
}
