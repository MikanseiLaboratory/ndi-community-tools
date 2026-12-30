//! NDI Community Tools — Access Manager (read-only viewer).
//!
//! This binary only displays the native NDI configuration file and the Windows
//! management policy that overrides it. It never edits either one. There is no
//! NCT-specific configuration, no Performance tab, and no editing feature.

// Release builds should not open a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod policy;
mod settings;

use nct_core::{LaunchOverrides, tr};

fn main() -> eframe::Result {
    nct_core::init_logging();
    let overrides = LaunchOverrides::from_process();
    let language = overrides.language;
    let theme = overrides.theme;

    let title = tr(
        language,
        "NDI Access Manager — Read-only viewer · NDI Community Tools",
        "NDI Access Manager — 読み取り専用ビューアー · NDI Community Tools",
    );
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([1100.0, 820.0])
            .with_min_inner_size([760.0, 520.0]),
        ..Default::default()
    };

    eframe::run_native(
        "nct-access-manager",
        options,
        Box::new(move |creation_context| {
            nct_ui::setup(&creation_context.egui_ctx, theme);
            Ok(Box::new(app::AccessManagerApp::new(language)))
        }),
    )
}
