use crate::{controls, theme::PANEL_PADDING, Icon, ThemeConfig};

const DISPLAY_SECONDS: f64 =
    std::time::Duration::from_millis(crate::controls::setting!(ui.notice_ms)).as_secs_f64();
const FADE_SECONDS: f64 =
    std::time::Duration::from_millis(crate::controls::setting!(ui.fade_ms)).as_secs_f64();

struct ToastMessage {
    text: String,
    is_error: bool,
    expires_at: f64,
}

#[derive(Default)]
pub(crate) struct Toast {
    current: Option<ToastMessage>,
}

impl Toast {
    pub(crate) fn replace(&mut self, text: String, is_error: bool, current_time: f64) {
        if !is_error
            && self
                .current
                .as_ref()
                .is_some_and(|message| message.is_error && current_time < message.expires_at)
        {
            return;
        }
        self.current = Some(ToastMessage {
            text,
            is_error,
            expires_at: current_time + DISPLAY_SECONDS,
        });
    }

    pub(crate) fn show(
        &mut self,
        ctx: &egui::Context,
        theme: &ThemeConfig,
        shadow: egui::Color32,
        current_time: f64,
    ) {
        let Some(message) = &self.current else {
            return;
        };
        let remaining = message.expires_at - current_time;
        if remaining <= 0. {
            self.current = None;
            return;
        }

        let (icon, icon_color, text_color) = if message.is_error {
            (Icon::Warning, theme.danger_color, theme.danger_color)
        } else {
            (Icon::Success, theme.success_color, theme.text_color)
        };
        let background = egui::Color32::from_rgba_unmultiplied(
            theme.surface_color.r(),
            theme.surface_color.g(),
            theme.surface_color.b(),
            240,
        );
        let top = if ctx.memory(|m| m.top_modal_layer().is_some()) {
            20.
        } else {
            theme.title_bar_height as f32 + 20.
        };
        egui::Area::new(egui::Id::unique("global_toast"))
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::CENTER_TOP, [0., top])
            .show(ctx, |ui| {
                ui.set_max_width(ctx.content_rect().width() * 0.8);
                ui.multiply_opacity((remaining / FADE_SECONDS).min(1.) as f32);
                egui::Frame::NONE
                    .inner_margin(PANEL_PADDING)
                    .corner_radius(theme.panel_radius())
                    .fill(background)
                    .shadow(eframe::epaint::Shadow {
                        offset: [0, 4],
                        blur: theme.shadow_blur as u8,
                        spread: 0,
                        color: shadow,
                    })
                    .stroke(egui::Stroke::new(
                        theme.border_thickness as f32,
                        theme.border_color,
                    ))
                    .show(ui, |ui| {
                        controls::icon_label(
                            ui,
                            icon,
                            20.,
                            icon_color,
                            egui::RichText::new(&message.text).color(text_color),
                            egui::TextWrapMode::Wrap,
                        );
                    });
            });

        if remaining > FADE_SECONDS {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(remaining - FADE_SECONDS));
        } else {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xilink_i18n::tr;

    #[test]
    fn routine_messages_do_not_hide_an_active_error() {
        let mut toast = Toast::default();
        toast.replace("send failed".into(), true, 2.);
        toast.replace(tr!(records.copied).into(), false, 2.);
        toast.replace(tr!(records.cleared).into(), false, 2.5);
        assert_eq!(toast.current.as_ref().unwrap().text, "send failed");
        toast.replace(tr!(records.copied).into(), false, 5.);
        assert_eq!(toast.current.as_ref().unwrap().text, tr!(records.copied));
    }

    #[test]
    fn latest_notification_replaces_and_extends_the_previous_message() {
        let ctx = egui::Context::default();
        let theme = ThemeConfig::default();
        let mut toast = Toast::default();
        toast.replace("connected".into(), false, 0.);
        toast.replace("disconnected".into(), true, 2.);
        for now in [3., 4.8, 5.] {
            ctx.run_ui(
                egui::RawInput {
                    time: Some(now),
                    ..Default::default()
                },
                |_| {
                    toast.show(&ctx, &theme, theme.shadow_color, now);
                },
            )
            .textures_delta
            .clear();
            if now < 5. {
                let message = toast.current.as_ref().unwrap();
                assert!(message.is_error);
                assert_eq!(message.text, "disconnected");
            } else {
                assert!(toast.current.is_none());
            }
        }
    }
}
