#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod builtin_ui;
#[cfg(windows)]
mod fonts;
#[cfg(windows)]
mod i18n;
#[cfg(windows)]
mod parameters;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod soundboard;
#[cfg(windows)]
mod soundboard_ui;
#[cfg(windows)]
mod theme;

#[cfg(windows)]
fn main() -> eframe::Result {
    eframe::run_native(
        "MixDock",
        eframe::NativeOptions {
            viewport: eframe::egui::ViewportBuilder::default()
                .with_inner_size([1180.0, 820.0])
                .with_min_inner_size([820.0, 620.0]),
            ..Default::default()
        },
        Box::new(|context| {
            theme::configure(&context.egui_ctx);
            Ok(Box::new(app::MixDockApp::new()))
        }),
    )
}

#[cfg(not(windows))]
fn main() {
    eprintln!("MixDock currently supports Windows 10 or later.");
}
