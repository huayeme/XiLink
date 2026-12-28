use super::{effects::FrameStyle, BTN_RADIUS_RATIO};
use crate::Icon;
use crate::{
    controls,
    theme::{window_title_font, INLINE_GAP, PANEL_GAP},
    ThemeConfig,
};
use egui::{Pos2, Rect, Vec2};
use xilink_i18n::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum WindowButton {
    Close,
    Maximize,
    Minimize,
}

impl WindowButton {
    fn icon(self, is_maximized: bool) -> Icon {
        match self {
            Self::Close => Icon::Close,
            Self::Maximize if is_maximized => Icon::RestoreWindow,
            Self::Maximize => Icon::Maximize,
            Self::Minimize => Icon::Minimize,
        }
    }

    fn show(
        self,
        ui: &egui::Ui,
        theme: &ThemeConfig,
        frame: &FrameStyle,
        btn_center: Pos2,
        hit_size: f32,
    ) -> bool {
        let ctx = ui.ctx();
        let painter = ui.painter();
        let fade_color = |color: egui::Color32| color.gamma_multiply(frame.opacity);
        let base_btn_radius = theme.title_bar_height as f32 * BTN_RADIUS_RATIO;
        let is_maximized = frame.maximized;
        let (bg_col, icon_col) = match self {
            Self::Minimize => (theme.warning_color, theme.btn_min_icon),
            Self::Maximize => (theme.success_color, theme.btn_max_icon),
            Self::Close => (theme.close_color, theme.btn_close_icon),
        };
        let btn_rect = caption_button_rect(btn_center, hit_size, painter.pixels_per_point());
        let btn_center = btn_rect.center();
        let label = match self {
            WindowButton::Close => tr!(window.close),
            WindowButton::Minimize => tr!(window.minimize),
            WindowButton::Maximize if is_maximized => tr!(window.restore),
            WindowButton::Maximize => tr!(window.maximize),
        };
        let response = ui
            .interact(btn_rect, ui.scope_id().with(self), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(label);
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
        let hovered = response.hovered();

        let hover_scale =
            ctx.animate_bool_with_time(ui.scope_id().with(("btn_anim", self)), hovered, 0.2);
        let current_btn_radius = base_btn_radius * (1.0 + BTN_HOVER_SCALE * hover_scale);

        let focus_radius = theme.control_radius(btn_rect.size());
        let icon = self.icon(is_maximized);
        painter.circle_filled(btn_center, current_btn_radius, fade_color(bg_col));
        painter.circle_stroke(
            btn_center,
            current_btn_radius,
            egui::Stroke::new(
                BTN_STROKE_WIDTH,
                fade_color(egui::Color32::from_black_alpha(BTN_STROKE_ALPHA)),
            ),
        );
        icon.paint_on_pixel_center(
            painter,
            btn_center,
            current_btn_radius * 1.45,
            fade_color(icon_col).gamma_multiply(0.78 + 0.22 * hover_scale),
        );
        if response.has_focus() {
            painter.rect_stroke(
                btn_rect,
                focus_radius,
                egui::Stroke::new(1.0, fade_color(theme.accent_color)),
                egui::StrokeKind::Inside,
            );
        }
        if controls::button_activated(&response) {
            match self {
                WindowButton::Close => {
                    tracing::info!(target: "window", action = "close_requested");
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close)
                }
                WindowButton::Minimize => {
                    tracing::debug!(target: "window", action = "minimize_requested");
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                WindowButton::Maximize => {
                    tracing::debug!(
                        target: "window",
                        action = "maximize_toggled",
                        currently_maximized = is_maximized,
                    );
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_maximized));
                }
            }
        }

        hovered
    }
}

fn caption_button_rect(center: Pos2, size: f32, pixels_per_point: f32) -> Rect {
    let snap = |axis: f32| ((axis * pixels_per_point).floor() + 0.5) / pixels_per_point;
    let center = Pos2::new(snap(center.x), snap(center.y));
    let odd_pixels = ((size * pixels_per_point - 1.0) / 2.0).round() * 2.0 + 1.0;
    Rect::from_center_size(center, Vec2::splat(odd_pixels / pixels_per_point))
}

const LOGO_SIZE_RATIO: f32 = 0.60;
const BTN_SPACING_RATIO: f32 = 0.38;
const BTN_STROKE_WIDTH: f32 = 0.5;
const BTN_STROKE_ALPHA: u8 = 40;
const BTN_HOVER_SCALE: f32 = 0.08;
const UI_FADE_THRESHOLD: f32 = 0.01;

#[derive(Clone, Copy)]
pub struct TitleTool<'a> {
    pub icon: Icon,
    pub label: &'a str,
    pub badge: bool,
    pub active: bool,
}

pub struct TitleBar<'a> {
    pub name: &'a str,
    pub icon: Icon,
    pub action: Icon,
    pub action_label: &'a str,
    pub badge: bool,
    pub active: bool,
    pub tools: &'a [TitleTool<'a>],
}

impl TitleBar<'_> {
    pub(super) fn show(
        &mut self,
        ui: &egui::Ui,
        theme: &ThemeConfig,
        frame: &FrameStyle,
    ) -> (egui::Response, bool, Option<usize>) {
        let painter = ui.painter();
        let title_h_f32 = theme.title_bar_height as f32;
        let absolute_window_rect = frame.rect;
        let actual_corner_radius = f32::from(frame.radius);
        let active_border_w = frame.border_width;
        let ui_alpha_factor = frame.opacity;
        let fade_color = |color: egui::Color32| color.gamma_multiply(frame.opacity);
        let text_color = fade_color(theme.text_color);
        let surface_color = fade_color(theme.surface_color);
        let title_bar_rect = egui::Rect::from_min_size(
            absolute_window_rect.min,
            egui::vec2(absolute_window_rect.width(), title_h_f32),
        );
        let mut is_hovering_buttons = false;
        let mut toggled_tool = None;
        let inner_radius = (actual_corner_radius - active_border_w).max(0.0).round() as u8;
        let title_rounding = egui::CornerRadius {
            nw: inner_radius,
            ne: inner_radius,
            sw: 0,
            se: 0,
        };
        let inner_title_rect = title_bar_rect.shrink(active_border_w);
        painter.rect_filled(inner_title_rect, title_rounding, surface_color);

        if active_border_w > 0.0 {
            let line_y = title_bar_rect.max.y - (active_border_w / 2.0);
            let separator_color = fade_color(frame.border_color);
            if separator_color.a() > 0 {
                painter.line_segment(
                    [
                        egui::pos2(absolute_window_rect.min.x + active_border_w, line_y),
                        egui::pos2(absolute_window_rect.max.x - active_border_w, line_y),
                    ],
                    egui::Stroke::new(active_border_w, separator_color),
                );
            }
        }

        let title_interact = ui.interact(
            title_bar_rect,
            ui.scope_id().with("title_drag"),
            egui::Sense::click_and_drag(),
        );

        let center_y = title_bar_rect.center().y;
        let base_btn_radius = title_h_f32 * BTN_RADIUS_RATIO;

        if ui_alpha_factor > UI_FADE_THRESHOLD {
            let logo_size = title_h_f32 * LOGO_SIZE_RATIO;
            let logo_center = egui::pos2(
                title_bar_rect.left() + PANEL_GAP + logo_size * 0.5,
                center_y,
            );

            let text_start_x = logo_center.x + logo_size * 0.5 + INLINE_GAP;

            let btn_spacing = title_h_f32 * BTN_SPACING_RATIO;
            let close_x = title_bar_rect.max.x - (title_h_f32 / 2.0);
            let max_x = close_x - (base_btn_radius * 2.0 + btn_spacing);
            let min_x = max_x - (base_btn_radius * 2.0 + btn_spacing);
            let hit_size = (base_btn_radius * 2.0 + btn_spacing - 2.0).min(30.0);
            let divider_x = min_x - hit_size * 0.5 - INLINE_GAP;
            let tools_right = divider_x - INLINE_GAP;
            let button_size = controls::field_height(ui, theme);
            let extra_tools_width = if self.tools.is_empty() {
                0.
            } else {
                let count = self.tools.len() as f32;
                INLINE_GAP * 2. + 1. + count * button_size + (count - 1.) * INLINE_GAP
            };
            let name =
                painter.layout_no_wrap(self.name.to_owned(), window_title_font(theme), text_color);
            let name_width = name.size().x + INLINE_GAP;
            let show_name =
                tools_right - text_start_x >= button_size + extra_tools_width + name_width;
            let icon_tint = fade_color(egui::Color32::WHITE);
            if show_name {
                let name_center_y = controls::paint_centered_text(
                    painter,
                    egui::pos2(text_start_x, center_y),
                    egui::Align::Min,
                    name,
                    text_color,
                );
                self.icon.paint_for_label(
                    painter,
                    egui::pos2(logo_center.x, name_center_y),
                    logo_size,
                    icon_tint,
                );
            } else {
                self.icon.paint(painter, logo_center, logo_size, icon_tint);
            }
            let tools = egui::Rect::from_min_max(
                egui::pos2(
                    text_start_x + if show_name { name_width } else { 0. },
                    title_bar_rect.top(),
                ),
                egui::pos2(tools_right, title_bar_rect.bottom()),
            );
            let (action_hovered, tool_hit) =
                self.show_actions(ui, theme, tools, ui_alpha_factor, text_color);
            is_hovering_buttons = action_hovered;
            toggled_tool = tool_hit;
            painter.vline(
                divider_x,
                center_y - 9.0..=center_y + 9.,
                egui::Stroke::new(1., text_color.gamma_multiply(0.14)),
            );
            for (x, button) in [
                (min_x, WindowButton::Minimize),
                (max_x, WindowButton::Maximize),
                (close_x, WindowButton::Close),
            ] {
                is_hovering_buttons |=
                    button.show(ui, theme, frame, egui::pos2(x, center_y), hit_size);
            }
        }

        (title_interact, is_hovering_buttons, toggled_tool)
    }

    fn show_actions(
        &mut self,
        ui: &egui::Ui,
        theme: &ThemeConfig,
        tools: Rect,
        opacity: f32,
        text_color: egui::Color32,
    ) -> (bool, Option<usize>) {
        if tools.width() <= 0. {
            return (false, None);
        }
        let height = controls::field_height(ui, theme);
        let width = tools.width().min(height);
        let mut cursor_right = tools.right();
        let center_y = tools.center().y;
        let rect = Rect::from_center_size(
            egui::pos2(cursor_right - width / 2., center_y),
            egui::vec2(width, height),
        );
        let (mut hovered, activated) = show_title_button(
            ui,
            theme,
            rect,
            opacity,
            ("title-action", self.action),
            TitleTool {
                icon: self.action,
                label: self.action_label,
                active: self.active,
                badge: self.badge,
            },
            theme.danger_color,
        );
        if activated {
            self.active = !self.active;
        }
        cursor_right -= width;

        let mut toggled = None;
        if !self.tools.is_empty() && cursor_right - tools.left() > INLINE_GAP * 2. + 1. {
            let divider_x = cursor_right - INLINE_GAP;
            ui.painter().vline(
                divider_x,
                center_y - 9.0..=center_y + 9.0,
                egui::Stroke::new(1., text_color.gamma_multiply(0.14)),
            );
            cursor_right = divider_x - INLINE_GAP;
            for (index, tool) in self.tools.iter().enumerate().rev() {
                if cursor_right - tools.left() < height * 0.5 {
                    break;
                }
                let w = (cursor_right - tools.left()).min(height);
                let tool_rect = Rect::from_center_size(
                    egui::pos2(cursor_right - w / 2., center_y),
                    egui::vec2(w, height),
                );
                let (h, clicked) = show_title_button(
                    ui,
                    theme,
                    tool_rect,
                    opacity,
                    ("title-tool", index, tool.icon),
                    *tool,
                    theme.icon_color,
                );
                hovered |= h;
                if clicked {
                    toggled = Some(index);
                }
                cursor_right -= w + INLINE_GAP;
            }
        }
        (hovered, toggled)
    }
}

fn show_title_button(
    ui: &egui::Ui,
    theme: &ThemeConfig,
    rect: Rect,
    opacity: f32,
    id_salt: impl egui::AsIdSalt,
    tool: TitleTool<'_>,
    badge_color: egui::Color32,
) -> (bool, bool) {
    let TitleTool {
        icon,
        label,
        active,
        badge,
    } = tool;
    let response = ui
        .interact(rect, ui.scope_id().with(id_salt), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let hovered = response.hovered();
    let activated = controls::button_activated(&response);
    let selected = if activated { !active } else { active };
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, label)
    });
    let mut tools_painter = ui.painter().clone();
    tools_painter.multiply_opacity(opacity);
    controls::tool_background(&tools_painter, theme, rect, &response, selected);
    let color = if selected || hovered {
        theme.icon_color
    } else {
        theme.text_color
    };
    let center = rect.center();
    icon.paint(&tools_painter, center, controls::TOOL_ICON_SIZE, color);
    if badge {
        let offset = controls::TOOL_ICON_SIZE / 2.;
        let dot = center + egui::vec2(offset, -offset);
        tools_painter.circle_filled(dot, 5., theme.surface_color);
        tools_painter.circle_filled(dot, 3.6, badge_color);
    }
    response.on_hover_text(if selected {
        tr!(window.close_panel, title = label)
    } else {
        label.to_owned()
    });
    (hovered, activated)
}
