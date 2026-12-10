#![windows_subsystem = "windows"]

use eframe::egui;
use folio::instance::{self, Launch};
use std::path::PathBuf;

fn main() -> eframe::Result {
    let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    // Files opened from Windows Explorer go to the Folio window that is open already.
    let inbox = match instance::start(&files) {
        Launch::HandedOver => return Ok(()),
        Launch::Open(inbox) => inbox,
    };
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Folio")
        .with_inner_size([1120.0, 680.0])
        .with_min_inner_size([640.0, 420.0])
        .with_drag_and_drop(true);
    // The same drawing as the exe's icon (assets/folio.ico), made by scripts/make-icon.ps1.
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/folio.png")) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "Folio",
        options,
        Box::new(move |cc| {
            let mut app = folio::app::App::new(cc, files)?;
            app.receive_files(inbox);
            Ok(Box::new(app))
        }),
    )
}
