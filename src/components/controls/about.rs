use super::{
    centered_label, field_height, field_label, label, paint_centered_text, secondary, Button,
    ButtonResponse,
};
use crate::{
    theme::{
        self, body_font, line, muted, window_title_font, COMPACT_ROW_HEIGHT, CONTROL_WIDTH,
        INLINE_GAP, PANEL_PADDING, SECTION_GAP,
    },
    Icon, ThemeConfig,
};
use egui::{pos2, vec2, Align, Color32, Layout, Sense, Ui};

/// The identity occupies the same space regardless of update activity.
pub fn product_identity(
    ui: &mut Ui,
    t: &ThemeConfig,
    logo: Icon,
    name: &str,
    version: &str,
    author: &str,
) {
    let p = ui.painter().clone();
    let logo_size = field_height(ui, t) * 2.;
    let pad = SECTION_GAP;
    let height = pad
        + logo_size
        + INLINE_GAP
        + COMPACT_ROW_HEIGHT
        + INLINE_GAP
        + COMPACT_ROW_HEIGHT
        + pad * 2.;
    let (area, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let center = area.center().x;
    logo.paint(
        &p,
        area.center_top() + vec2(0., pad + logo_size / 2.),
        logo_size,
        Color32::WHITE,
    );
    let name_y = area.top() + pad + logo_size + INLINE_GAP + COMPACT_ROW_HEIGHT / 2.;
    centered_label(
        &p,
        pos2(center, name_y),
        Align::Center,
        name,
        window_title_font(t),
        t.text_color,
    );
    let y = name_y + COMPACT_ROW_HEIGHT + INLINE_GAP;
    let details = [
        (xilink_i18n::tr!(update.current), muted(t)),
        (version, t.text_color),
        (xilink_i18n::tr!(update.developer), muted(t)),
        (author, t.text_color),
    ];
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Label,
            true,
            format!(
                "{name} {} {version} {} {author}",
                details[0].0, details[2].0
            ),
        )
    });
    let labels = details.map(|(s, color)| p.layout_no_wrap(s.to_owned(), body_font(t), color));
    let divider = SECTION_GAP * 2. + line(t).width;
    let width = labels.iter().map(|g| g.size().x).sum::<f32>() + 2. * INLINE_GAP + divider;
    let mut x = center - width / 2.;
    for (i, g) in labels.into_iter().enumerate() {
        let w = g.size().x;
        paint_centered_text(&p, pos2(x, y), Align::Min, g, details[i].1);
        x += w;
        if i == 1 {
            let half = body_font(t).size / 2.;
            p.vline(x + divider / 2., y - half..=y + half, theme::field_line(t));
            x += divider;
        } else {
            x += INLINE_GAP;
        }
    }
}

pub fn settings_card(ui: &mut Ui, t: &ThemeConfig, body: impl FnOnce(&mut Ui)) {
    egui::Frame::NONE
        .fill(t.surface_color)
        .corner_radius(t.panel_radius())
        .stroke(line(t))
        .inner_margin(PANEL_PADDING)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(INLINE_GAP, 0.);
            body(ui);
        });
}

pub fn version_row(ui: &mut Ui, t: &ThemeConfig, status: &str, version: &str) {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), COMPACT_ROW_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            label(ui, status);
            let mut font = window_title_font(t);
            font.size = body_font(t).size;
            label(ui, egui::RichText::new(version).font(font));
        },
    );
}

pub fn bullet(ui: &mut Ui, t: &ThemeConfig, text: &str) {
    let offset = 2. * INLINE_GAP;
    let top = ui.next_widget_position();
    let row = ui.fonts_mut(|f| f.row_height(&body_font(t)));
    ui.painter()
        .circle_filled(top + vec2(INLINE_GAP / 2., row / 2.), 2., muted(t));
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(
            top + vec2(offset, 0.),
            vec2((ui.available_width() - offset).max(0.), row),
        )),
        |ui| {
            ui.add(egui::Label::new(field_label(t, text)).wrap());
        },
    );
}

pub fn action_row(
    ui: &mut Ui,
    t: &ThemeConfig,
    status: Option<&str>,
    button: Button<'_>,
) -> ButtonResponse {
    let width = ui.available_width();
    let Some(status) = status else {
        return ui
            .allocate_ui_with_layout(
                vec2(width, field_height(ui, t)),
                Layout::right_to_left(Align::Center),
                |ui| button.show_width(ui, CONTROL_WIDTH.min(width)),
            )
            .inner;
    };
    let text = secondary(t, status);
    let label_width = width - CONTROL_WIDTH - INLINE_GAP;
    if label_width < 120. {
        ui.add(egui::Label::new(text).wrap());
        ui.add_space(INLINE_GAP);
        return button.show_width(ui, CONTROL_WIDTH.min(width));
    }
    ui.allocate_ui_with_layout(
        vec2(width, field_height(ui, t)),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.allocate_ui_with_layout(
                vec2(label_width, field_height(ui, t)),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.set_width(label_width);
                    ui.add(egui::Label::new(text).wrap());
                },
            );
            button.show_width(ui, CONTROL_WIDTH)
        },
    )
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_notes_wrap_and_actions_stay_inside_the_card() {
        let ctx = egui::Context::default();
        let theme = ThemeConfig::default();
        for width in [280., 514., 554.] {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(width, 900.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    theme.apply(ui);
                    settings_card(ui, &theme, |ui| {
                        let max = ui.max_rect().right();
                        let before = ui.cursor().top();
                        bullet(ui, &theme, &"note ".repeat(75));
                        assert!(ui.cursor().top() - before > 40.);
                        let action = action_row(
                            ui,
                            &theme,
                            Some("Downloading"),
                            Button::new(&theme, "Restart"),
                        );
                        assert_eq!(action.response.rect.width(), CONTROL_WIDTH);
                        assert!(action.response.rect.right() <= max);
                        let idle = action_row(ui, &theme, None, Button::new(&theme, "Download"));
                        assert_eq!(idle.response.rect.right(), max);
                        assert_eq!(idle.response.rect.width(), CONTROL_WIDTH);
                        assert!(ui.min_rect().right() <= max);
                    });
                },
            )
            .textures_delta
            .clear();
        }
    }
}
