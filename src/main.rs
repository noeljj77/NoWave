#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod soloist;
mod ui;

use soloist::{Cmd, Notifier};
use std::cell::RefCell;

fn main() -> eframe::Result {
    tracing_subscriber::fmt().with_target(false).init();

    let (cfg, config_warning) = config::load();
    let supervisor = RefCell::new(None);

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("NoWave")
            .with_inner_size([460.0, 220.0])
            .with_min_inner_size([360.0, 180.0]),
        ..Default::default()
    };

    let result = eframe::run_native(
        "NoWave",
        options,
        Box::new(|cc| {
            let (tx, rx) = std::sync::mpsc::channel();
            let notify = Notifier { tx, ctx: cc.egui_ctx.clone() };
            let (cmd, handle) = soloist::spawn(cfg.soloist.clone(), notify);
            let _ = cmd.send(Cmd::Start);
            let app = ui::App::new(rx, cmd.clone(), &cfg, config_warning);
            *supervisor.borrow_mut() = Some((cmd, handle));
            Ok(Box::new(app))
        }),
    );

    // Window closed: stop Soloist before the process exits.
    if let Some((cmd, handle)) = supervisor.into_inner() {
        let _ = cmd.send(Cmd::Quit);
        let _ = handle.join();
    }
    result
}
