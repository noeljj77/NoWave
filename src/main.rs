#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod auth;
mod autostart;
mod cache;
mod config;
mod smtc;
mod soloist;
mod taskbar;
mod tray;
mod ui;
mod webapi;

use soloist::{Cmd, Notifier};
use std::cell::RefCell;

const IMAGE_CACHE_CAP: u64 = 100 * 1024 * 1024;

fn main() -> eframe::Result {
    tracing_subscriber::fmt().with_target(false).init();
    // Debug builds may run beside an installed copy.
    if !cfg!(debug_assertions) && tray::activate_existing() {
        return Ok(());
    }

    // Windows starts NoWave with --hidden at sign-in (Start with Windows).
    let start_hidden = std::env::args().any(|a| a == autostart::HIDDEN_FLAG);
    let (cfg, config_warning) = config::load();
    let supervisor = RefCell::new(None);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("NoWave")
            .with_inner_size([720.0, 560.0])
            .with_min_inner_size([560.0, 420.0])
            .with_icon(ui::app_icon()),
        ..Default::default()
    };

    let result = eframe::run_native(
        "NoWave",
        options,
        Box::new(|cc| {
            let (tx, rx) = std::sync::mpsc::channel();
            let notify = Notifier { tx, ctx: cc.egui_ctx.clone() };
            let web = webapi::spawn(cfg.spotify.client_id(), notify.clone());
            let images = cache::ImageCache::new(cfg.cache.image_dir.clone(), IMAGE_CACHE_CAP);
            let (cmd, handle) = soloist::spawn(cfg.soloist.clone(), images, notify);
            let _ = cmd.send(Cmd::Start);
            tray::spawn(cmd.clone());
            let fonts = ui::Fonts::new(&cc.egui_ctx);
            ui::install_style(&cc.egui_ctx);
            let app = ui::App::new(rx, cmd.clone(), web, &cfg, config_warning, fonts, start_hidden);
            *supervisor.borrow_mut() = Some((cmd, handle));
            Ok(Box::new(app))
        }),
    );

    smtc::close();
    tray::shutdown();
    // Window closed: stop Soloist before the process exits.
    if let Some((cmd, handle)) = supervisor.into_inner() {
        let _ = cmd.send(Cmd::Quit);
        let _ = handle.join();
    }
    result
}
