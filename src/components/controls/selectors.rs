use super::{button_activated, centered_label, field_outline, paint_centered_text, TextField};
use crate::theme::{
    body_font, field_height, line, muted, COMPACT_GAP, FIELD_PADDING, JOINED_INSET,
};
use crate::{Icon, ThemeConfig};
use egui::AtomExt as _;
use egui::{
    vec2, Align, Align2, Color32, Rect, Response, ScrollArea, Sense, Stroke, StrokeKind, TextStyle,
    Ui,
};

fn dropdown_menu<R>(
    response: &Response,
    t: &ThemeConfig,
    anchor: Rect,
    popup_id: egui::Id,
    options: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let surface = t.surface_color.to_opaque();
    let selected_fill = surface.lerp_to_gamma(t.accent_color, 0.12);
    let hover_fill = t.control_color;
    let border = crate::theme::field_line(t);
    let shadow = egui::epaint::Shadow {
        offset: [0, 3],
        blur: 10,
        spread: 0,
        color: t.shadow_color.gamma_multiply(0.8),
    };
    let inner = egui::Popup::menu(response)
        .gap(COMPACT_GAP)
        .style(move |style: &mut egui::Style| {
            let visuals = &mut style.visuals;
            visuals.window_fill = surface;
            visuals.window_stroke = border;
            visuals.popup_shadow = shadow;
            visuals.selection.bg_fill = selected_fill;
            visuals.widgets.inactive.bg_fill = surface;
            visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            for widget in [
                &mut visuals.widgets.hovered,
                &mut visuals.widgets.active,
                &mut visuals.widgets.open,
            ] {
                widget.bg_fill = hover_fill;
                widget.weak_bg_fill = hover_fill;
            }
            visuals.widgets.inactive.bg_stroke = Stroke::NONE;
            visuals.widgets.hovered.bg_stroke = Stroke::NONE;
        })
        .anchor(anchor)
        .id(popup_id)
        .width(anchor.width().max(88.))
        .show(|ui| {
            ui.set_min_width(ui.available_width());
            ScrollArea::vertical()
                .max_height(ui.spacing().combo_height)
                .show(ui, |ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                    options(ui)
                })
                .inner
        })
        .map(|popup| popup.inner);
    if inner.is_some() {
        response.ctx.accesskit_node_builder(popup_id, |node| {
            node.set_role(egui::accesskit::Role::ListBox)
        });
    }
    inner
}

pub fn combo_box<R>(
    ui: &mut Ui,
    t: &ThemeConfig,
    id: impl egui::AsIdSalt,
    width: f32,
    selected: &str,
    options: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    let trigger_id = ui.make_persistent_id(egui::IdSalt::new(id));
    let popup_id = trigger_id.with("popup");
    let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
    let (_, rect) = super::allocate_control(ui, vec2(width, ui.spacing().interact_size.y));
    let response = ui
        .interact(rect, trigger_id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter()
        .rect_filled(rect, t.control_radius(rect.size()), t.control_color);
    field_outline(ui, t, rect, &response, open);
    let inner = rect - FIELD_PADDING;
    let arrow_width = ui.spacing().icon_width;
    let arrow = Rect::from_center_size(
        inner.right_center() - vec2(arrow_width * 0.5, 0.),
        vec2(arrow_width, inner.height()),
    );
    let text = egui::WidgetText::from(selected).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (inner.width() - arrow_width - COMPACT_GAP).max(0.),
        TextStyle::Body,
    );
    let response = if text.elided {
        response.on_hover_text(selected)
    } else {
        response
    };
    paint_centered_text(
        ui.painter(),
        inner.left_center(),
        Align::Min,
        text,
        t.text_color,
    );
    chevron(ui, arrow, t, open);
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::new(egui::Role::ComboBox);
        info.enabled = ui.is_enabled();
        info.current_text_value = Some(selected.to_owned());
        info
    });
    super::reveal_on_focus(&response);
    let inner = dropdown_menu(&response, t, rect, popup_id, options);
    egui::InnerResponse::new(inner, response)
}

fn dropdown_option<'a>(ui: &mut Ui, selected: bool, text: impl egui::IntoAtoms<'a>) -> Response {
    let mark = egui::Atom::paint(egui::Vec2::splat(14.), move |ui, args| {
        if selected {
            let center = args.rect.center();
            let stroke = Stroke::new(1.5, ui.visuals().text_color());
            ui.painter().add(egui::Shape::line(
                vec![
                    center + vec2(-4., 0.),
                    center + vec2(-1., 3.),
                    center + vec2(4., -3.),
                ],
                stroke,
            ));
        }
    })
    .atom_grow(true)
    .atom_align(Align2::RIGHT_CENTER);
    ui.add(egui::Button::new((text.into_atoms(), mark)).selected(selected))
}

pub fn dropdown_value<'a, T: PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    value: T,
    text: impl egui::IntoAtoms<'a>,
) -> Response {
    let mut response = dropdown_option(ui, *current == value, text);
    if button_activated(&response) {
        if *current != value {
            *current = value;
            response.mark_changed();
        }
        // Keyboard and accessibility actions do not generate a pointer click.
        ui.close();
    }
    response
}

fn chevron(ui: &Ui, r: Rect, t: &ThemeConfig, open: bool) {
    let icon = if open {
        Icon::ChevronUp
    } else {
        Icon::ChevronDown
    };
    icon.paint(
        ui.painter(),
        r.center(),
        22.,
        if open { t.accent_color } else { muted(t) },
    );
}

pub fn editable_combo(
    ui: &mut Ui,
    t: &ThemeConfig,
    id: &str,
    text: &mut String,
    width: f32,
    choices: &[&str],
    hint: &str,
) -> Response {
    let arrow = egui::IdSalt::new((id, "arrow"));
    let mut field = TextField::new(t, id, text).with_arrow(ui, width, arrow);
    super::reveal_on_focus(&field.response);
    if let Some(rect) = field.rect(arrow) {
        let button = ui.interact(rect, field.id.with("choices"), egui::Sense::click());
        super::reveal_on_focus(&button);
        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), hint));
        let popup_id = button.id.with("popup");
        let open = egui::Popup::is_id_open(ui.ctx(), popup_id);
        chevron(ui, rect, t, open);
        field_outline(
            ui,
            t,
            field.response.rect,
            &field.response,
            open || button.has_focus(),
        );
        dropdown_menu(&button, t, field.response.rect, popup_id, |ui| {
            for &option in choices {
                let selected = text.trim() == option;
                let item = dropdown_option(ui, selected, option);
                if selected && button.clicked() {
                    item.scroll_to_me(None);
                }
                if button_activated(&item) {
                    if text != option {
                        *text = option.to_owned();
                        field.response.mark_changed();
                    }
                    ui.close();
                }
            }
        });
        button.on_hover_cursor(egui::CursorIcon::PointingHand);
    }
    field.response
}

pub fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    t: &ThemeConfig,
    id: impl egui::AsIdSalt,
    width: f32,
    options: &[(T, &str)],
    value: &mut T,
) -> bool {
    if options.is_empty() {
        return false;
    }
    let old = *value;
    let width = width.min(ui.available_width()).max(0.);
    let font = body_font(t);
    let count = options.len() as f32;
    let item_width = width / count;
    let compact = options.iter().any(|(_, label)| {
        ui.painter()
            .layout_no_wrap((*label).to_owned(), font.clone(), t.text_color)
            .size()
            .x
            + 2. * COMPACT_GAP
            > item_width
    });
    if compact {
        let label = options
            .iter()
            .find(|(v, _)| *v == old)
            .map_or("", |(_, text)| *text);
        combo_box(ui, t, id, width, label, |ui| {
            for &(key, name) in options {
                dropdown_value(ui, value, key, name);
            }
        });
        return old != *value;
    }
    let group = ui.make_persistent_id(id);
    let (rect, _) = ui.allocate_exact_size(vec2(width, field_height(ui, t)), Sense::hover());
    let radius = t.control_radius(rect.size());
    ui.painter().rect_filled(rect, radius, t.control_color);
    let inner = rect.shrink(JOINED_INSET);
    let step = inner.width() / count;
    for (index, &(key, label)) in options.iter().enumerate() {
        let item = Rect::from_min_size(
            inner.min + vec2(step * index as f32, 0.),
            vec2(step, inner.height()),
        );
        let response = ui
            .interact(item, group.with(index), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let active = old == key;
        response.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), active, label)
        });
        let fill = if active {
            t.surface_color
        } else if response.hovered() {
            t.surface_color.gamma_multiply(0.6)
        } else {
            Color32::TRANSPARENT
        };
        let stroke = if response.has_focus() {
            Stroke::new(1., t.accent_color)
        } else if active {
            line(t)
        } else {
            Stroke::NONE
        };
        ui.painter().rect(
            item,
            radius.saturating_sub(JOINED_INSET as u8),
            fill,
            stroke,
            StrokeKind::Inside,
        );
        let color = if active || response.has_focus() {
            t.accent_color
        } else if response.hovered() {
            t.text_color
        } else {
            muted(t)
        };
        centered_label(
            ui.painter(),
            item.center(),
            Align::Center,
            label,
            font.clone(),
            color,
        );
        if button_activated(&response) {
            *value = key;
        }
    }
    old != *value
}
