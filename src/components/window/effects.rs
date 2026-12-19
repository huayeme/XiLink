use super::SHADOW_MARGIN;
use crate::ThemeConfig;
const ANIM_DURATION: f32 = 0.1;
const PEEK_SHADOW_MULTIPLIER: f32 = 0.8;
const PEEK_SHADOW_MIN_ALPHA: f32 = 40.0;
const PEEK_BORDER_MIN_WIDTH: f32 = 1.5;

pub(super) struct FrameStyle {
    pub rect: egui::Rect,
    pub maximized: bool,
    pub opacity: f32,
    pub radius: u8,
    pub border_width: f32,
    pub border_color: egui::Color32,
    pub shadow_color: egui::Color32,
}

impl FrameStyle {
    pub fn new(ctx: &egui::Context, theme: &ThemeConfig, is_peeking: bool) -> Self {
        let peek_factor =
            ctx.animate_bool_with_time(egui::Id::unique("peek_anim"), is_peeking, ANIM_DURATION);

        let ui_alpha_factor = 1.0 - peek_factor;
        let normal_shadow_alpha = theme.shadow_color.a() as f32;
        let target_peek_shadow_alpha =
            (normal_shadow_alpha * PEEK_SHADOW_MULTIPLIER).max(PEEK_SHADOW_MIN_ALPHA);
        let final_shadow_alpha = lerp(normal_shadow_alpha, target_peek_shadow_alpha, peek_factor)
            .clamp(0.0, 255.0) as u8;

        let final_shadow_color = egui::Color32::from_black_alpha(final_shadow_alpha);

        let final_border_color = if peek_factor == 0.0 {
            theme.border_color
        } else {
            let [red, green, blue, alpha] = theme.border_color.to_srgba_unmultiplied();
            let alpha = lerp(f32::from(alpha), 255.0, peek_factor) as u8;
            egui::Color32::from_rgba_unmultiplied(red, green, blue, alpha)
        };

        let (absolute_window_rect, is_maximized) = super::visual_bounds(ctx);
        let title_h_f32 = theme.title_bar_height as f32;
        let max_allowed_radius = title_h_f32 / 2.0;
        let actual_corner_radius_u8 = if is_maximized {
            0
        } else {
            (max_allowed_radius * theme.corner_proportion.clamp(0.0, 1.0)).round() as u8
        };
        let normal_border_w = theme.border_thickness as f32;
        let peek_border_w = normal_border_w.max(PEEK_BORDER_MIN_WIDTH);
        let active_border_w = if is_maximized {
            0.0
        } else {
            lerp(normal_border_w, peek_border_w, peek_factor)
        };

        Self {
            rect: absolute_window_rect,
            maximized: is_maximized,
            opacity: ui_alpha_factor,
            radius: actual_corner_radius_u8,
            border_width: active_border_w,
            border_color: final_border_color,
            shadow_color: final_shadow_color,
        }
    }

    pub fn paint(&self, painter: &egui::Painter, theme: &ThemeConfig) {
        let safe_spread = theme.shadow_spread.min(SHADOW_MARGIN as u32);
        let safe_blur = theme
            .shadow_blur
            .min((SHADOW_MARGIN as u32).saturating_sub(safe_spread));
        if !self.maximized && (safe_blur > 0 || safe_spread > 0) && theme.shadow_color.a() > 0 {
            let shadow = eframe::epaint::Shadow {
                offset: [0, 0],
                blur: safe_blur.min(255) as u8,
                spread: safe_spread.min(255) as u8,
                color: self.shadow_color,
            };
            painter.add(shadow.as_shape(self.rect, egui::CornerRadius::same(self.radius)));
        }

        painter.rect(
            self.rect,
            self.radius,
            theme.bg_color.gamma_multiply(self.opacity),
            egui::Stroke::new(self.border_width, self.border_color),
            egui::StrokeKind::Inside,
        );
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn fade_shape(shape: &mut egui::Shape, opacity: f32) {
    match shape {
        // Let the tessellator fade the visible vertices. Recoloring a shared
        // galley here would copy even the off-screen rows of a long draft.
        egui::Shape::Text(text) => text.opacity_factor *= opacity,
        egui::Shape::Vec(shapes) => {
            for child in shapes {
                fade_shape(child, opacity);
            }
        }
        _ => eframe::epaint::shape_transform::adjust_colors(shape, move |color| {
            if *color != egui::Color32::PLACEHOLDER {
                *color = color.gamma_multiply(opacity);
            }
        }),
    }
}

pub(super) fn fade_shapes(
    paint: &mut egui::layers::PaintList,
    start: egui::layers::ShapeIdx,
    opacity: f32,
) {
    for index in start.0..paint.next_idx().0 {
        let index = egui::layers::ShapeIdx(index);
        if opacity == 0. {
            paint.reset_shape(index);
        } else {
            paint.mutate_shape(index, |clipped| fade_shape(&mut clipped.shape, opacity));
        }
    }
}

pub(super) fn fade_floating_layers(ctx: &egui::Context, opacity: f32) {
    if opacity >= 1. {
        return;
    }
    let layers = ctx.memory(|memory| memory.areas().visible_layer_ids());
    ctx.graphics_mut(|graphics| {
        for layer in layers
            .into_iter()
            .filter(|id| id.order > egui::Order::Background)
        {
            if let Some(paint) = graphics.get_mut(layer) {
                fade_shapes(paint, egui::layers::ShapeIdx(0), opacity);
            }
        }
    });
}
