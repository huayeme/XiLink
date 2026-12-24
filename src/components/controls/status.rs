use super::{field_label, icon_label, paint_centered_text, panels::card};
use crate::theme::{body_font, line, muted, secondary_font, INLINE_GAP, SECTION_GAP};
use crate::{Icon, ThemeConfig};
use egui::{pos2, vec2, Align, Color32, Layout, Rect, Response, Sense, TextWrapMode, Ui};
use xilink_i18n::tr;

const ICON: f32 = 16.;

pub struct TransferRow {
    pub total: String,
    pub exact_total: String,
    pub rate: String,
    pub exact_rate: String,
}

/// The rate column has a shared right edge. Keep totals aligned even when
/// only one direction is active or changes units.
pub fn transfer_stats(ui: &mut Ui, t: &ThemeConfig, rows: [TransferRow; 2]) {
    let width = ui.available_width();
    let size = |s: &str, font: egui::FontId| {
        ui.painter()
            .layout_no_wrap(s.to_owned(), font, t.text_color)
            .size()
            .x
            .ceil()
    };
    let measure = |font: egui::FontId| {
        let total = size(&rows[0].total, font.clone()).max(size(&rows[1].total, font.clone()));
        let rate = size(&rows[0].rate, font.clone()).max(size(&rows[1].rate, font));
        (total, rate)
    };
    let (mut total, mut rate) = measure(body_font(t));
    let label = size(tr!(stats.received), body_font(t)).max(size(tr!(stats.sent), body_font(t)));
    let compact = width < ICON + label + total + rate + 3. * INLINE_GAP;
    let font = if compact && width < ICON + total + rate + 2. * INLINE_GAP {
        (total, rate) = measure(secondary_font(t));
        secondary_font(t)
    } else {
        body_font(t)
    };
    let label_width = if compact {
        ICON
    } else {
        ICON + INLINE_GAP + label
    };
    let rate_column = rate.max(
        (width * 0.33)
            .round()
            .min(width - label_width - total - 2. * INLINE_GAP),
    );
    let directions = [
        (Icon::Down, t.icon_color, tr!(stats.received)),
        (Icon::Up, t.positive_color, tr!(stats.sent)),
    ];
    for ((glyph, color, name), row) in directions.into_iter().zip(rows) {
        ui.horizontal(|ui| {
            if compact {
                let (rect, response) = ui.allocate_exact_size(vec2(ICON, ICON), Sense::hover());
                glyph.paint(ui.painter(), rect.center(), ICON, color);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), name)
                });
                response.on_hover_text(name);
            } else {
                icon_label(
                    ui,
                    glyph,
                    ICON,
                    color,
                    field_label(t, name),
                    TextWrapMode::Extend,
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let value = ui.add(
                    egui::Label::new(egui::RichText::new(&row.rate).font(font.clone())).truncate(),
                );
                let padding = rate_column - value.rect.width();
                if row.rate != row.exact_rate {
                    value.on_hover_text(row.exact_rate);
                }
                ui.add_space(padding.max(0.));
                let value = ui.add(
                    egui::Label::new(egui::RichText::new(&row.total).font(font.clone())).truncate(),
                );
                if row.total != row.exact_total {
                    value.on_hover_text(row.exact_total);
                }
            });
        });
    }
}

pub fn status(
    ui: &Ui,
    t: &ThemeConfig,
    r: Rect,
    duration: &str,
    cpu: &str,
    memory: &str,
    error: Option<&str>,
) -> Option<Response> {
    card(ui, t, r);
    let p = ui.painter();
    let cy = r.center().y;
    let inset = SECTION_GAP + 1.;
    let metric = |x: f32, icon: Icon, tint: Color32, name: &str, value: &str| {
        let label = p.layout_no_wrap(name.to_owned(), secondary_font(t), muted(t));
        let number = p.layout_no_wrap(value.to_owned(), secondary_font(t), t.text_color);
        let text_x = x + ICON + INLINE_GAP;
        let value_x = text_x + label.size().x + INLINE_GAP;
        let end = value_x + number.size().x;
        let y = paint_centered_text(p, pos2(text_x, cy), Align::Min, label, muted(t));
        icon.paint_for_label(p, pos2(x + ICON / 2., y), ICON, tint);
        paint_centered_text(p, pos2(value_x, cy), Align::Min, number, t.text_color);
        let bounds = Rect::from_x_y_ranges(x..=end, r.y_range());
        let response = ui.interact(bounds, ui.scope_id().with(name), Sense::hover());
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), name));
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_label(name);
            node.set_value(value);
        });
        end
    };
    let left = metric(
        r.left() + inset,
        Icon::Clock,
        t.icon_color,
        tr!(status.duration),
        duration,
    );
    let width = |text: &str| {
        p.layout_no_wrap(text.to_owned(), secondary_font(t), t.text_color)
            .size()
            .x
    };
    // Reserve space for changing digits so sampling never moves the icons.
    let offset = ICON + 2. * INLINE_GAP;
    let memory_x = r.right()
        - inset
        - offset
        - width(tr!(status.memory))
        - width(memory).max(width("888.8 MB"));
    let divider = memory_x - SECTION_GAP - 0.5;
    let cpu_x = divider
        - SECTION_GAP
        - 0.5
        - offset
        - width(tr!(status.cpu))
        - width(cpu).max(width("100.0%"));
    metric(cpu_x, Icon::Cpu, t.cpu_color, tr!(status.cpu), cpu);
    metric(
        memory_x,
        Icon::Memory,
        t.memory_color,
        tr!(status.memory),
        memory,
    );
    p.line_segment([pos2(divider, cy - 7.), pos2(divider, cy + 7.)], line(t));

    let error = error?;
    let start = left + SECTION_GAP;
    let width = (cpu_x - start - SECTION_GAP).max(0.);
    let text = egui::WidgetText::from(
        egui::RichText::new(error)
            .font(secondary_font(t))
            .color(t.danger_color),
    )
    .into_galley(
        ui,
        Some(TextWrapMode::Truncate),
        width,
        egui::TextStyle::Small,
    );
    let bounds = Rect::from_x_y_ranges(start..=start + text.size().x, r.y_range());
    paint_centered_text(p, pos2(start, cy), Align::Min, text, t.danger_color);
    let response = ui.interact(bounds, ui.scope_id().with("save-error"), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), error));
    Some(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_keeps_both_errors_between_metrics_at_minimum_window_width() {
        for appearance in [crate::Appearance::Light, crate::Appearance::Dark] {
            let theme = ThemeConfig::for_appearance(appearance);
            let ctx = egui::Context::default();
            let mut output = ctx.run_ui(Default::default(), |ui| {
                theme.apply(ui);
                let bounds = Rect::from_min_size(ui.min_rect().min, vec2(776., 42.));
                let error = tr!(
                    status.combined,
                    capture = tr!(status.previous_failed),
                    config = tr!(config.unsaved)
                );
                let response = status(
                    ui,
                    &theme,
                    bounds,
                    "100:12:30",
                    "100.0%",
                    "12288.0 MB",
                    Some(&error),
                )
                .unwrap();
                assert!(bounds.contains_rect(response.rect));
                assert!(response.rect.left() > bounds.left() + 100.);
                assert!(response.rect.right() < bounds.right() - 250.);
            });
            output.textures_delta.clear();
        }
    }
}
