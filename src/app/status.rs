use crate::core::resources::Usage;
use crate::modules::terminal::Terminal;
use eframe::egui;
use std::time::Duration;
use xilink_i18n::tr;
use xilink_ui::{controls, ThemeConfig};

fn duration(elapsed: Option<Duration>) -> String {
    let Some(time) = elapsed else {
        return tr!(status.disconnected).into();
    };
    let seconds = time.as_secs();
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

pub(super) fn show(
    ui: &egui::Ui,
    theme: &ThemeConfig,
    rect: egui::Rect,
    terminal: &mut Terminal,
    usage: Usage,
    config_error: Option<&str>,
) {
    let duration = duration(terminal.connected_for());
    let cpu = usage
        .cpu_percent
        .map(|percent| tr!(status.cpu_value, percent = percent));
    let memory = usage
        .working_set
        .map(|bytes| tr!(status.memory_value, mb = bytes as f64 / 1_000_000.));
    let capture_error = terminal.present_capture_error();
    let combined;
    let hint = match (capture_error, config_error) {
        (Some((capture, _)), Some(_)) => {
            combined = tr!(
                status.combined,
                capture = capture,
                config = tr!(config.unsaved)
            );
            Some(combined.as_str())
        }
        (Some((capture, _)), None) => Some(capture),
        (None, Some(_)) => Some(tr!(config.unsaved)),
        (None, None) => None,
    };
    if let Some(error) = controls::status(
        ui,
        theme,
        rect,
        &duration,
        cpu.as_deref().unwrap_or(tr!(status.unavailable)),
        memory.as_deref().unwrap_or(tr!(status.unavailable)),
        hint,
    ) {
        error.on_hover_ui(|ui| {
            if let Some((_, reason)) = capture_error {
                controls::label(ui, tr!(capture.stopped, reason = reason));
            }
            if let Some(error) = config_error {
                controls::label(ui, error);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_distinguishes_disconnected_from_zero_and_does_not_wrap_at_midnight() {
        assert_eq!(duration(None), "--:--:--");
        assert_eq!(duration(Some(Duration::ZERO)), "00:00:00");
        assert_eq!(duration(Some(Duration::from_secs(360_123))), "100:02:03");
    }
}
