#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! TypoRust: a dense, minimal font specimen browser.

mod app;
mod colorpick;

fn main() -> eframe::Result<()> {
    let directx = typorust::settings::Settings::load().directx;
    if directx && std::env::var_os("WGPU_BACKEND").is_none() {
        // DirectX 12 only, so no OpenGL driver is involved at all.
        // SAFETY: set once at start-up, before any other thread exists.
        unsafe { std::env::set_var("WGPU_BACKEND", "dx12") };
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("TypoRust")
            .with_inner_size([1280.0, 820.0])
            // First start fills the screen; after that the last size and position are remembered.
            .with_maximized(true)
            .with_min_inner_size([360.0, 240.0])
            .with_icon(eframe::egui::IconData { rgba: include_bytes!("../assets/icon_64.rgba").to_vec(), width: 64, height: 64 }),
        // OpenGL by default; DirectX if chosen in Settings (some graphics
        // drivers post-process OpenGL programs like games).
        renderer: if directx { eframe::Renderer::Wgpu } else { eframe::Renderer::Glow },
        persistence_path: Some(typorust::settings::data_dir().join("window.ron")),
        ..Default::default()
    };
    eframe::run_native("TypoRust", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)))))
}
