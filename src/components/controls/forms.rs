use crate::{
    controls,
    theme::{
        group_font, line, COMPACT_GAP, COMPACT_ROW_HEIGHT, INLINE_GAP, ROW_GAP, SECTION_GAP,
        SWITCH_WIDTH,
    },
    Icon, ThemeConfig,
};
use xilink_i18n::tr;

pub fn form_group(
    ui: &mut egui::Ui,
    theme: &ThemeConfig,
    icon: Icon,
    title: &str,
    hint: Option<&str>,
    contents: impl FnOnce(&mut egui::Ui, egui::Id),
) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = ROW_GAP;
        let size = egui::vec2(ui.available_width(), COMPACT_ROW_HEIGHT);
        let heading = ui.allocate_ui_with_layout(
            size,
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = INLINE_GAP;
                let response = form_heading(ui, theme, icon, title);
                if let Some(hint) = hint {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(controls::secondary(theme, hint)).truncate());
                    });
                }
                response.id
            },
        );
        contents(ui, heading.inner);
    });
}

pub fn form_heading(
    ui: &mut egui::Ui,
    theme: &ThemeConfig,
    icon: Icon,
    title: &str,
) -> egui::Response {
    let text = egui::RichText::new(title)
        .font(group_font(theme))
        .color(theme.text_color);
    controls::icon_label(
        ui,
        icon,
        17.,
        theme.icon_color,
        text,
        egui::TextWrapMode::Truncate,
    )
}

pub fn form_divider(ui: &mut egui::Ui, theme: &ThemeConfig) {
    ui.add_space(SECTION_GAP);
    divider(ui, theme);
    ui.add_space(SECTION_GAP);
}

pub fn divider(ui: &mut egui::Ui, theme: &ThemeConfig) -> egui::Rect {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.), egui::Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, line(theme));
    rect
}

#[derive(Default)]
pub struct NumberEdit {
    draft: Option<String>,
    warning_until: Option<f64>,
    maximum: Option<u32>,
}

impl NumberEdit {
    pub fn with_maximum(maximum: u32) -> Self {
        Self {
            maximum: Some(maximum),
            ..Self::default()
        }
    }

    fn parsed(&self) -> Option<std::num::NonZeroU32> {
        self.draft
            .as_deref()?
            .trim()
            .parse::<std::num::NonZeroU32>()
            .ok()
            .filter(|n| self.maximum.is_none_or(|max| n.get() <= max))
    }

    pub fn finish(&mut self) -> Option<std::num::NonZeroU32> {
        let value = self.parsed();
        self.draft = None;
        value
    }
}

pub fn positive_number_row(
    ui: &mut egui::Ui,
    theme: &ThemeConfig,
    id: &str,
    label: &str,
    unit: &str,
    value: u32,
    edit: &mut NumberEdit,
) -> Option<std::num::NonZeroU32> {
    let mut result = None;
    let width = controls::CONTROL_WIDTH.min(ui.available_width());
    let mut explain = false;
    form_row(ui, theme, label, None, width, |ui| {
        let draft = edit.draft.get_or_insert_with(|| value.to_string());
        // Validate the complete paste. A truncated prefix can be a different valid number.
        let response = controls::TextField::new(theme, id, draft)
            .suffix(unit)
            .show(ui);
        let focused = response.has_focus();
        let now = ui.input(|input| input.time);
        if edit.parsed().is_none() {
            controls::invalid_outline(ui, theme, response.rect);
            explain = true;
            // Accessibility edits can arrive without keyboard focus.
            if !focused {
                edit.warning_until = Some(now + f64::from(setting!(ui.number_warning_ms)) / 1000.);
            }
        } else if response.changed() {
            edit.warning_until = None;
        }
        if let Some(until) = edit.warning_until.filter(|until| *until > now) {
            explain = true;
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(until - now));
        }
        if !focused {
            result = edit.finish().filter(|number| number.get() != value);
        }
    });
    if explain {
        let message = match edit.maximum {
            Some(max) => tr!(settings.bounded_number, label = label, max = max),
            None => tr!(settings.positive_number, label = label),
        };
        controls::validation_message(ui, theme, &message);
    }
    result
}

pub fn form_row(
    ui: &mut egui::Ui,
    theme: &ThemeConfig,
    label: &str,
    detail: Option<&str>,
    control_width: f32,
    action: impl FnOnce(&mut egui::Ui),
) -> egui::Rect {
    let label_ui = |ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing.y = COMPACT_GAP;
        ui.add(egui::Label::new(label).wrap());
        if let Some(text) = detail {
            ui.add(egui::Label::new(controls::secondary(theme, text)).wrap());
        }
    };
    let width = ui.available_width();
    let min_label_width = if detail.is_some() {
        96.
    } else {
        ui.painter()
            .layout_no_wrap(
                label.to_owned(),
                controls::body_font(theme),
                theme.text_color,
            )
            .size()
            .x
    };
    let height = controls::field_height(ui, theme);
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        if control_width > SWITCH_WIDTH
            && width - control_width - ui.spacing().item_spacing.x < min_label_width
        {
            ui.scope(label_ui);
            ui.add_space(COMPACT_GAP);
            action(ui);
        } else {
            ui.allocate_ui_with_layout(
                egui::vec2(width, height),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    let label_width = width - control_width - ui.spacing().item_spacing.x;
                    let label_layout = if detail.is_some() {
                        egui::Layout::top_down(egui::Align::Min)
                    } else {
                        egui::Layout::left_to_right(egui::Align::Center)
                    };
                    ui.allocate_ui_with_layout(
                        egui::vec2(label_width, height),
                        label_layout,
                        |ui| {
                            ui.set_width(label_width);
                            label_ui(ui);
                        },
                    );
                    action(ui);
                },
            );
        }
    })
    .response
    .rect
}

pub fn switch_row(
    ui: &mut egui::Ui,
    theme: &ThemeConfig,
    label: &str,
    detail: Option<&str>,
    value: &mut bool,
) -> bool {
    let rect = form_row(ui, theme, label, detail, SWITCH_WIDTH, |ui| {
        ui.allocate_space(egui::vec2(SWITCH_WIDTH, controls::field_height(ui, theme)));
    });
    let response = controls::switch_in_rect(ui, theme, rect, label, value);
    controls::reveal_on_focus(&response);
    response.changed()
}

pub struct CompactForm<'a> {
    theme: &'a ThemeConfig,
    label_width: f32,
    row_height: f32,
    pub stacked: bool,
    pub field_width: f32,
}

impl<'a> CompactForm<'a> {
    pub fn new(ui: &mut egui::Ui, theme: &'a ThemeConfig, widest_label: &str) -> Self {
        let width = ui.available_width();
        let label_width = ui
            .painter()
            .layout_no_wrap(
                widest_label.to_owned(),
                controls::body_font(theme),
                controls::muted(theme),
            )
            .size()
            .x
            .ceil()
            .max(53.);
        let label_column = label_width + ui.spacing().item_spacing.x;
        let stacked = width < label_column + 103.;
        let field_width = if stacked { width } else { width - label_column };
        let row_height = crate::theme::compact_field_height(ui, theme);
        ui.spacing_mut().interact_size.y = row_height;
        ui.spacing_mut().item_spacing.y = INLINE_GAP;
        ui.spacing_mut().combo_width = 40.;
        ui.spacing_mut().text_edit_width = field_width;

        Self {
            theme,
            label_width,
            row_height,
            stacked,
            field_width,
        }
    }

    pub fn section(
        &self,
        ui: &mut egui::Ui,
        icon: Icon,
        title: &str,
        contents: impl FnOnce(&mut egui::Ui),
    ) {
        let padding = ROW_GAP - ui.spacing().item_spacing.y;
        ui.add_space(padding);
        divider(ui, self.theme);
        ui.add_space(padding);
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = COMPACT_ROW_HEIGHT;
            ui.horizontal(|ui| controls::heading(ui, self.theme, icon, title));
            contents(ui);
        });
    }

    pub fn row(&self, ui: &mut egui::Ui, title: &str, edit: impl FnOnce(&mut egui::Ui)) {
        if self.stacked {
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = COMPACT_GAP;
                ui.label(controls::field_label(self.theme, title));
                edit(ui);
            });
        } else {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(self.label_width, self.row_height),
                    egui::Sense::hover(),
                );
                controls::centered_label(
                    ui.painter(),
                    rect.left_center(),
                    egui::Align::Min,
                    title,
                    controls::body_font(self.theme),
                    controls::muted(self.theme),
                );
                edit(ui);
            });
        }
    }

    pub fn select<T: Copy + PartialEq>(
        &self,
        ui: &mut egui::Ui,
        id: &str,
        label: &str,
        value: &mut T,
        options: &[(T, &str)],
    ) {
        let selected = options
            .iter()
            .find(|(key, _)| key == value)
            .map_or("", |(_, name)| *name);
        self.row(ui, label, |ui| {
            controls::combo_box(ui, self.theme, id, self.field_width, selected, |ui| {
                for &(key, name) in options {
                    controls::dropdown_value(ui, value, key, name);
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_number_rejects_overflow_without_truncating_input() {
        let mut edit = NumberEdit::with_maximum(100);
        for text in ["101", "9999999999999999", "0", "-1", ""] {
            edit.draft = Some(text.into());
            assert_eq!(edit.finish(), None);
        }
        edit.draft = Some("100".to_owned());
        assert_eq!(edit.finish().unwrap().get(), 100);
    }

    #[test]
    fn only_the_finished_positive_integer_changes_the_setting() {
        let mut edit = NumberEdit::default();
        let mut saved = 64;
        for (text, expected) in [("1.5", 64), ("0", 64), ("12", 12), ("-1", 12), ("", 12)] {
            edit.draft = Some(text.into());
            if let Some(value) = edit.finish() {
                saved = value.get();
            }
            assert_eq!(saved, expected);
            assert!(edit.draft.is_none());
        }
    }
}
