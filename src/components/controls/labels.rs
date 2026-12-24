use crate::theme::{body_font, heading_font, muted, secondary_font, COMPACT_GAP};
use crate::{Icon, ThemeConfig};
use egui::emath::GuiRounding as _;
use egui::{pos2, vec2, Align, Color32, FontId, Painter, Response, RichText, Sense, TextStyle, Ui};

pub fn label(ui: &mut Ui, text: impl Into<egui::WidgetText>) -> Response {
    ui.label(text)
}

pub fn title(t: &ThemeConfig, text: impl Into<String>) -> RichText {
    RichText::new(text)
        .font(heading_font(t))
        .color(t.text_color)
}

pub fn secondary(t: &ThemeConfig, text: impl Into<String>) -> RichText {
    RichText::new(text).font(secondary_font(t)).color(muted(t))
}

pub fn field_label(t: &ThemeConfig, text: impl Into<String>) -> RichText {
    RichText::new(text).font(body_font(t)).color(muted(t))
}

pub fn paint_centered_text(
    painter: &Painter,
    anchor: egui::Pos2,
    align: Align,
    galley: std::sync::Arc<egui::Galley>,
    color: Color32,
) -> f32 {
    let x = align
        .align_size_within_range(galley.size().x, anchor.x..=anchor.x)
        .min;
    let center_y = if galley.mesh_bounds.is_positive() {
        galley.mesh_bounds.center().y
    } else {
        galley.rect.center().y
    };
    let pos = pos2(x, anchor.y - center_y).round_to_pixels(painter.pixels_per_point());
    painter.galley(pos, galley, color);
    pos.y + center_y
}

pub fn centered_label(
    painter: &Painter,
    anchor: egui::Pos2,
    align: Align,
    label: impl Into<String>,
    font: FontId,
    color: Color32,
) -> f32 {
    let galley = painter.layout_no_wrap(label.into(), font, color);
    paint_centered_text(painter, anchor, align, galley, color)
}

pub fn heading(ui: &mut Ui, t: &ThemeConfig, glyph: Icon, label: &str) -> Response {
    icon_label(
        ui,
        glyph,
        19.,
        t.icon_color,
        title(t, label),
        egui::TextWrapMode::Extend,
    )
}

pub fn notice(t: &ThemeConfig, text: impl Into<String>) -> RichText {
    secondary(t, text).color(t.accent_color)
}

fn icon_gap(ui: &Ui, glyph: Icon) -> f32 {
    // Inline warnings and error toasts share the same icon-to-text spacing.
    match glyph {
        Icon::Warning => COMPACT_GAP,
        _ => ui.spacing().item_spacing.x,
    }
}

pub fn compact_heading(
    ui: &mut Ui,
    t: &ThemeConfig,
    width: f32,
    glyph: Icon,
    full: &str,
    short: &str,
) {
    let available = width - 19. - icon_gap(ui, glyph);
    for label in [full, short] {
        let size = ui
            .painter()
            .layout_no_wrap(label.to_owned(), heading_font(t), t.text_color)
            .size();
        if size.x <= available {
            heading(ui, t, glyph, label);
            break;
        }
    }
}

pub(crate) fn icon_label(
    ui: &mut Ui,
    glyph: Icon,
    icon_size: f32,
    icon_color: Color32,
    text: RichText,
    wrap: egui::TextWrapMode,
) -> Response {
    let text_start = icon_size + icon_gap(ui, glyph);
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(wrap),
        (ui.available_width() - text_start).max(0.),
        TextStyle::Body,
    );
    let (r, response) = ui.allocate_exact_size(
        vec2(text_start + galley.size().x, galley.size().y.max(icon_size)),
        Sense::hover(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), &galley.job.text)
    });
    let response = if galley.elided {
        response.on_hover_text(&galley.job.text)
    } else {
        response
    };
    let center_y = paint_centered_text(
        ui.painter(),
        r.left_center() + vec2(text_start, 0.),
        Align::Min,
        galley,
        ui.visuals().text_color(),
    );
    glyph.paint_for_label(
        ui.painter(),
        pos2(r.left() + icon_size * 0.5, center_y),
        icon_size,
        icon_color,
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warning_labels_keep_a_compact_gap_without_changing_success_messages() {
        let ctx = egui::Context::default();
        let theme = ThemeConfig::default();
        for (icon, size, gap) in [
            (Icon::Warning, 13., 6.),
            (Icon::Warning, 20., 6.),
            (Icon::Success, 20., 8.),
        ] {
            let mut output = ctx.run_ui(Default::default(), |ui| {
                theme.apply(ui);
                icon_label(
                    ui,
                    icon,
                    size,
                    theme.icon_color,
                    RichText::new("message"),
                    egui::TextWrapMode::Wrap,
                );
            });
            output.textures_delta.clear();
            let mut icon_right = None;
            let mut text_left = None;
            for part in output.shapes {
                match part.shape {
                    egui::Shape::Mesh(mesh) => icon_right = Some(mesh.calc_bounds().right()),
                    egui::Shape::Text(text) => text_left = Some(text.pos.x),
                    _ => {}
                }
            }
            assert_eq!(
                text_left.unwrap() - icon_right.unwrap(),
                gap,
                "{icon:?} {size}"
            );
        }
    }
}
