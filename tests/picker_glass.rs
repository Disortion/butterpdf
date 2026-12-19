//! Headless test of the glass file browser's layout: the very path the
//! Android smoke drives through logcat. The picker is laid out on a plain
//! egui context (and, like the live backdrop does, twice per frame on two
//! contexts), and the row's log line must appear.
//!
//! Regression test for the smoke failure where the picker opened, the scan
//! delivered a PDF, and the row never appeared.
#![cfg(feature = "glass")]

use std::sync::Mutex;

use butterpdf::ui::theme::{Mode, Theme};
use butterpdf::ui_glass::filepicker::FilePicker;
use egui::{Context, Pos2, RawInput, Rect, Vec2};

static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Capture;

impl log::Log for Capture {
    fn enabled(&self, _metadata: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        if record.target().starts_with("butterpdf") {
            LINES.lock().unwrap().push(record.args().to_string());
        }
    }

    fn flush(&self) {}
}

fn captured() -> Vec<String> {
    LINES.lock().unwrap().clone()
}

fn frame_input() -> RawInput {
    RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
        ..Default::default()
    }
}

#[test]
fn the_picker_lists_a_pdf_and_logs_its_row() {
    log::set_boxed_logger(Box::new(Capture)).ok();
    log::set_max_level(log::LevelFilter::Info);

    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("sample.pdf"), b"%PDF-1.4 fake").unwrap();
    // The All-PDFs scan starts from the user's home directory; make that
    // the temp dir so the scan finds exactly the one sample file.
    std::env::set_var("HOME", dir.path());

    let mut picker = FilePicker::default();
    picker.open(dir.path().to_path_buf());
    let theme = Theme::new(Mode::Light);

    // The live pass and the off-screen twin run the same picker each
    // frame; lay it out on both contexts, alternating, exactly like the
    // app does.
    let main = Context::default();
    let twin = Context::default();
    let input = frame_input();
    for _ in 0..120 {
        for ctx in [&main, &twin] {
            let mut output = ctx.run_pass(input.clone(), |ctx| {
                ctx.root_ui(|ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        picker.ui(ui, &theme);
                    });
                });
            });
            // A GPU-less pass cannot upload; egui requires deltas to be
            // acknowledged either way.
            output.textures_delta.clear();
        }
        if captured()
            .iter()
            .any(|l| l.contains("browser-row") && l.contains("sample.pdf"))
        {
            return; // the row laid out and logged — the smoke would find it
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let lines = captured();
    panic!("the picker never logged its row. all lines: {lines:?}");
}
