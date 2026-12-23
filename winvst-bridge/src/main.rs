mod app;
mod compat;
mod config;
mod daw;
mod fixer;
mod pe;
mod scan;
mod sync;

use std::path::PathBuf;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let screenshot: Option<PathBuf> = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);

    // Text-only version of "Scan the whole Wine drive", handy from a terminal
    if args.iter().any(|a| a == "--scan-wine") {
        for prefix in scan::find_prefixes() {
            let start = std::time::Instant::now();
            let (found, files) = scan::scan_prefix(&prefix.drive_c);
            println!("{} — {} files in {:.1}s", prefix.label, files, start.elapsed().as_secs_f32());
            for f in found {
                println!("  {} (VST2 {}, VST3 {}, CLAP {})", f.path.display(), f.vst2, f.vst3, f.clap);
            }
        }
        return Ok(());
    }

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("WinVST Bridge — Windows plugins on Linux")
        .with_inner_size([1120.0, 760.0])
        .with_min_inner_size([760.0, 520.0]);

    if screenshot.is_some() {
        // Don't steal focus from whatever the person is doing
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(eframe::egui::WindowLevel::AlwaysOnBottom);
        }
    }

    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    #[cfg(target_os = "macos")]
    if screenshot.is_some() {
        use eframe::egui_winit::winit::platform::macos::EventLoopBuilderExtMacOS;
        options.event_loop_builder = Some(Box::new(|b| {
            b.with_activate_ignoring_other_apps(false);
        }));
    }

    eframe::run_native(
        "WinVST Bridge",
        options,
        Box::new(move |cc| Ok(Box::new(app::BridgeApp::new(cc, screenshot)))),
    )
}
