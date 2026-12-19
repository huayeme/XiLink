mod effects;
mod native;
mod resize;
#[cfg(test)]
mod tests;
mod title;

use crate::{theme, toast::Toast, Appearance, ThemeConfig};
use effects::FrameStyle;
pub use title::TitleBar;

pub(crate) const DEFAULT_VISUAL_SIZE: egui::Vec2 = egui::vec2(1280., 800.);
const SHADOW_MARGIN: f32 = 16.0;
const BTN_RADIUS_RATIO: f32 = 0.15;

pub(crate) fn visual_bounds(ctx: &egui::Context) -> (egui::Rect, bool) {
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    let margin = if maximized { 0. } else { SHADOW_MARGIN };
    (ctx.content_rect().shrink(margin), maximized)
}

pub struct Window {
    init_frames: u8,
    startup_frame_count: u8,
    last_appearance: Option<Appearance>,
    is_dragging_window: bool,
    toast: Toast,
    window_min_size: Option<egui::Vec2>,
    window_min_x_toast_shown: bool,
    window_min_y_toast_shown: bool,
    ignore_min_size_toast_frames: u8,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            last_appearance: None,
            init_frames: 0,
            startup_frame_count: 0,
            is_dragging_window: false,
            toast: Toast::default(),
            window_min_size: None,
            window_min_x_toast_shown: false,
            window_min_y_toast_shown: false,
            ignore_min_size_toast_frames: 10,
        }
    }
}

impl Window {
    pub fn set_alert(&mut self, message: Option<&std::sync::Arc<str>>, now: f64) {
        self.toast.set_alert(message, now);
    }

    pub fn notify(&mut self, text: String, is_error: bool, current_time: f64) {
        self.toast.replace(text, is_error, current_time);
    }

    pub fn show(
        &mut self,
        root: &mut egui::Ui,
        theme: &ThemeConfig,
        drag_transparent: bool,
        mut title: TitleBar<'_>,
        body: impl FnOnce(&mut egui::Ui, WindowContent),
    ) {
        if self.init_frames < 2 {
            return;
        }

        let ctx = &root.ctx().clone();
        let current_time = ctx.input(|i| i.time);
        let is_peeking =
            (drag_transparent && self.is_dragging_window) || ctx.input(|i| i.modifiers.alt);
        if self.last_appearance != Some(theme.appearance)
            || root.spacing().interact_size.y != theme::field_height(root, theme)
        {
            theme.apply(root);
            self.last_appearance = Some(theme.appearance);
        }

        let frame = FrameStyle::new(ctx, theme, is_peeking);
        self.check_minimum(frame.rect.size(), current_time);
        egui::CentralPanel::no_frame().show(root, |ui| {
            frame.paint(ui.painter(), theme);
            let (response, hovering) = title.show(ui, theme, &frame);
            let mut rect = frame.rect;
            rect.min.y = response.rect.bottom();
            self.interact(ui, &frame, response, hovering);
            body(
                ui,
                WindowContent {
                    rect,
                    action_active: title.active,
                    outer: frame.rect,
                    radius: frame.radius,
                    opacity: frame.opacity,
                    overlay: theme.overlay_color,
                },
            );
            self.toast
                .show(ctx, theme, frame.shadow_color, current_time);
        });
        effects::fade_floating_layers(ctx, frame.opacity);
    }
}

pub struct WindowContent {
    pub rect: egui::Rect,
    pub action_active: bool,
    outer: egui::Rect,
    radius: u8,
    opacity: f32,
    overlay: egui::Color32,
}

impl WindowContent {
    pub fn region(
        &self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        enabled: bool,
        show: impl FnOnce(&mut egui::Ui),
    ) {
        if !rect.is_positive() {
            return;
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.set_clip_rect(rect);
            if !enabled {
                ui.disable();
            }
            if self.opacity == 0. || self.opacity == 1. {
                ui.set_opacity(self.opacity);
                show(ui);
            } else {
                let layer = ui.layer_id();
                let start = ui.ctx().graphics_mut(|g| g.entry(layer).next_idx());
                show(ui);
                ui.ctx().graphics_mut(|g| {
                    effects::fade_shapes(g.entry(layer), start, self.opacity);
                });
            }
        });
    }

    pub fn dim(&self, ui: &egui::Ui) {
        ui.painter().rect_filled(
            self.outer,
            self.radius,
            self.overlay.gamma_multiply(self.opacity),
        );
    }
}
