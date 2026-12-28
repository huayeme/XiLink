#![windows_subsystem = "windows"]
#![forbid(clippy::disallowed_methods, clippy::disallowed_types)]

include!(concat!(env!("OUT_DIR"), "/defaults.rs"));

mod app;
mod core;
mod modules;

use eframe::egui;
use xilink_ui::Window;

fn main() -> Result<(), eframe::Error> {
    let instance = match core::update::Instance::enter() {
        Ok(guard) => Some(guard),
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
        Err(_) => None,
    };
    let (notices, inbox) = core::events::NoticeInbox::new();

    let runtime_log = core::logger::init(notices.clone());

    let (app_name, options) = native_window();
    eframe::run_native(
        app_name,
        options,
        Box::new(|cc| {
            Window::setup(cc, Some(include_bytes!("static/HarmonyOS.ttf")));
            Ok(Box::new(app::MyApp::new(
                notices,
                inbox,
                runtime_log,
                instance,
            )))
        }),
    )
}

fn native_window() -> (&'static str, eframe::NativeOptions) {
    let icon_data = if let Ok(image) = image::load_from_memory_with_format(
        include_bytes!("static/XiLink.png"),
        image::ImageFormat::Png,
    ) {
        let image = image.into_rgba8();
        let (width, height) = image.dimensions();
        Some(std::sync::Arc::new(egui::IconData {
            rgba: image.into_raw(),
            width,
            height,
        }))
    } else {
        None
    };

    let options = eframe::NativeOptions {
        // egui-winit folds CRLF to LF before the app sees a paste. Handle the
        // Windows clipboard shortcuts in raw_input_hook while the keys are intact.
        #[cfg(windows)]
        clipboard_shortcuts: false,
        ..Window::native_options(icon_data)
    };
    (env!("CARGO_BIN_NAME"), options)
}

#[test]
fn taskbar_title_is_only_the_app_name() {
    let (app_name, options) = native_window();
    let title = options.viewport.title.as_deref().unwrap_or(app_name);
    assert_eq!(title, "XiLink");
}
