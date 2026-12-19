use super::{button_activated, centered_label, choice, reveal_on_focus};
use crate::theme::{body_font, field_line, line, muted, COMPACT_GAP, INLINE_GAP, PANEL_GAP};
use crate::{Appearance, ThemeConfig};
use egui::{vec2, Align, Color32, Rect, Sense, Stroke, StrokeKind, Ui};

const PREVIEW_SIZE: egui::Vec2 = vec2(160., 100.);

pub fn appearance_picker(
    ui: &mut Ui,
    t: &ThemeConfig,
    labels: [&str; 2],
    current: &mut Appearance,
) -> bool {
    let options = [
        (Appearance::Light, labels[0]),
        (Appearance::Dark, labels[1]),
    ];
    let width = ui.available_width();
    let gap = PANEL_GAP;
    let card_width = (width - gap) * 0.5;
    if card_width < 184. {
        return choice(ui, t, "appearance", width, &options, current);
    }
    let card_size = PREVIEW_SIZE * (card_width / PREVIEW_SIZE.x);
    let caption_height = super::field_height(ui, t) + COMPACT_GAP;
    let old = *current;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (mode, label) in options {
            let (rect, response) = ui.allocate_exact_size(card_size, Sense::click());
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            reveal_on_focus(&response);
            let active = old == mode;
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), active, label)
            });
            if button_activated(&response) {
                *current = mode;
            }

            let painter = ui.painter();
            let outline = if active {
                Stroke::new(1.5, t.accent_color)
            } else if response.hovered() || response.has_focus() {
                Stroke::new(1., t.accent_color)
            } else {
                field_line(t)
            };
            painter.rect(
                rect,
                t.ui_rounding + 2,
                t.surface_color,
                outline,
                StrokeKind::Inside,
            );
            let preview = Rect::from_min_max(
                rect.min + egui::Vec2::splat(COMPACT_GAP),
                rect.max - vec2(COMPACT_GAP, caption_height),
            );
            paint_preview(painter, preview, &ThemeConfig::for_appearance(mode));

            let center = rect.left_bottom() + vec2(PANEL_GAP + 7., -caption_height / 2.);
            let stroke = if active {
                Stroke::new(1.5, t.accent_color)
            } else {
                Stroke::new(1., muted(t))
            };
            painter.circle_stroke(center, 6.5, stroke);
            if active {
                painter.circle_filled(center, 3.5, t.accent_color);
            }
            if response.has_focus() {
                painter.circle_stroke(center, 10., Stroke::new(1., t.accent_color));
            }
            centered_label(
                painter,
                center + vec2(7. + INLINE_GAP, 0.),
                Align::Min,
                label,
                body_font(t),
                if active { t.accent_color } else { t.text_color },
            );
        }
    });
    old != *current
}

fn paint_preview(paint: &egui::Painter, pic: Rect, theme: &ThemeConfig) {
    paint.rect_filled(pic, 6, theme.bg_color);
    let scale = (pic.shrink(8.).size() / PREVIEW_SIZE).min_elem();
    let content = Rect::from_center_size(pic.center(), PREVIEW_SIZE * scale);
    let pane = |x: f32, y: f32, w: f32, h: f32| {
        let r = Rect::from_min_size(content.min + vec2(x, y) * scale, vec2(w, h) * scale);
        paint.rect(r, 4, theme.surface_color, line(theme), StrokeKind::Inside);
        r
    };
    let sidebar = pane(0., 0., 42., 100.);
    let log = pane(47., 0., 113., 68.);
    let send = pane(47., 73., 113., 27.);
    let ink = theme.text_color.gamma_multiply(0.17);
    let stripe = |r: Rect, x: f32, y: f32, w: f32, h: f32, color: Color32| {
        paint.rect_filled(
            Rect::from_min_size(r.min + vec2(x, y) * scale, vec2(w, h) * scale),
            2,
            color,
        );
    };
    stripe(sidebar, 5., 7., 21., 3., ink);
    for y in [16., 25., 34., 43.] {
        stripe(sidebar, 5., y, 32., 5., theme.control_color);
    }
    stripe(sidebar, 5., 53., 32., 8., theme.primary_fill);
    for y in [72., 82.] {
        stripe(sidebar, 5., y, 17., 3., ink);
        stripe(sidebar, 29., y, 8., 4., theme.control_color);
    }
    stripe(log, 8., 8., 41., 3., ink);
    stripe(log, 8., 21., 76., 3., ink);
    stripe(log, 8., 30., 56., 3., ink);
    stripe(log, 8., 39., 68., 3., ink);
    stripe(send, 8., 11., 35., 3., ink);
    stripe(send, 80., 9., 26., 8., theme.primary_fill);
}
