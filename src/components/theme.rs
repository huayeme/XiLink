use egui::{Color32, FontId, Stroke, TextStyle, Ui};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    Light,
    Dark,
}

pub struct ThemeConfig {
    pub(crate) appearance: Appearance,

    pub(crate) overlay_color: Color32,
    pub(crate) bg_color: Color32,
    pub(crate) surface_color: Color32,
    pub(crate) text_color: Color32,
    pub(crate) border_color: Color32,
    pub(crate) shadow_color: Color32,
    pub(crate) cpu_color: Color32,
    pub(crate) memory_color: Color32,
    pub(crate) accent_color: Color32,
    // Keep colored glyphs independent of control fills, focus rings and text selection.
    pub(crate) icon_color: Color32,
    pub(crate) primary_fill: Color32,
    pub(crate) danger_fill: Color32,
    pub(crate) control_color: Color32,
    pub(crate) positive_color: Color32,

    pub(crate) corner_proportion: f32,
    pub(crate) title_bar_height: u32,
    pub(crate) shadow_blur: u32,
    pub(crate) shadow_spread: u32,
    pub(crate) border_thickness: u32,

    pub(crate) ui_rounding: u8,
    heading_font_size: u32,
    body_font_size: u32,

    pub(crate) danger_color: Color32,
    pub(crate) close_color: Color32,
    pub(crate) btn_close_icon: Color32,
    pub(crate) success_color: Color32,
    pub(crate) btn_max_icon: Color32,
    pub(crate) warning_color: Color32,
    pub(crate) btn_min_icon: Color32,
}

impl ThemeConfig {
    pub fn for_appearance(appearance: Appearance) -> Self {
        match appearance {
            Appearance::Light => Self::default(),
            Appearance::Dark => Self {
                appearance,
                bg_color: Color32::from_gray(21),
                surface_color: Color32::from_gray(32),
                text_color: Color32::from_gray(236),
                border_color: Color32::from_white_alpha(38),
                shadow_color: Color32::from_black_alpha(115),
                cpu_color: Color32::from_rgb(188, 160, 255),
                memory_color: Color32::from_rgb(90, 210, 214),
                accent_color: Color32::from_gray(248),
                icon_color: Color32::from_rgb(132, 184, 252),
                primary_fill: Color32::from_gray(235),
                danger_fill: Color32::from_gray(86),
                control_color: Color32::from_gray(49),
                positive_color: Color32::from_rgb(100, 207, 165),
                danger_color: Color32::from_rgb(255, 133, 129),
                close_color: Color32::from_rgb(255, 133, 129),
                warning_color: Color32::from_rgb(244, 191, 91),
                success_color: Color32::from_rgb(108, 211, 143),
                ..Self::default()
            },
        }
    }

    pub fn apply(&self, ui: &mut Ui) {
        apply_theme(ui, self);
    }

    pub(crate) fn outline(&self, response: &egui::Response, active: bool) -> Stroke {
        if response.enabled() && (active || response.has_focus()) {
            Stroke::new(1., self.accent_color)
        } else if response.hovered() {
            Stroke::new(1., self.text_color.gamma_multiply(0.32))
        } else {
            field_line(self)
        }
    }

    pub fn appearance(&self) -> Appearance {
        self.appearance
    }

    pub fn spacing(&self) -> f32 {
        PANEL_GAP
    }

    pub(crate) fn panel_radius(&self) -> u8 {
        self.ui_rounding.saturating_add(self.ui_rounding.min(8))
    }

    pub(crate) fn control_radius(&self, size: egui::Vec2) -> u8 {
        self.ui_rounding.min((size.min_elem() / 2.0) as u8)
    }
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            appearance: Appearance::Light,
            overlay_color: Color32::from_black_alpha(58),
            bg_color: Color32::from_gray(245),
            surface_color: Color32::WHITE,
            text_color: Color32::from_gray(33),
            border_color: Color32::from_rgba_premultiplied(0, 0, 0, 25),
            shadow_color: Color32::from_rgba_premultiplied(0, 0, 0, 38),
            cpu_color: Color32::from_rgb(119, 74, 202),
            memory_color: Color32::from_rgb(0, 128, 142),
            accent_color: Color32::from_gray(20),
            icon_color: Color32::from_rgb(11, 102, 220),
            primary_fill: Color32::from_gray(36),
            danger_fill: Color32::from_gray(83),
            control_color: Color32::from_gray(246),
            positive_color: Color32::from_rgb(17, 129, 88),

            corner_proportion: 0.72,
            title_bar_height: 50,
            shadow_blur: 12,
            shadow_spread: 1,
            border_thickness: 1,

            ui_rounding: 8,
            heading_font_size: 17,
            body_font_size: 14,

            danger_color: Color32::from_rgb(195, 48, 61),
            close_color: Color32::from_rgb(255, 95, 86),
            btn_close_icon: Color32::from_rgb(77, 0, 0),
            success_color: Color32::from_rgb(39, 201, 63),
            btn_max_icon: Color32::from_rgb(0, 77, 0),
            warning_color: Color32::from_rgb(255, 189, 46),
            btn_min_icon: Color32::from_rgb(90, 48, 0),
        }
    }
}

// Logical points between layout bounds. See docs/spacing.md.
pub(crate) const JOINED_INSET: f32 = 2.;
pub const COMPACT_GAP: f32 = 6.;
pub const INLINE_GAP: f32 = 8.;
pub const ROW_GAP: f32 = 12.;
pub(crate) const PANEL_GAP: f32 = 12.;
pub const SECTION_GAP: f32 = 16.;
pub(crate) const DIALOG_INSET: f32 = 32.;
pub(crate) const COMPACT_DIALOG_INSET: f32 = 24.;
pub(crate) const PANEL_PADDING: egui::Margin =
    egui::Margin::symmetric(SECTION_GAP as i8, PANEL_GAP as i8);
pub(crate) const FIELD_PADDING: egui::Margin =
    egui::Margin::symmetric(INLINE_GAP as i8, COMPACT_GAP as i8);
pub const SCROLL_INSET: i8 = INLINE_GAP as i8;
pub const SCROLL_MARGIN: egui::Margin = egui::Margin::symmetric(SCROLL_INSET, SCROLL_INSET / 2);

pub const DATA_ROW_GAP: f32 = 6.;
pub const COMPACT_SELECT_WIDTH: f32 = 80.;
pub const COMPACT_ROW_HEIGHT: f32 = 24.;
pub const SWITCH_WIDTH: f32 = 30.;
pub const SWITCH_HEIGHT: f32 = 18.;
pub const CONTROL_WIDTH: f32 = 116.;

fn window_title_family() -> egui::FontFamily {
    egui::FontFamily::Name("window-title".into())
}

pub(crate) fn window_title_font(t: &ThemeConfig) -> FontId {
    FontId::new(heading_font(t).size + 1., window_title_family())
}

pub fn body_font(t: &ThemeConfig) -> FontId {
    FontId::proportional(t.body_font_size as f32)
}

pub(crate) fn secondary_font(t: &ThemeConfig) -> FontId {
    FontId::proportional(t.body_font_size.saturating_sub(1).max(1) as f32)
}

pub(crate) fn navigation_font(theme: &ThemeConfig) -> FontId {
    FontId::proportional(theme.body_font_size as f32 + 2.)
}

pub(crate) fn group_font(theme: &ThemeConfig) -> FontId {
    FontId::proportional(theme.body_font_size as f32 + 1.)
}

pub fn heading_font(t: &ThemeConfig) -> FontId {
    FontId::proportional(t.heading_font_size.max(t.body_font_size + 2) as f32)
}

pub fn muted(t: &ThemeConfig) -> Color32 {
    t.text_color.gamma_multiply(0.69)
}

pub fn line(t: &ThemeConfig) -> Stroke {
    Stroke::new(1.0, t.text_color.gamma_multiply(0.10))
}

pub fn field_line(t: &ThemeConfig) -> Stroke {
    Stroke::new(1.0, t.text_color.gamma_multiply(0.15))
}

fn apply_theme(ui: &mut Ui, t: &ThemeConfig) {
    let ctx = ui.ctx().clone();
    let height = field_height(ui, t);
    let text_options = ctx.global_style().visuals.text_options;
    let theme = match t.appearance {
        Appearance::Light => egui::Theme::Light,
        Appearance::Dark => egui::Theme::Dark,
    };
    ctx.set_theme(theme);
    let mut visuals = theme.default_visuals();
    visuals.text_options = text_options;
    visuals.panel_fill = Color32::TRANSPARENT;
    let rounding = egui::CornerRadius::same(t.ui_rounding);
    let surface = t.surface_color.to_opaque();
    let text = t.text_color.to_opaque();
    for widget in [
        &mut visuals.widgets.noninteractive,
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = rounding;
        widget.expansion = 0.;
    }
    for (widget, fill, stroke) in [
        (
            &mut visuals.widgets.hovered,
            surface.lerp_to_gamma(text, 0.07),
            field_line(t),
        ),
        (
            &mut visuals.widgets.active,
            surface.lerp_to_gamma(text, 0.12),
            Stroke::new(1., t.accent_color.gamma_multiply(0.55)),
        ),
        (&mut visuals.widgets.open, t.control_color, field_line(t)),
    ] {
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = stroke;
        widget.fg_stroke.color = t.text_color;
    }
    visuals.window_corner_radius = egui::CornerRadius::same(t.panel_radius());
    visuals.menu_corner_radius = rounding;
    visuals.window_fill = t.surface_color;
    visuals.window_stroke = line(t);
    visuals.extreme_bg_color = t.control_color;
    visuals.widgets.inactive.bg_fill = t.control_color;
    visuals.widgets.inactive.weak_bg_fill = t.control_color;
    visuals.widgets.inactive.bg_stroke = field_line(t);
    visuals.widgets.noninteractive.bg_stroke = line(t);
    visuals.selection.bg_fill = t
        .control_color
        .to_opaque()
        .lerp_to_gamma(t.accent_color.to_opaque(), 0.32);
    visuals.selection.stroke.color = t.text_color;
    visuals.text_cursor.stroke.color = t.accent_color;
    visuals.hyperlink_color = t.accent_color;
    visuals.override_text_color = Some(t.text_color);
    visuals.weak_text_color = Some(muted(t));
    ctx.global_style_mut(|style| {
        style.visuals = visuals;
        style.spacing.scroll = scroll_style();
        style.spacing.interact_size.y = height;
        style.spacing.item_spacing = egui::Vec2::splat(INLINE_GAP);
        style.spacing.button_padding = FIELD_PADDING.left_top();
        style.text_styles.extend([
            (TextStyle::Heading, heading_font(t)),
            (TextStyle::Body, body_font(t)),
            (TextStyle::Button, body_font(t)),
            (TextStyle::Small, secondary_font(t)),
            (TextStyle::Monospace, data_font(t)),
        ]);
    });
    ui.set_style(ctx.global_style());
}

fn scroll_style() -> egui::style::ScrollStyle {
    egui::style::ScrollStyle {
        bar_width: 5.,
        floating_width: 4.,
        content_margin: SCROLL_MARGIN,
        active_background_opacity: 0.,
        interact_background_opacity: 0.,
        dormant_handle_opacity: 0.18,
        active_handle_opacity: 0.38,
        interact_handle_opacity: 0.55,
        fade: egui::style::ScrollFadeStyle {
            strength: 0.,
            ..Default::default()
        },
        ..egui::style::ScrollStyle::floating()
    }
}

pub fn data_font(t: &ThemeConfig) -> FontId {
    FontId::monospace(t.body_font_size as f32)
}

pub fn field_height(ui: &Ui, t: &ThemeConfig) -> f32 {
    compact_field_height(ui, t).max(32.)
}

pub(crate) fn compact_field_height(ui: &Ui, t: &ThemeConfig) -> f32 {
    let row = ui.fonts_mut(|fonts| fonts.row_height(&body_font(t)));
    (row + ui.spacing().extra_text_line_spacing + FIELD_PADDING.sum().y)
        .ceil()
        .max(28.)
}

pub(crate) fn setup_custom_fonts(ctx: &egui::Context, font: Option<&'static [u8]>) {
    ctx.all_styles_mut(|style| {
        style.visuals.text_options.color_transfer_function =
            egui::epaint::FontColorTransferFunction::Gamma(0.8);
    });
    let mut fonts = egui::FontDefinitions::default();
    if let Some(font) = font {
        fonts.font_data.insert(
            "interface".to_owned(),
            egui::FontData::from_static(font).into(),
        );
        if let Some(vec) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            vec.insert(0, "interface".to_owned());
        }
        if let Some(vec) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
            vec.push("interface".to_owned());
        }
    }

    let titles = fonts.families[&egui::FontFamily::Proportional].clone();
    #[cfg(windows)]
    let titles = {
        static BOLD: std::sync::OnceLock<Option<std::sync::Arc<egui::FontData>>> =
            std::sync::OnceLock::new();
        let bold = BOLD.get_or_init(|| {
            let windows = std::path::PathBuf::from(std::env::var_os("SystemRoot")?);
            let bytes = std::fs::read(windows.join("Fonts/msyhbd.ttc")).ok()?;
            Some(egui::FontData::from_owned(bytes).into())
        });
        let mut titles = titles;
        if let Some(data) = bold {
            fonts.font_data.insert("yahei-bold".into(), data.clone());
            titles.insert(0, "yahei-bold".into());
        }
        titles
    };
    fonts.families.insert(window_title_family(), titles);
    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_themes_use_neutral_surfaces_and_controls() {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let t = ThemeConfig::for_appearance(appearance);
            for color in [
                t.bg_color,
                t.surface_color,
                t.control_color,
                t.text_color,
                t.border_color,
                t.overlay_color,
                t.accent_color,
                t.primary_fill,
                t.danger_fill,
            ] {
                assert_eq!(color.r(), color.g(), "{appearance:?} {color:?}");
                assert_eq!(color.g(), color.b(), "{appearance:?} {color:?}");
            }
            assert!(t.icon_color.b() > t.icon_color.r());
            assert!(t.primary_fill.r().abs_diff(t.surface_color.r()) > 150);
        }
    }
}
