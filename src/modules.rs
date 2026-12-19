use xilink_i18n::tr;
pub mod settings;
pub mod terminal;
mod terminal_log;
#[cfg(test)]
pub(crate) mod test_ui;

fn format_choice(
    ui: &mut egui::Ui,
    theme: &xilink_ui::ThemeConfig,
    id: &str,
    mode: &mut crate::core::config::DisplayMode,
) -> bool {
    use crate::core::config::DisplayMode;
    xilink_ui::controls::choice(
        ui,
        theme,
        id,
        xilink_ui::controls::CONTROL_WIDTH,
        &[
            (DisplayMode::Ascii, tr!(settings.utf8)),
            (DisplayMode::Hex, tr!(settings.hex)),
        ],
        mode,
    )
}

/// Widgets edit a frame-local copy. Emit only the fields the user changed,
/// never a replacement for the configuration or a second persistent copy.
pub(crate) fn serial_controls(
    config: &mut crate::core::config::ConfigStore,
    render: impl FnOnce(
        &mut crate::core::config::SerialPreferences,
        &crate::core::config::CapturePreferences,
    ),
) {
    use crate::core::config::Change;
    let before = config.get().serial_preferences;
    let mut input = before;
    render(&mut input, &config.get().capture_preferences);
    if input.receive_format != before.receive_format {
        config.apply(Change::ReceiveFormat(input.receive_format));
    }
    if input.send_format != before.send_format {
        config.apply(Change::SendFormat(input.send_format));
    }
    if input.show_timestamp != before.show_timestamp {
        config.apply(Change::Timestamp(input.show_timestamp));
    }
    if input.auto_scroll != before.auto_scroll {
        config.apply(Change::AutoScroll(input.auto_scroll));
    }
    if input.append_crlf != before.append_crlf {
        config.apply(Change::AppendCrlf(input.append_crlf));
    }
}
