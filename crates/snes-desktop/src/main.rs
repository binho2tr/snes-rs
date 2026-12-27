//! A janela do emulador: biblioteca de jogos, vídeo, som e controles.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod catalog;
mod input;
mod library;
mod net;
mod pacer;
mod queue;
mod save;
mod session;
mod states;
mod store;
mod ui;
mod video;

use std::path::PathBuf;
use std::process::ExitCode;

use eframe::egui::ViewportBuilder;

fn main() -> ExitCode {
    let open = std::env::args_os().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_title("snes-rs")
            .with_app_id("snes-rs")
            .with_inner_size([1280.0, 720.0])
            .with_min_inner_size([760.0, 520.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    let start: eframe::AppCreator =
        Box::new(move |creation| Ok(Box::new(ui::App::new(&creation.egui_ctx, open.as_deref())?)));
    match eframe::run_native("snes-rs", options, start) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            rfd::MessageDialog::new()
                .set_level(rfd::MessageLevel::Error)
                .set_title("snes-rs")
                .set_description(format!("Não consegui abrir a janela.\n\n{error}"))
                .show();
            ExitCode::FAILURE
        }
    }
}
