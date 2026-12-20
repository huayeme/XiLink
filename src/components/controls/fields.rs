use super::{field_label, icon_label, secondary};
use crate::theme::{body_font, COMPACT_GAP, FIELD_PADDING, SCROLL_MARGIN};
use crate::{Icon, ThemeConfig};
use egui::{vec2, Align, Align2, Rect, Response, ScrollArea, Stroke, StrokeKind, Ui};
use xilink_i18n::tr;

pub fn vertical_scroll_area() -> ScrollArea {
    scroll_area(ScrollArea::vertical())
}

pub fn scroll_area(area: ScrollArea) -> ScrollArea {
    area.scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
        .content_margin(SCROLL_MARGIN)
}

pub fn barless_scroll_area(area: ScrollArea) -> ScrollArea {
    scroll_area(area)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .animated(false)
}

pub fn reveal_on_focus(response: &Response) {
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
}

pub struct TextField<'a> {
    theme: &'a ThemeConfig,
    salt: egui::IdSalt,
    text: &'a mut String,
    hint: Option<egui::RichText>,
    suffix: Option<egui::RichText>,
    max_len: usize,
    compact_width: Option<f32>,
    enabled: bool,
    invalid: bool,
}

impl<'a> TextField<'a> {
    pub fn new(theme: &'a ThemeConfig, id: impl egui::AsIdSalt, text: &'a mut String) -> Self {
        Self {
            theme,
            salt: egui::IdSalt::new(id),
            text,
            hint: None,
            suffix: None,
            max_len: usize::MAX,
            compact_width: None,
            enabled: true,
            invalid: false,
        }
    }

    pub fn hint(mut self, hint: &str) -> Self {
        self.hint = Some(field_label(self.theme, hint));
        self
    }

    pub fn suffix(mut self, unit: &str) -> Self {
        self.suffix = Some(field_label(self.theme, unit));
        self
    }

    pub fn max_len(mut self, limit: usize) -> Self {
        self.max_len = limit;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    fn render(
        self,
        ui: &mut Ui,
        width: f32,
        arrow: Option<egui::IdSalt>,
    ) -> egui::WidgetAtomResponse {
        let id = ui.make_persistent_id(self.salt);
        let t = self.theme;
        // Single-line TextEdit replaces each CR and LF with a space. Keep one
        // space per Windows line break, only in the field receiving this paste.
        if self.enabled && ui.is_enabled() && ui.memory(|m| m.has_focus(id)) {
            ui.input_mut(|input| {
                for event in &mut input.events {
                    if let egui::Event::Paste(text) = event {
                        if text.contains("\r\n") {
                            *text = text.replace("\r\n", " ");
                        }
                    }
                }
            });
        }
        super::input::with_composition(ui, id, |ui, composition| {
            composition.edit(ui, id, self.text, |ui, buffer| {
                let height = ui.spacing().interact_size.y;
                let mut edit = egui::TextEdit::singleline(buffer)
                    .id(id)
                    .align(Align2::LEFT_CENTER)
                    .text_color(t.text_color)
                    .font(body_font(t))
                    .char_limit(self.max_len)
                    .interactive(self.enabled && ui.is_enabled())
                    .desired_width(width)
                    .min_size(vec2(0., height))
                    .frame(
                        egui::Frame::NONE
                            .fill(t.control_color)
                            .inner_margin(FIELD_PADDING)
                            .corner_radius(t.ui_rounding),
                    );
                if let Some(hint) = &self.hint {
                    edit = edit.hint_text(hint.clone());
                }
                if let Some(arrow) = arrow {
                    edit = edit.suffix(egui::Atom::custom(
                        arrow,
                        vec2(ui.spacing().icon_width, height - FIELD_PADDING.sum().y),
                    ));
                } else if let Some(unit) = &self.suffix {
                    edit = edit.suffix(unit.clone());
                }
                let mut elided = false;
                let mut layout = |ui: &Ui, text: &dyn egui::TextBuffer, _: f32| {
                    let visible =
                        compact_path(ui, t, text.as_str(), self.compact_width.unwrap_or(width));
                    elided = visible != text.as_str();
                    ui.painter()
                        .layout_no_wrap(visible, body_font(t), t.text_color)
                };
                if self.compact_width.is_some() {
                    edit = edit.layouter(&mut layout);
                }
                let mut output = edit.show(ui).response;
                if elided && !output.has_focus() {
                    output.response = output.response.on_hover_text(buffer.as_str());
                }
                output
            })
        })
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let t = self.theme;
        let invalid = self.invalid;
        ui.add_enabled(self.enabled, |ui: &mut Ui| {
            let response = self.render(ui, ui.available_width(), None).response;
            if invalid {
                invalid_outline(ui, t, response.rect);
            } else {
                field_outline(ui, t, response.rect, &response, false);
            }
            response
        })
    }

    pub(super) fn with_arrow(
        self,
        ui: &mut Ui,
        width: f32,
        arrow: egui::IdSalt,
    ) -> egui::WidgetAtomResponse {
        self.render(ui, width, Some(arrow))
    }
}

pub fn path_field(
    ui: &mut Ui,
    t: &ThemeConfig,
    id: &str,
    path: &mut String,
    hint: &str,
) -> Response {
    let width = (ui.available_width() - FIELD_PADDING.sum().x).max(0.);
    let field_id = ui.make_persistent_id(egui::IdSalt::new(id));
    let compact_hint = compact_path(ui, t, hint, width);
    let pressed = ui.input(|i| i.pointer.any_down())
        && ui.rect_contains_pointer(ui.available_rect_before_wrap());
    let mut field = TextField::new(t, id, path).hint(&compact_hint);
    if !ui.memory(|mem| mem.has_focus(field_id)) && !pressed {
        field.compact_width = Some(width);
    }
    let response = field.show(ui);
    // Windows UI Automation reads Value independently of the placeholder and
    // the elided galley. Keep an empty override in the portable configuration.
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_value(if path.is_empty() { hint } else { path.as_str() });
    });
    if response.has_focus() || pressed {
        return response;
    }
    if path.is_empty() && compact_hint != hint {
        response.on_hover_text(hint)
    } else {
        response
    }
}

fn compact_path(ui: &Ui, t: &ThemeConfig, path: &str, width: f32) -> String {
    let layout = |s: &str| {
        ui.painter()
            .layout_no_wrap(s.to_owned(), body_font(t), t.text_color)
    };
    let full = layout(path);
    if full.size().x <= width {
        return path.to_owned();
    }
    let Some(row) = full.rows.first() else {
        return String::new();
    };
    let glyphs = &row.glyphs;
    let prefix_limit = glyphs.partition_point(|g| g.logical_rect().right() <= width / 3.);
    let head = glyphs[..prefix_limit]
        .iter()
        .rposition(|g| matches!(g.chr, '/' | '\\'))
        .map_or(prefix_limit, |idx| idx + 1);
    let used = glyphs.get(head).map_or(0., |g| g.pos.x) + layout(tr!(common.ellipsis)).size().x;
    let tail_start = glyphs.partition_point(|g| g.pos.x < row.size.x - (width - used));
    let tail = glyphs[tail_start..]
        .iter()
        .position(|g| matches!(g.chr, '/' | '\\'))
        .map(|idx| tail_start + idx)
        .filter(|&idx| idx + 1 < glyphs.len())
        .unwrap_or(tail_start);
    glyphs[..head]
        .iter()
        .map(|g| g.chr)
        .chain(tr!(common.ellipsis).chars())
        .chain(glyphs[tail..].iter().map(|g| g.chr))
        .collect()
}

pub(super) fn field_outline(ui: &Ui, t: &ThemeConfig, rect: Rect, response: &Response, open: bool) {
    ui.painter().rect_stroke(
        rect,
        t.control_radius(rect.size()),
        t.outline(response, open),
        StrokeKind::Inside,
    );
}

pub fn validation_hint(ui: &mut Ui, t: &ThemeConfig, rect: Rect, error: &str) {
    const ICON_SIZE: f32 = 13.;
    if rect.width() < ICON_SIZE || !rect.is_positive() {
        return;
    }
    let mut hint = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("validation-hint")
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    hint.shrink_clip_rect(rect);
    hint.spacing_mut().item_spacing.x = COMPACT_GAP;
    icon_label(
        &mut hint,
        Icon::Warning,
        ICON_SIZE,
        t.danger_color,
        secondary(t, error).color(t.danger_color),
        egui::TextWrapMode::Truncate,
    );
}

pub fn validation_message(ui: &mut Ui, t: &ThemeConfig, error: &str) {
    icon_label(
        ui,
        Icon::Warning,
        13.,
        t.danger_color,
        secondary(t, error).color(t.danger_color),
        egui::TextWrapMode::Wrap,
    );
}

pub fn invalid_outline(ui: &Ui, t: &ThemeConfig, rect: Rect) {
    ui.painter().rect_stroke(
        rect,
        t.control_radius(rect.size()),
        Stroke::new(1., t.danger_color),
        StrokeKind::Inside,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn singleline_previews_stay_out_of_the_value_and_restore_selection() {
        use egui::{Event, ImeEvent};
        let ctx = egui::Context::default();
        let theme = ThemeConfig::default();
        let mut text = "64".to_owned();
        let mut frame = |events| {
            let mut id = None;
            ctx.run_ui(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ui| {
                    id = Some(TextField::new(&theme, "size", &mut text).show(ui).id);
                },
            )
            .textures_delta
            .clear();
            (id.unwrap(), text.clone())
        };
        let id = frame(vec![]).0;
        ctx.memory_mut(|m| m.request_focus(id));
        let mut state = egui::TextEdit::load_state(&ctx, id).unwrap();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::select_all_str("64")));
        state.store(&ctx, id);
        let preedit = |text: &str| {
            Event::Ime(ImeEvent::Preedit {
                text: text.into(),
                active_range_chars: None,
            })
        };
        assert_eq!(frame(vec![preedit("1")]).1, "64");
        assert_eq!(frame(vec![preedit("12")]).1, "64");
        assert_eq!(frame(vec![preedit("")]).1, "64");
        assert_eq!(frame(vec![preedit("3")]).1, "64");
        assert_eq!(frame(vec![Event::Paste("99".into())]).1, "99");
        assert_eq!(
            frame(vec![preedit("4"), Event::Ime(ImeEvent::Commit("5".into()))]).1,
            "995"
        );
        assert_eq!(frame(vec![Event::Paste("\r\n6\n7".into())]).1, "995 6 7");
    }

    #[test]
    fn accessible_path_value_uses_the_full_effective_directory_without_overwriting_defaults() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let theme = ThemeConfig::default();
        let default = r"C:\xilink\data";
        for path in ["", r"D:\very long custom directory\logs", ""] {
            let mut text = path.to_owned();
            let mut output = ctx.run_ui(Default::default(), |ui| {
                theme.apply(ui);
                ui.set_width(90.);
                path_field(ui, &theme, "path", &mut text, default);
            });
            output.textures_delta.clear();
            let tree = output.platform_output.accesskit_update.unwrap();
            let node = tree
                .nodes
                .iter()
                .map(|(_, n)| n)
                .find(|n| n.role() == egui::accesskit::Role::TextInput)
                .unwrap();
            assert_eq!(
                node.value(),
                Some(if path.is_empty() { default } else { path })
            );
            assert_eq!(text, path);
        }
    }

    #[test]
    fn path_tooltip_only_for_truncated_unfocused_paths() {
        let short = r"C:\logs";
        let long = r"C:\devices\serial\measurements\daily\archive\logs";
        for (path, default, focused, expected) in [
            (short, long, false, false),
            (long, short, false, true),
            (long, short, true, false),
            ("", short, false, false),
            ("", long, false, true),
        ] {
            let ctx = egui::Context::default();
            let theme = ThemeConfig::default();
            let mut text = path.to_owned();
            for frame in 0..10 {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(180., 80.))),
                    time: Some(frame as f64 * 0.2),
                    events: match frame {
                        0 => vec![egui::Event::PointerMoved(egui::pos2(5., 50.))],
                        1 => vec![egui::Event::PointerMoved(egui::pos2(45., 15.))],
                        _ => vec![],
                    },
                    ..Default::default()
                };
                ctx.run_ui(input, |ui| {
                    theme.apply(ui);
                    let field = path_field(ui, &theme, "path", &mut text, default);
                    if focused {
                        field.request_focus();
                    }
                    if frame == 9 {
                        assert!(field.hovered());
                        assert_eq!(
                            field.is_tooltip_open(),
                            expected,
                            "{path}, {default}, {focused}"
                        );
                    }
                })
                .textures_delta
                .clear();
            }
        }
    }
}
