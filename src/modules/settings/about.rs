use crate::core::update::{Action, Phase, Updates};
use eframe::egui;
use xilink_i18n::tr;
use xilink_ui::{
    controls::{self, Button, ButtonVariant, CONTROL_WIDTH},
    Icon, ThemeConfig,
};

pub(super) fn show(ui: &mut egui::Ui, t: &ThemeConfig, updates: &mut Updates) {
    controls::product_identity(
        ui,
        t,
        Icon::Original(include_str!("../../static/icons/XiLink.svg")),
        env!("CARGO_BIN_NAME"),
        env!("CARGO_PKG_VERSION"),
        "Huaye",
    );
    let phase = updates.phase();
    let idle = matches!(phase, Phase::Idle | Phase::Retry(_));
    let mut requested = None;
    controls::settings_card(ui, t, |ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), controls::field_height(ui, t)),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                controls::form_heading(ui, t, Icon::Refresh, tr!(update.title));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if Button::new(t, tr!(update.check))
                        .enabled(idle)
                        .loading(phase == Phase::Checking)
                        .show_width(ui, CONTROL_WIDTH)
                        .clicked()
                    {
                        requested = Some(Action::Check);
                    }
                });
            },
        );
        controls::form_divider(ui, t);
        if let Some(release) = updates.release() {
            let ready = updates.downloaded();
            let status = if ready {
                tr!(update.ready)
            } else {
                tr!(update.available)
            };
            controls::version_row(ui, t, status, release.version());
            ui.add_space(controls::ROW_GAP);
            for (i, note) in release.notes().iter().enumerate() {
                if i > 0 {
                    ui.add_space(controls::INLINE_GAP);
                }
                controls::bullet(ui, t, note);
            }
            ui.add_space(controls::SECTION_GAP);
            let (action, icon, label, hint) = if ready {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(setting!(
                        update.progress_refresh_ms
                    )));
                (
                    Action::Restart,
                    Icon::Refresh,
                    tr!(update.restart),
                    updates.blocker().unwrap_or(tr!(update.later)),
                )
            } else {
                (
                    Action::Download,
                    Icon::Download,
                    tr!(update.download),
                    tr!(update.manual),
                )
            };
            let progress = match phase {
                Phase::Preparing => Some(tr!(update.preparing).to_owned()),
                Phase::Downloading(percent) => Some(tr!(update.downloading, percent = percent)),
                _ => None,
            };
            let button = Button::new(t, label)
                .id(("update", action, release.version()))
                .icon(icon)
                .variant(ButtonVariant::Primary)
                .enabled(idle && (!ready || updates.blocker().is_none()))
                .loading(progress.is_some());
            if controls::action_row(ui, t, progress.as_deref().unwrap_or(hint), button).clicked() {
                requested = Some(action)
            }
        } else if updates.problem().is_none() && !matches!(phase, Phase::Retry(_)) {
            let text = if phase == Phase::Checking {
                tr!(update.checking)
            } else {
                tr!(update.latest)
            };
            controls::label(ui, controls::field_label(t, text));
        }
        if let Phase::Retry(attempt) = phase {
            if updates.release().is_some() {
                ui.add_space(controls::ROW_GAP);
            }
            controls::label(
                ui,
                controls::secondary(
                    t,
                    tr!(
                        update.retry,
                        seconds = setting!(update.retry_seconds),
                        attempt = attempt,
                        retries = setting!(update.retries)
                    ),
                ),
            );
        }
        if let Some(problem) = updates.problem() {
            if updates.release().is_some() {
                ui.add_space(controls::ROW_GAP);
            }
            controls::validation_message(ui, t, problem);
        }
    });
    if let Some(action) = requested {
        updates.request(action, &ui.ctx().clone().into());
    }
}
