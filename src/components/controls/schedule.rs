use super::input::with_composition;
use super::{
    button_activated, centered_label, field_outline, invalid_outline, reveal_on_focus, IconButton,
    TOOL_SIZE,
};
use crate::theme::{
    body_font, compact_field_height, field_height, field_line, line, muted, secondary_font,
    COMPACT_GAP, FIELD_PADDING, INLINE_GAP,
};
use crate::{Appearance, Icon, ThemeConfig};
use egui::{pos2, vec2, Align, Color32, Id, Key, Rect, Sense, Stroke, StrokeKind, Ui};

pub struct ScheduleItemProps<'a> {
    pub theme: &'a ThemeConfig,
    pub id: egui::IdSalt,
    pub width: f32,
    pub locked: bool,
    pub enabled: &'a mut bool,
    pub is_hex: &'a mut bool,
    pub interval: &'a mut String,
    pub repeat: &'a mut String,
    pub repeat_label: &'a str,
    pub repeat_placeholder: &'a str,
    pub repeat_unit: &'a str,
    pub repeat_error: Option<&'a str>,
    pub payload: &'a mut String,
    pub utf8_label: &'a str,
    pub hex_label: &'a str,
    pub switch_to_hex: &'a str,
    pub switch_to_utf8: &'a str,
    pub toggle_label: &'a str,
    pub interval_unit: &'a str,
    pub interval_hint: &'a str,
    pub payload_placeholder: &'a str,
    pub remove_label: &'a str,
    pub send_once_label: &'a str,
    pub send_once_disabled_hint: Option<&'a str>,
    pub progress_counts: Option<(u64, u64)>,
    pub progress_text: Option<&'a str>,
    pub interval_error: Option<&'a str>,
    pub payload_error: Option<&'a str>,
    pub request_focus: bool,
}

#[derive(Default)]
pub struct ScheduleItemOutcome {
    pub changed: bool,
    pub submitted: bool,
    pub remove: bool,
    pub send_once: bool,
}

pub fn schedule_item_card(ui: &mut Ui, props: ScheduleItemProps<'_>) -> ScheduleItemOutcome {
    let t = props.theme;
    let mut outcome = ScheduleItemOutcome::default();
    let id = ui.make_persistent_id(props.id);
    let row_h = field_height(ui, t);
    let options_h = compact_field_height(ui, t);
    let height = row_h + INLINE_GAP + options_h;
    let (rect, _) = ui.allocate_exact_size(vec2(props.width, height), Sense::hover());
    let top = Rect::from_min_size(rect.min, vec2(rect.width(), row_h));
    let options = Rect::from_min_max(pos2(rect.left(), top.bottom() + INLINE_GAP), rect.max);
    let fmt = if *props.is_hex {
        props.hex_label
    } else {
        props.utf8_label
    };
    if props.locked {
        running_item(ui, &props, top, options, fmt);
        return outcome;
    }
    let check_rect = Rect::from_center_size(pos2(top.left() + 8., top.center().y), vec2(16., 16.));
    let editable = ui.is_enabled();
    let check_resp = ui.interact(
        check_rect,
        id.with("enabled"),
        if editable {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let check_resp = if editable {
        check_resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        check_resp
    };
    check_resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::CheckBox,
            editable,
            *props.enabled,
            props.toggle_label,
        )
    });
    if editable && button_activated(&check_resp) {
        *props.enabled = !*props.enabled;
        outcome.changed = true;
    }
    reveal_on_focus(&check_resp);
    let (cb_fill, cb_stroke) = if *props.enabled {
        (
            t.primary_fill
                .gamma_multiply(if editable { 1.0 } else { 0.65 }),
            Stroke::NONE,
        )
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

    let action = |x| Rect::from_center_size(pos2(x, top.center().y), vec2(TOOL_SIZE, TOOL_SIZE));
    let remove = action(top.right() - TOOL_SIZE / 2.);
    let send = action(remove.left() - INLINE_GAP - TOOL_SIZE / 2.);
    let payload = Rect::from_min_max(
        pos2(check_rect.right() + INLINE_GAP, top.top()),
        pos2(send.left() - INLINE_GAP, top.bottom()),
    );
    let color = if *props.enabled {
        t.text_color
    } else {
        muted(t)
    };
    let (response, composing) = input(
        ui,
        t,
        id.with("payload"),
        payload,
        Input {
            text: props.payload,
            hint: props.payload_placeholder,
            error: props.payload_error,
            unit: None,
            color,
        },
    );
    if editable && props.request_focus {
        response.request_focus();
    }
    outcome.submitted =
        editable && response.lost_focus() && !composing && ui.input(|i| i.key_pressed(Key::Enter));
    outcome.changed |= response.changed();
    let send_hint = props
        .send_once_disabled_hint
        .unwrap_or(props.send_once_label);
    outcome.send_once = IconButton::new(t, Icon::Send, send_hint)
        .id((props.id, "send-once"))
        .enabled(props.send_once_disabled_hint.is_none())
        .at(ui, send)
        .clicked();
    outcome.remove = IconButton::new(t, Icon::Close, props.remove_label)
        .id((props.id, "remove"))
        .at(ui, remove)
        .clicked();

    // One control strip keeps related values on the same baseline.
    let [format, interval, repeat] = option_rects(options);
    ui.painter()
        .rect_filled(options, t.control_radius(options.size()), t.control_color);
    for x in [format.right(), interval.right()] {
        ui.painter()
            .vline(x, options.shrink(COMPACT_GAP).y_range(), line(t));
    }
    let action = if *props.is_hex {
        props.switch_to_utf8
    } else {
        props.switch_to_hex
    };
    let toggle = ui
        .interact(format, id.with("format"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    toggle.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, editable, action));
    if button_activated(&toggle) {
        *props.is_hex = !*props.is_hex;
        outcome.changed = true;
    }
    reveal_on_focus(&toggle);
    if toggle.hovered() || toggle.has_focus() {
        field_outline(ui, t, format, &toggle, toggle.has_focus());
    }
    let format_color = if *props.enabled {
        t.icon_color
    } else {
        muted(t)
    };
    centered_label(
        ui.painter(),
        format.center(),
        Align::Center,
        fmt,
        secondary_font(t),
        format_color,
    );
    toggle.on_hover_text(action);

    for (field, rect, text, hint, placeholder, unit, error) in [
        (
            "interval",
            interval,
            props.interval,
            props.interval_hint,
            "",
            props.interval_unit,
            props.interval_error,
        ),
        (
            "repeat",
            repeat,
            props.repeat,
            props.repeat_label,
            props.repeat_placeholder,
            props.repeat_unit,
            props.repeat_error,
        ),
    ] {
        let (response, _) = input(
            ui,
            t,
            id.with(field),
            rect,
            Input {
                text,
                hint: placeholder,
                error,
                unit: Some(unit),
                color,
            },
        );
        outcome.changed |= response.changed();
        if error.is_none() {
            response.on_hover_text(hint);
        }
    }
    outcome
}

fn option_rects(rect: Rect) -> [Rect; 3] {
    let format_width = (rect.width() * 0.26).clamp(52., 72.);
    let first = rect.left() + format_width;
    let second = first + (rect.width() - format_width) * 0.55;
    let part = |left, right| Rect::from_min_max(pos2(left, rect.top()), pos2(right, rect.bottom()));
    [
        part(rect.left(), first),
        part(first, second),
        part(second, rect.right()),
    ]
}

struct Input<'a> {
    text: &'a mut String,
    hint: &'a str,
    unit: Option<&'a str>,
    error: Option<&'a str>,
    color: Color32,
}

fn input(
    ui: &mut Ui,
    t: &ThemeConfig,
    id: Id,
    rect: Rect,
    input: Input<'_>,
) -> (egui::Response, bool) {
    let numeric = input.unit.is_some();
    let font = if numeric {
        secondary_font(t)
    } else {
        body_font(t)
    };
    let focused = ui.memory(|m| m.has_focus(id));
    let hovered = ui.rect_contains_pointer(rect);
    let show_box = !numeric || focused || hovered;
    if show_box {
        ui.painter().rect_filled(
            rect,
            t.control_radius(rect.size()),
            if focused {
                t.surface_color
            } else {
                t.control_color
            },
        );
    }
    let mut inner = rect.shrink2(vec2(if numeric { COMPACT_GAP } else { 0. }, 0.));
    if let Some(unit) = input
        .unit
        .filter(|_| !input.text.is_empty() || input.hint.is_empty())
    {
        let galley = ui
            .painter()
            .layout_no_wrap(unit.into(), font.clone(), muted(t));
        let width = galley.size().x;
        super::paint_centered_text(
            ui.painter(),
            inner.right_center(),
            Align::Max,
            galley,
            muted(t),
        );
        inner.max.x = (inner.right() - width - COMPACT_GAP).max(inner.left() + 1.);
    }
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(inner));
    child.shrink_clip_rect(inner.expand(1.));
    let mut elided = false;
    let (mut response, composing) = with_composition(&mut child, id, |ui, composition| {
        let response = composition.edit(ui, id, input.text, |ui, text| {
            // Truncate only the preview. Editing and sending always use the full value.
            let preview = !focused && !text.is_empty();
            let mut layout = |ui: &Ui, text: &dyn egui::TextBuffer, width: f32| {
                let mut job = egui::text::LayoutJob::simple_singleline(
                    text.as_str().into(),
                    font.clone(),
                    input.color,
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(width);
                let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
                elided = galley.elided;
                galley
            };
            let mut edit = egui::TextEdit::singleline(text)
                .id(id)
                .font(font.clone())
                .text_color(input.color)
                .hint_text(
                    egui::RichText::new(input.hint)
                        .font(font.clone())
                        .color(muted(t)),
                )
                .align(if numeric {
                    egui::Align2::CENTER_CENTER
                } else {
                    egui::Align2::LEFT_CENTER
                })
                .frame(if numeric {
                    egui::Frame::NONE
                } else {
                    egui::Frame::NONE.inner_margin(FIELD_PADDING)
                })
                .desired_width(inner.width());
            if preview {
                edit = edit.layouter(&mut layout);
            }
            ui.add_sized(inner.size(), edit)
        });
        (response, composition.preview().is_some())
    });
    if let Some(error) = input.error {
        invalid_outline(ui, t, rect);
        response = response.on_hover_text(error);
    } else if show_box {
        field_outline(ui, t, rect, &response, focused);
    }
    if elided && input.error.is_none() && !response.has_focus() {
        response = response.on_hover_ui(|ui| {
            ui.label(input.text.as_str());
        });
    }
    reveal_on_focus(&response);
    (response, composing)
}

fn running_item(
    ui: &mut Ui,
    props: &ScheduleItemProps<'_>,
    top: Rect,
    options: Rect,
    format: &str,
) {
    let t = props.theme;
    let active = props.progress_text.is_some();
    let status = if !active {
        muted(t)
    } else if props
        .progress_counts
        .is_some_and(|(sent, limit)| sent >= limit)
    {
        t.positive_color
    } else {
        t.icon_color
    };
    let dot = pos2(top.left() + 8., top.center().y);
    ui.painter()
        .circle_filled(dot, 7., status.gamma_multiply(0.12));
    ui.painter().circle_filled(dot, 3.5, status);
    let mut title_rect = top;
    title_rect.min.x += 24.;
    if let Some(progress) = props.progress_text {
        let mut value = title_rect;
        value.min.x = value.right() - (top.width() * 0.4).min(108.);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt((props.id, "status"))
                .max_rect(value)
                .layout(egui::Layout::right_to_left(Align::Center)),
        );
        let label =
            child.add(egui::Label::new(super::secondary(t, progress).color(status)).truncate());
        title_rect.max.x = label.rect.left() - INLINE_GAP;
        label.on_hover_text(progress);
    }
    let mut title = ui.new_child(
        egui::UiBuilder::new()
            .id_salt((props.id, "title"))
            .max_rect(title_rect)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    title
        .add(
            egui::Label::new(
                egui::RichText::new(props.payload.as_str())
                    .font(body_font(t))
                    .color(if active { t.text_color } else { muted(t) }),
            )
            .truncate(),
        )
        .on_hover_ui(|ui| {
            ui.label(props.payload.as_str());
        });
    let cy = options.center().y;
    let x = title_rect.left();
    let detail = format!(
        "{}  ·  {} {}",
        format,
        props.interval.trim(),
        props.interval_unit
    );
    let galley = ui
        .painter()
        .layout_no_wrap(detail, secondary_font(t), muted(t));
    let bar_start = (x + galley.size().x + 2. * INLINE_GAP).max(options.center().x + INLINE_GAP);
    let painter = ui
        .painter()
        .with_clip_rect(options.intersect(ui.clip_rect()));
    super::paint_centered_text(&painter, pos2(x, cy), Align::Min, galley, muted(t));
    if let Some((sent, limit)) = props.progress_counts {
        let progress = sent as f32 / limit as f32;
        let track = Rect::from_min_max(pos2(bar_start, cy - 2.), pos2(options.right(), cy + 2.));
        if track.is_positive() {
            ui.painter().rect_filled(track, 2, field_line(t).color);
            ui.painter().rect_filled(
                Rect::from_min_size(track.min, vec2(track.width() * progress, track.height())),
                2,
                status,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_command_keeps_its_input_box_when_unfocused() {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let theme = ThemeConfig::for_appearance(appearance);
            let ctx = egui::Context::default();
            let mut command = String::from("AT+PING");
            let mut field = Rect::NOTHING;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                theme.apply(ui);
                field = Rect::from_min_size(pos2(12., 12.), vec2(154., field_height(ui, &theme)));
                let (response, _) = input(
                    ui,
                    &theme,
                    Id::unique("command"),
                    field,
                    Input {
                        text: &mut command,
                        hint: "",
                        unit: None,
                        error: None,
                        color: theme.text_color,
                    },
                );
                assert!(!response.has_focus() && !response.hovered());
                assert_eq!(response.rect, field);
            });
            output.textures_delta.clear();
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Text(text) if text.galley.text() == command
                    && text.pos.x >= field.left() + INLINE_GAP - 0.5)));
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Rect(r) if r.rect == field && r.fill == theme.control_color)));
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                egui::Shape::Rect(r) if r.rect == field && r.stroke == field_line(&theme))));
        }
    }
}
