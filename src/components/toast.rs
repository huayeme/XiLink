use crate::{controls, theme::PANEL_PADDING, Icon, ThemeConfig};
use std::sync::Arc;

const DISPLAY_SECONDS: f64 = 3.0;
const FADE_SECONDS: f64 = 0.5;

#[derive(Clone)]
struct ToastMessage {
    text: Arc<str>,
    is_error: bool,
    expires_at: f64,
}

#[derive(Default)]
pub(crate) struct Toast {
    current: Option<ToastMessage>,
    alert: Option<ToastMessage>,
}

impl Toast {
    /// Keep the identity after expiration so polling cannot replay the same failure.
    pub(crate) fn set_alert(&mut self, alert: Option<&Arc<str>>, now: f64) {
        if let (Some(previous), Some(next)) = (&self.alert, alert) {
            if Arc::ptr_eq(&previous.text, next) {
                return;
            }
        }
        self.alert = alert.map(|text| ToastMessage {
            text: text.clone(),
            is_error: true,
            expires_at: now + DISPLAY_SECONDS,
        });
        if alert.is_some() && self.current.as_ref().is_some_and(|m| !m.is_error) {
            self.current = None;
        }
    }

    pub(crate) fn replace(&mut self, text: String, is_error: bool, current_time: f64) {
        if !is_error
            && self
                .alert
                .iter()
                .chain(&self.current)
                .any(|message| message.is_error && current_time < message.expires_at)
        {
            return;
        }
        self.current = Some(ToastMessage {
            text: text.into(),
            is_error,
            expires_at: current_time + DISPLAY_SECONDS,
        });
    }

    fn visible(&mut self, now: f64) -> Option<ToastMessage> {
        if self.current.as_ref().is_some_and(|m| m.expires_at <= now) {
            self.current = None;
        }
        let alert = self.alert.as_ref().filter(|m| now < m.expires_at);
        match (alert, self.current.as_ref()) {
            (Some(a), Some(b)) => Some(ToastMessage {
                text: format!("{}\n{}", a.text, b.text).into(),
                is_error: true,
                expires_at: a.expires_at.min(b.expires_at),
            }),
            (Some(m), None) | (None, Some(m)) => Some(m.clone()),
            (None, None) => None,
        }
    }

    pub(crate) fn show(
        &mut self,
        ctx: &egui::Context,
        theme: &ThemeConfig,
        shadow: egui::Color32,
        current_time: f64,
    ) {
        let Some(message) = self.visible(current_time) else {
            return;
        };
        let remaining = message.expires_at - current_time;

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
                            egui::RichText::new(message.text.as_ref()).color(text_color),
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
    fn an_alert_expires_on_recovery_and_never_clears_another_error() {
        let mut toast = Toast::default();
        let alert: Arc<str> = "recording".into();
        toast.set_alert(Some(&alert), 1.);
        toast.set_alert(Some(&alert), 2.);
        assert_eq!(toast.alert.as_ref().unwrap().expires_at, 4.);
        let next: Arc<str> = "recording".into();
        toast.set_alert(Some(&next), 2.);
        assert_eq!(toast.alert.as_ref().unwrap().expires_at, 5.);
        toast.set_alert(None, 2.);
        assert!(toast.visible(2.).is_none());
        toast.set_alert(Some(&alert), 3.);
        toast.replace("recording".into(), true, 3.);
        toast.set_alert(None, 3.);
        assert_eq!(toast.current.as_ref().unwrap().text.as_ref(), "recording");
    }

    #[test]
    fn two_error_sources_expire_independently_in_either_order() {
        let mut toast = Toast::default();
        let disk = Arc::from("disk");
        toast.replace("config".into(), true, 1.);
        toast.set_alert(Some(&disk), 2.);
        toast.replace("info".into(), false, 2.5);
        assert_eq!(&*toast.visible(3.).unwrap().text, "disk\nconfig");
        assert_eq!(&*toast.visible(4.).unwrap().text, "disk");
        toast.replace("serial".into(), true, 4.5);
        assert_eq!(&*toast.visible(5.).unwrap().text, "serial");
        toast.set_alert(Some(&disk), 6.);
        assert!(toast.visible(8.).is_none());
    }

    #[test]
    fn routine_messages_do_not_hide_an_active_error() {
        let mut toast = Toast::default();
        toast.replace("capture failed".into(), true, 2.);
        toast.replace("port open".into(), false, 2.);
        toast.replace(tr!(records.cleared).into(), false, 2.5);
        assert_eq!(
            toast.current.as_ref().unwrap().text.as_ref(),
            "capture failed"
        );
        toast.replace(tr!(serial.closed).into(), false, 5.);
        assert_eq!(
            toast.current.as_ref().unwrap().text.as_ref(),
            tr!(serial.closed)
        );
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
                assert_eq!(message.text.as_ref(), "disconnected");
            } else {
                assert!(toast.current.is_none());
            }
        }
    }
}
