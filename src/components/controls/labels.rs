use crate::theme::{body_font, heading_font, muted, secondary_font};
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
        t.accent_color,
        title(t, label),
        egui::TextWrapMode::Extend,
    )
}

pub enum Tone {
    Accent,
    Positive,
}

pub fn metric_row(
    ui: &mut Ui,
    t: &ThemeConfig,
    glyph: Icon,
    tone: Tone,
    label: &str,
    value: &str,
    hint: &str,
) {
    let color = match tone {
        Tone::Accent => t.accent_color,
        Tone::Positive => t.positive_color,
    };
    ui.horizontal_wrapped(|ui| {
        icon_label(
            ui,
            glyph,
            16.,
            color,
            field_label(t, label),
            egui::TextWrapMode::Extend,
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            let response = ui.label(value);
            if hint != value {
                response.on_hover_text(hint);
            }
        });
    });
}

pub fn notice(t: &ThemeConfig, text: impl Into<String>) -> RichText {
    secondary(t, text).color(t.accent_color)
}

pub fn compact_heading(
    ui: &mut Ui,
    t: &ThemeConfig,
    width: f32,
    glyph: Icon,
    full: &str,
    short: &str,
) {
    let available = width - 19. - ui.spacing().item_spacing.x;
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
    let text_start = icon_size + ui.spacing().item_spacing.x;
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
