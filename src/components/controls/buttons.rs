use super::{field_label, paint_centered_text, reveal_on_focus};
use crate::theme::{
    body_font, field_height, muted, COMPACT_GAP, COMPACT_ROW_HEIGHT, INLINE_GAP, ROW_GAP,
    SWITCH_HEIGHT, SWITCH_WIDTH,
};
use crate::{Icon, ThemeConfig};
use egui::{pos2, vec2, Align, Color32, Rect, Response, Sense, Stroke, StrokeKind, TextStyle, Ui};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonVariant {
    Primary,
    Secondary,
    Danger,
}

pub struct Button<'a> {
    theme: &'a ThemeConfig,
    label: &'a str,
    variant: ButtonVariant,
    icon: Option<Icon>,
    id: Option<egui::IdSalt>,
    enabled: bool,
    loading: bool,
    tooltip: Option<&'a str>,
}

impl<'a> Button<'a> {
    pub fn new(theme: &'a ThemeConfig, label: &'a str) -> Self {
        Self {
            theme,
            label,
            variant: ButtonVariant::Secondary,
            icon: None,
            id: None,
            enabled: true,
            loading: false,
            tooltip: None,
        }
    }

    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn id(mut self, id: impl egui::AsIdSalt) -> Self {
        self.id = Some(egui::IdSalt::new(id));
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    pub fn tooltip(mut self, hint: &'a str) -> Self {
        self.tooltip = Some(hint);
        self
    }

    fn width(&self, ui: &Ui) -> f32 {
        let text = ui.painter().layout_no_wrap(
            self.label.to_owned(),
            body_font(self.theme),
            self.theme.text_color,
        );
        text.size().x + self.icon_space() + 2. * ROW_GAP
    }

    pub fn show(self, ui: &mut Ui) -> ButtonResponse {
        let width = self.width(ui);
        self.show_width(ui, width)
    }

    pub fn show_width(self, ui: &mut Ui, width: f32) -> ButtonResponse {
        let size = vec2(width, field_height(ui, self.theme));
        self.render(ui, ButtonArea::Sized(size))
    }

    pub fn at(self, ui: &mut Ui, rect: Rect) -> ButtonResponse {
        self.render(ui, ButtonArea::Fixed(rect))
    }

    fn icon_space(&self) -> f32 {
        if self.icon.is_some() || self.loading {
            16. + COMPACT_GAP
        } else {
            0.
        }
    }

    fn render(self, ui: &mut Ui, area: ButtonArea) -> ButtonResponse {
        let response = area.interact(ui, self.id, self.enabled && !self.loading);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), self.label)
        });
        self.paint(ui, response.rect, &response);
        ButtonResponse::new(response, self.tooltip)
    }

    fn paint(&self, ui: &Ui, rect: Rect, response: &Response) {
        let t = self.theme;
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let radius = t.control_radius(rect.size());
        let solid = self.variant != ButtonVariant::Secondary && response.enabled();
        let (base, ink, stroke) = if self.loading {
            let color = if self.variant == ButtonVariant::Danger {
                t.danger_color
            } else {
                t.accent_color
            };
            (
                t.surface_color.lerp_to_gamma(color, 0.11),
                color,
                Stroke::NONE,
            )
        } else if !response.enabled() {
            (t.control_color, muted(t).gamma_multiply(0.70), Stroke::NONE)
        } else if solid {
            if self.variant == ButtonVariant::Danger {
                (t.danger_fill, Color32::WHITE, Stroke::NONE)
            } else {
                (t.primary_fill, t.surface_color, Stroke::NONE)
            }
        } else {
            (t.control_color, t.text_color, t.outline(response, false))
        };
        let fill = if response.is_pointer_button_down_on() {
            base.lerp_to_gamma(Color32::BLACK, 0.12)
        } else if response.hovered() {
            base.lerp_to_gamma(ink, 0.06)
        } else {
            base
        };
        painter.rect(rect, radius, fill, stroke, StrokeKind::Inside);
        if response.has_focus() && solid {
            painter.rect_stroke(
                rect.shrink(3.),
                radius.saturating_sub(2),
                Stroke::new(1., ink),
                StrokeKind::Inside,
            );
        }
        let extra = self.icon_space();
        let available = (rect.width() - extra - 8.).max(0.);
        let label = egui::WidgetText::from(egui::RichText::new(self.label).color(ink)).into_galley(
            ui,
            Some(egui::TextWrapMode::Truncate),
            available,
            body_font(t),
        );
        let icon_only = self.loading && label.elided;
        let center = rect.center();
        let icon_x = if icon_only {
            center.x
        } else {
            center.x - (label.size().x + extra) * 0.5 + 8.
        };
        let y = if icon_only {
            center.y
        } else {
            paint_centered_text(
                &painter,
                center + vec2(extra * 0.5, 0.),
                Align::Center,
                label,
                ink,
            )
        };
        let anchor = pos2(icon_x, y);
        if self.loading {
            let angle = ui.input(|i| i.time * std::f64::consts::TAU) as f32;
            painter.circle_stroke(anchor, 6., Stroke::new(1.75, ink.gamma_multiply(0.25)));
            let arc = (0..=16).map(|i| anchor + egui::Vec2::angled(angle + i as f32 * 0.2) * 6.);
            painter.add(egui::Shape::line(arc.collect(), Stroke::new(1.75, ink)));
            ui.request_repaint();
        } else if let Some(icon) = self.icon {
            icon.paint_for_label(&painter, anchor, 16., ink);
        }
    }
}

pub const TOOL_SIZE: f32 = 27.;
pub(crate) const TOOL_ICON_SIZE: f32 = 17.;

enum ButtonArea {
    Sized(egui::Vec2),
    Fixed(Rect),
}

impl ButtonArea {
    fn interact(self, ui: &mut Ui, salt: Option<egui::IdSalt>, enabled: bool) -> Response {
        let (auto_id, rect) = match self {
            Self::Sized(size) => super::allocate_control(ui, size),
            Self::Fixed(rect) => {
                let id = ui.next_auto_id();
                ui.skip_ahead_auto_ids(1);
                (id, rect)
            }
        };
        let id = salt.map_or(auto_id, |key| ui.make_persistent_id(key));
        ui.add_enabled(enabled, |ui: &mut Ui| ui.interact(rect, id, Sense::click()))
    }
}

pub struct ButtonResponse {
    pub response: Response,
}

impl ButtonResponse {
    fn new(response: Response, hint: Option<&str>) -> Self {
        reveal_on_focus(&response);
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        let response = if let Some(hint) = hint {
            response.on_hover_text(hint).on_disabled_hover_text(hint)
        } else {
            response
        };
        Self { response }
    }

    pub fn clicked(&self) -> bool {
        button_activated(&self.response)
    }
}

pub(crate) fn button_activated(response: &Response) -> bool {
    if !response.enabled() || !response.clicked() {
        return false;
    }
    response.clicked_by(egui::PointerButton::Primary)
        || response.ctx.input(|input| {
            input.has_accesskit_action_request(response.id, egui::accesskit::Action::Click)
                || input.events.iter().any(|event| {
                    matches!(
                        event,
                        egui::Event::Key {
                            key: egui::Key::Enter | egui::Key::Space,
                            pressed: true,
                            repeat: false,
                            modifiers,
                            ..
                        } if modifiers.is_none()
                    )
                })
        })
}

pub struct IconButton<'a> {
    theme: &'a ThemeConfig,
    glyph: Icon,
    hint: &'a str,
    selected: Option<bool>,
    id: Option<egui::IdSalt>,
    enabled: bool,
}

impl<'a> IconButton<'a> {
    pub fn new(theme: &'a ThemeConfig, glyph: Icon, hint: &'a str) -> Self {
        Self {
            theme,
            glyph,
            hint,
            selected: None,
            id: None,
            enabled: true,
        }
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = Some(selected);
        self
    }

    pub fn id(mut self, id: impl egui::AsIdSalt) -> Self {
        self.id = Some(egui::IdSalt::new(id));
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn show(self, ui: &mut Ui) -> ButtonResponse {
        self.render(ui, ButtonArea::Sized(egui::Vec2::splat(TOOL_SIZE)))
    }

    pub fn at(self, ui: &mut Ui, rect: Rect) -> ButtonResponse {
        self.render(ui, ButtonArea::Fixed(rect))
    }

    fn render(self, ui: &mut Ui, area: ButtonArea) -> ButtonResponse {
        let response = area.interact(ui, self.id, self.enabled);
        self.paint(ui, response.rect, &response);
        ButtonResponse::new(response, Some(self.hint))
    }

    fn paint(&self, ui: &Ui, r: Rect, response: &Response) {
        let t = self.theme;
        let hint = self.hint;
        let selected = self.selected;
        response.widget_info(|| match selected {
            Some(active) => {
                egui::WidgetInfo::selected(egui::Role::Button, response.enabled(), active, hint)
            }
            None => egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), hint),
        });
        let active = selected == Some(true);
        tool_background(ui.painter(), t, r, response, active);
        self.glyph.paint(
            ui.painter(),
            r.center(),
            TOOL_ICON_SIZE,
            if !response.enabled() {
                muted(t).gamma_multiply(0.55)
            } else if active || response.hovered() || response.has_focus() {
                t.icon_color
            } else {
                muted(t)
            },
        );
    }
}

pub(crate) fn tool_background(
    painter: &egui::Painter,
    t: &ThemeConfig,
    rect: Rect,
    response: &Response,
    active: bool,
) {
    let radius = t.control_radius(rect.size());
    if active || response.hovered() {
        let fill = if active {
            t.accent_color.gamma_multiply(0.11)
        } else {
            t.control_color
        };
        painter.rect_filled(rect, radius, fill);
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1., t.accent_color),
            StrokeKind::Inside,
        );
    }
}

pub fn switch(ui: &mut Ui, t: &ThemeConfig, width: f32, label: &str, value: &mut bool) -> Response {
    let galley = egui::WidgetText::from(field_label(t, label)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (width - SWITCH_WIDTH - INLINE_GAP).max(0.),
        TextStyle::Body,
    );
    let (r, response) = ui.allocate_exact_size(
        vec2(width, galley.size().y.max(COMPACT_ROW_HEIGHT)),
        Sense::click(),
    );
    let response = switch_response(ui, t, r, response, label, value);
    reveal_on_focus(&response);
    let elided = galley.elided;
    paint_centered_text(ui.painter(), r.left_center(), Align::Min, galley, muted(t));
    if elided {
        response.on_hover_text(label)
    } else {
        response
    }
}

pub(super) fn switch_in_rect(
    ui: &mut Ui,
    t: &ThemeConfig,
    rect: Rect,
    label: &str,
    value: &mut bool,
) -> Response {
    let response = ButtonArea::Fixed(rect).interact(ui, None, true);
    switch_response(ui, t, rect, response, label, value)
}

fn switch_response(
    ui: &Ui,
    t: &ThemeConfig,
    r: Rect,
    mut response: Response,
    label: &str,
    value: &mut bool,
) -> Response {
    if button_activated(&response) {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), *value, label)
    });
    let a = ui.ctx().animate_bool_with_time(response.id, *value, 0.14);
    let center = pos2(r.right() - SWITCH_WIDTH / 2., r.center().y);
    let track = Rect::from_center_size(center, vec2(SWITCH_WIDTH, SWITCH_HEIGHT));
    ui.painter()
        .rect_filled(track, 9, t.text_color.gamma_multiply(0.18));
    ui.painter()
        .rect_filled(track, 9, t.primary_fill.gamma_multiply(a));
    if response.has_focus() {
        ui.painter().rect_stroke(
            track.expand(2.),
            11,
            Stroke::new(1., t.accent_color),
            StrokeKind::Inside,
        );
    }
    let thumb = Color32::WHITE.lerp_to_gamma(t.surface_color, a);
    ui.painter()
        .circle_filled(center + vec2(12. * a - 6., 0.), 7., thumb);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}
