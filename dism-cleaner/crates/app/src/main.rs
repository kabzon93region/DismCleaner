//! `dism-cleaner.exe` — the windowed application.
//!
//! Console work lives in the sibling binary `dism-scan.exe`, because a GUI
//! subsystem executable has no console to print to.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> eframe::Result<()> {
    // The interface language is read before anything is drawn or logged.
    dism_rules::i18n::init_for_exe(&dism_app::settings::language());
    // Started with arguments: point the user at the console build.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        dism_app::logging::init().ok();
        dism_rules::winapi::message_box(
            "Dism+++",
            dism_rules::tr!(
                "Это окно программы.\n\nДля работы из консоли используйте dism-scan.exe:\n  dism-scan --scan    оценка объёма\n  dism-scan --clean   удаление\n  dism-scan --help    справка"
            ),
        );
        return Ok(());
    }

    let (rules, source, trust, place) = dism_app::bootstrap();
    // The icon is compiled into the exe (build.rs) *and* set on the window, so
    // the taskbar shows it even while Explorer still caches the old file icon.
    let icon = window_icon();
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([1180.0, 780.0])
        .with_min_inner_size([960.0, 620.0])
        .with_title(dism_rules::tr!("Dism+++ — очистка"));
    if let Some(icon) = icon {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Dism+++",
        options,
        Box::new(move |cc| Ok(Box::new(dism_app::app::App::new(cc, rules, source, trust, place)))),
    )
}

/// 64×64 RGBA pixels embedded at build time (no image decoder needed).
fn window_icon() -> Option<eframe::egui::IconData> {
    const SIDE: u32 = 64;
    const PIXELS: &[u8] = include_bytes!("../../../assets/appicon_64.rgba");
    let expected = (SIDE * SIDE * 4) as usize;
    if PIXELS.len() != expected {
        return None;
    }
    Some(eframe::egui::IconData {
        rgba: PIXELS.to_vec(),
        width: SIDE,
        height: SIDE,
    })
}
