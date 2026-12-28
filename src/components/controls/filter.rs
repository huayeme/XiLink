use super::input::with_composition;
use super::{
    button_activated, choice, field_label, field_outline, invalid_outline, paint_centered_text,
    reveal_on_focus,
};
use crate::theme::{body_font, field_height, field_line, muted, COMPACT_GAP, INLINE_GAP};
use crate::{Appearance, Icon, ThemeConfig};
use egui::{pos2, vec2, Align, Color32, Key, Rect, Sense, Stroke, StrokeKind, Ui};

pub struct FilterRuleProps<'a> {
    pub theme: &'a ThemeConfig,
    pub id: egui::IdSalt,
    pub width: f32,
    pub enabled: &'a mut bool,
    pub is_exclude: &'a mut bool,
    pub query: &'a mut String,
    pub placeholder: &'a str,
    pub include_label: &'a str,
    pub exclude_label: &'a str,
    pub switch_to_exclude: &'a str,
    pub switch_to_include: &'a str,
    pub toggle_label: &'a str,
    pub remove_label: &'a str,
    pub error: Option<&'a str>,
    pub request_focus: bool,
}

#[derive(Default)]
pub struct FilterRuleOutcome {
    pub changed: bool,
    pub submitted: bool,
    pub remove: bool,
}

pub fn filter_rule_row(ui: &mut Ui, props: FilterRuleProps<'_>) -> FilterRuleOutcome {
    let t = props.theme;
    let mut outcome = FilterRuleOutcome::default();
    let row_h = field_height(ui, t);
    let width = props.width.max(140.);
    let base_id = ui.make_persistent_id(props.id);
    let check_id = base_id.with("enabled");
    let mode_id = base_id.with("mode");
    let input_id = base_id.with("query");
    let remove_id = base_id.with("remove");

    let (row_rect, _) = ui.allocate_exact_size(vec2(width, row_h), Sense::hover());
    let dim = if *props.enabled { 1.0 } else { 0.50 };
    let center_y = row_rect.center().y;

    // 1. Enable checkbox
    let check_size = 16.;
    let check_rect = Rect::from_center_size(
        pos2(row_rect.left() + check_size * 0.5, center_y),
        vec2(check_size, check_size),
    );
    let check_resp = ui
        .interact(check_rect, check_id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    check_resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::CheckBox,
            ui.is_enabled(),
            *props.enabled,
            props.toggle_label,
        )
    });
    if button_activated(&check_resp) {
        *props.enabled = !*props.enabled;
        outcome.changed = true;
    }
    reveal_on_focus(&check_resp);
    let (cb_fill, cb_stroke) = if *props.enabled {
        (t.primary_fill, Stroke::NONE)
    } else {
        (t.surface_color, field_line(t))
    };
    ui.painter()
        .rect(check_rect, 4, cb_fill, cb_stroke, StrokeKind::Inside);
    if check_resp.has_focus() {
        ui.painter().rect_stroke(
            check_rect.expand(2.),
            5,
            Stroke::new(1., t.accent_color),
            StrokeKind::Inside,
        );
    }
    if *props.enabled {
        let c = check_rect.center();
        let ink = if t.appearance == Appearance::Dark {
            t.surface_color
        } else {
            Color32::WHITE
        };
        ui.painter().add(egui::Shape::line(
            vec![
                c + vec2(-3.5, 0.2),
                c + vec2(-1.0, 2.8),
                c + vec2(3.8, -2.8),
            ],
            Stroke::new(1.7, ink),
        ));
    }
    check_resp.on_hover_text(props.toggle_label);

    // 2. Same-height, same-font click-to-toggle Include / Exclude button (no popup)
    let font = body_font(t);
    let mode_label = if *props.is_exclude {
        props.exclude_label
    } else {
        props.include_label
    };
    let inc_w = ui
        .painter()
        .layout_no_wrap(props.include_label.to_owned(), font.clone(), t.text_color)
        .size()
        .x;
    let exc_w = ui
        .painter()
        .layout_no_wrap(props.exclude_label.to_owned(), font.clone(), t.text_color)
        .size()
        .x;
    let mode_w = (inc_w.max(exc_w) + 18.).ceil();
    let mode_left = check_rect.right() + COMPACT_GAP;
    let mode_rect = Rect::from_min_size(pos2(mode_left, row_rect.top()), vec2(mode_w, row_h));
    let mode_resp = ui
        .interact(mode_rect, mode_id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    mode_resp
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), mode_label));
    if button_activated(&mode_resp) {
        *props.is_exclude = !*props.is_exclude;
        outcome.changed = true;
    }
    reveal_on_focus(&mode_resp);

    let mode_color = if *props.is_exclude {
        t.danger_color
    } else {
        t.icon_color
    }
    .gamma_multiply(dim);
    let mode_fill = if mode_resp.is_pointer_button_down_on() {
        t.control_color.lerp_to_gamma(t.text_color, 0.10)
    } else if mode_resp.hovered() {
        t.control_color.lerp_to_gamma(t.text_color, 0.05)
    } else {
        t.control_color
    };
    let radius = t.control_radius(mode_rect.size());
    ui.painter().rect(
        mode_rect,
        radius,
        mode_fill,
        t.outline(&mode_resp, false),
        StrokeKind::Inside,
    );
    let mode_galley = ui
        .painter()
        .layout_no_wrap(mode_label.to_owned(), font.clone(), mode_color);
    paint_centered_text(
        ui.painter(),
        mode_rect.center(),
        Align::Center,
        mode_galley,
        mode_color,
    );
    mode_resp.on_hover_text(if *props.is_exclude {
        props.switch_to_include
    } else {
        props.switch_to_exclude
    });

    // 3. Single-line query field with embedded remove button
    let field_left = mode_rect.right() + COMPACT_GAP;
    let field_rect = Rect::from_min_max(
        pos2(field_left, row_rect.top()),
        pos2(row_rect.right().max(field_left + 40.), row_rect.bottom()),
    );
    let field_resp = ui.interact(field_rect, base_id.with("box"), Sense::hover());
    let input_focused = ui.memory(|m| m.has_focus(input_id));
    let field_fill = if input_focused {
        t.surface_color
    } else {
        t.control_color
    };
    ui.painter()
        .rect_filled(field_rect, t.control_radius(field_rect.size()), field_fill);
    if props.error.is_some() {
        invalid_outline(ui, t, field_rect);
    } else {
        field_outline(ui, t, field_rect, &field_resp, input_focused);
    }

    let del_size = 22.;
    let del_rect = Rect::from_center_size(
        pos2(field_rect.right() - 4. - del_size * 0.5, center_y),
        vec2(del_size, del_size),
    );
    let del_resp = ui
        .interact(del_rect, remove_id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    del_resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), props.remove_label)
    });
    if del_resp.hovered() {
        ui.painter()
            .rect_filled(del_rect, 5, t.text_color.gamma_multiply(0.08));
    }
    if del_resp.has_focus() {
        ui.painter().rect_stroke(
            del_rect,
            5,
            Stroke::new(1., t.accent_color),
            StrokeKind::Inside,
        );
    }
    Icon::Close.paint(
        ui.painter(),
        del_rect.center(),
        12.,
        if del_resp.hovered() {
            t.text_color
        } else {
            muted(t)
        },
    );
    if button_activated(&del_resp) {
        outcome.remove = true;
    }
    del_resp.on_hover_text(props.remove_label);

    let input_left = field_rect.left() + INLINE_GAP;
    let input_right = (del_rect.left() - 2.).max(input_left);
    let input_h = ui.fonts_mut(|f| f.row_height(&font)).min(row_h - 4.);
    let input_rect = Rect::from_min_max(
        pos2(input_left, center_y - input_h * 0.5),
        pos2(input_right, center_y + input_h * 0.5),
    );
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt((props.id, "field"))
            .max_rect(input_rect),
    );
    let text_color = t.text_color.gamma_multiply(dim);
    let (edit_resp, composing) = with_composition(&mut child, input_id, |ui, composition| {
        let resp = composition.edit(ui, input_id, props.query, |ui, text| {
            ui.add_sized(
                input_rect.size(),
                egui::TextEdit::singleline(text)
                    .id(input_id)
                    .font(font.clone())
                    .text_color(text_color)
                    .hint_text(field_label(t, props.placeholder))
                    .frame(egui::Frame::NONE)
                    .desired_width(input_rect.width().max(1.)),
            )
        });
        (resp, composition.preview().is_some())
    });
    if props.request_focus {
        edit_resp.request_focus();
    }
    reveal_on_focus(&edit_resp);
    if edit_resp.changed() {
        outcome.changed = true;
    }
    if edit_resp.lost_focus() && !composing && ui.input(|i| i.key_pressed(Key::Enter)) {
        outcome.submitted = true;
    }
    if let Some(err) = props.error {
        field_resp.on_hover_text(err);
        edit_resp.on_hover_text(err);
    }

    outcome
}

pub fn filter_choice_row<T: Copy + PartialEq>(
    ui: &mut Ui,
    t: &ThemeConfig,
    id: impl egui::AsIdSalt,
    width: f32,
    label: &str,
    options: &[(T, &str)],
    value: &mut T,
) -> bool {
    let mut changed = false;
    let font = body_font(t);
    let label_w = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), muted(t))
        .size()
        .x
        .ceil();
    let choice_w = (width - label_w - INLINE_GAP).max(80.);
    let row_h = field_height(ui, t);
    ui.allocate_ui_with_layout(
        vec2(width, row_h),
        egui::Layout::left_to_right(Align::Center),
        |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(label_w, row_h), Sense::hover());
            let galley = ui
                .painter()
                .layout_no_wrap(label.to_owned(), font, muted(t));
            paint_centered_text(
                ui.painter(),
                rect.left_center(),
                Align::Min,
                galley,
                muted(t),
            );
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                changed = choice(ui, t, id, choice_w.min(156.), options, value);
            });
        },
    );
    changed
}
