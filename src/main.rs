// Banconautas: cliente de APIs escrito en Rust (egui/eframe).
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod checks;
mod codegen;
mod postman;
mod prepare;
mod runner;
mod curl;
mod format;
mod history;
mod http;
mod model;
mod viewer;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Banconautas")
            .with_inner_size([1200.0, 760.0])
            .with_min_inner_size([800.0, 500.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Banconautas",
        options,
        Box::new(|cc| {
            // Para mostrar respuestas que son imágenes (PNG, JPEG, GIF, WebP…).
            egui_extras::install_image_loaders(&cc.egui_ctx);
            Ok(Box::new(app::BanconautasApp::new(cc)))
        }),
    )
}
