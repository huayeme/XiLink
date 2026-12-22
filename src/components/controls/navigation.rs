use crate::{
    controls,
    theme::{
        line, navigation_font, COMPACT_DIALOG_INSET, DIALOG_INSET, INLINE_GAP, PANEL_GAP,
        SCROLL_MARGIN, SECTION_GAP,
    },
    window::{visual_bounds, DEFAULT_VISUAL_SIZE},
    Icon, ThemeConfig,
};
use xilink_i18n::tr;

#[cfg(test)]
mod tests;

const MIN_SIZE: egui::Vec2 = egui::vec2(760., 500.);
const BASE_SIZE: egui::Vec2 = egui::vec2(800., 500.);
const MAX_SIZE: egui::Vec2 = egui::vec2(960., 600.);
const TABS_BELOW: f32 = 720.;
const SIDEBAR_WIDTH: f32 = 180.;
const NAV_ICON_SIZE: f32 = 17.;

fn dialog_size(ctx: &egui::Context) -> egui::Vec2 {
    let (window, _) = visual_bounds(ctx);
    // Keep the 16:10 sizing grid and the height limit on wide displays.
    let scale = (window.width() / DEFAULT_VISUAL_SIZE.x).min(window.height() * 0.75 / BASE_SIZE.y);
    let mut preferred = (BASE_SIZE * scale / 10.).round() * 10.;
    // At 800 points wide the proportional previews and scaled text need up to
    // 421 points of body space. A 500-point dialog provides only 418.
    if preferred.x >= BASE_SIZE.x {
        preferred.y = preferred.y.max(510.);
    }
    let available = (ctx.content_rect().size() - egui::vec2(72., 64.)).max(egui::Vec2::ZERO);
    preferred
        .clamp(MIN_SIZE, MAX_SIZE)
        .min((available / 10.).floor() * 10.)
}

pub trait NavigationPage: Copy + Eq + std::fmt::Debug + std::hash::Hash + 'static {
    const ALL: &'static [Self];
    fn label(self) -> &'static str;
    fn icon(self) -> Icon;
}

pub fn navigation_dialog<T: NavigationPage>(
    ctx: &egui::Context,
    theme: &ThemeConfig,
    id: egui::Id,
    title: &str,
    current: &mut T,
    content_ui: impl FnOnce(&mut egui::Ui, T),
) -> bool {
    let mut modal = controls::modal(id, theme);
    modal.frame = modal.frame.map(|frame| frame.inner_margin(0));
    let border = modal
        .frame
        .map_or(egui::Vec2::ZERO, |frame| frame.total_margin().sum());
    let outer = dialog_size(ctx);
    let size = (outer - border).max(egui::Vec2::ZERO);
    let result = modal.show(ctx, |ui| {
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let control = controls::field_height(ui, theme);
        let tabs = outer.x < TABS_BELOW;
        let header_height = control + if tabs { PANEL_GAP } else { 2. * PANEL_GAP };
        let mut content = rect;
        if !tabs {
            let sidebar =
                egui::Rect::from_min_size(rect.min, egui::vec2(SIDEBAR_WIDTH, rect.height()));
            show_sidebar(ui, theme, title, current, sidebar, header_height);
            content.min.x = sidebar.right();
        }
        let inset = if tabs {
            COMPACT_DIALOG_INSET
        } else {
            DIALOG_INSET
        };
        let header =
            egui::Rect::from_min_size(content.min, egui::vec2(content.width(), header_height));
        let close_rect = egui::Rect::from_center_size(
            header.right_center() - egui::vec2(control * 0.5 + PANEL_GAP, 0.),
            egui::Vec2::splat(control),
        );
        let close =
            controls::IconButton::new(theme, Icon::Close, &tr!(window.close_panel, title = title))
                .at(ui, close_rect)
                .clicked();
        let header = header.shrink2(egui::vec2(inset, 0.));
        let mut title_rect = header;
        title_rect.max.x = title_rect.right().min(close_rect.left() - INLINE_GAP);
        let mut body_top = header.bottom();
        if tabs {
            header_title(ui, theme, title_rect, title);
            let strip = egui::Rect::from_min_size(
                header.left_bottom(),
                egui::vec2(header.width(), control + INLINE_GAP),
            );
            body_top = strip.bottom();
            show_categories(ui, theme, current, strip, true);
        } else {
            header_title(ui, theme, title_rect, current.label());
        }
        ui.painter().hline(header.x_range(), body_top, line(theme));
        let body_inset = (inset - f32::from(SCROLL_MARGIN.left)).max(0.);
        let body_gap = SECTION_GAP - f32::from(SCROLL_MARGIN.top);
        let body = egui::Rect::from_min_max(
            egui::pos2(content.left() + body_inset, body_top + body_gap),
            content.max - egui::vec2(body_inset, body_gap),
        );
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt("navigation-body")
                .max_rect(body)
                .layout(egui::Layout::top_down(egui::Align::Min)),
            |ui| {
                ui.shrink_clip_rect(body);
                controls::vertical_scroll_area()
                    .id_salt(("navigation-content", *current))
                    .min_scrolled_height(0.)
                    .max_height(ui.available_height().max(0.))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(INLINE_GAP, 0.);
                        content_ui(ui, *current);
                    });
            },
        );
        close
    });
    result.inner || result.should_close()
}

fn show_sidebar<T: NavigationPage>(
    ui: &mut egui::Ui,
    theme: &ThemeConfig,
    title: &str,
    current: &mut T,
    sidebar: egui::Rect,
    header_height: f32,
) {
    ui.painter().rect_filled(
        sidebar,
        egui::CornerRadius {
            nw: theme.panel_radius(),
            sw: theme.panel_radius(),
            ne: 0,
            se: 0,
        },
        theme.bg_color.to_opaque(),
    );
    ui.painter()
        .vline(sidebar.right(), sidebar.y_range(), line(theme));

    let header = egui::Rect::from_min_size(sidebar.min, egui::vec2(sidebar.width(), header_height));
    header_title(
        ui,
        theme,
        header.shrink2(egui::vec2(PANEL_GAP + INLINE_GAP, 0.)),
        title,
    );

    let mut navigation = sidebar.shrink2(egui::vec2(PANEL_GAP, INLINE_GAP));
    navigation.min.y = header.bottom() + INLINE_GAP;
    show_categories(ui, theme, current, navigation, false);
}

fn show_categories<T: NavigationPage>(
    ui: &mut egui::Ui,
    theme: &ThemeConfig,
    current: &mut T,
    navigation: egui::Rect,
    tabs: bool,
) {
    let (layout, scroll, width) = if tabs {
        let count = T::ALL.len().max(1) as f32;
        let width = (navigation.width() + INLINE_GAP) / count - INLINE_GAP;
        (
            egui::Layout::left_to_right(egui::Align::Center),
            egui::ScrollArea::horizontal(),
            width.clamp(80., 120.),
        )
    } else {
        (
            egui::Layout::top_down(egui::Align::Min),
            egui::ScrollArea::vertical(),
            navigation.width(),
        )
    };
    ui.scope_builder(
        egui::UiBuilder::new()
            .id_salt("navigation-categories")
            .max_rect(navigation)
            .layout(layout),
        |ui| {
            ui.shrink_clip_rect(navigation);
            ui.spacing_mut().item_spacing = egui::Vec2::splat(INLINE_GAP);
            controls::barless_scroll_area(scroll)
                .id_salt(("navigation-scroll", tabs))
                .content_margin(egui::Margin::ZERO)
                .min_scrolled_width(0.)
                .min_scrolled_height(0.)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for &category in T::ALL {
                        if navigation_item(ui, theme, category, *current == category, width, tabs) {
                            *current = category;
                        }
                    }
                });
        },
    );
}

fn header_title(ui: &egui::Ui, theme: &ThemeConfig, rect: egui::Rect, title: &str) {
    let galley = egui::WidgetText::from(controls::title(theme, title)).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        rect.width().max(0.),
        egui::TextStyle::Body,
    );
    controls::paint_centered_text(
        ui.painter(),
        rect.left_center(),
        egui::Align::Min,
        galley,
        theme.text_color,
    );
}

fn navigation_item(
    ui: &mut egui::Ui,
    theme: &ThemeConfig,
    category: impl NavigationPage,
    selected: bool,
    width: f32,
    tabs: bool,
) -> bool {
    let font = navigation_font(theme);
    let text_inset = INLINE_GAP + NAV_ICON_SIZE + INLINE_GAP;
    let wide = width >= text_inset + 5. * font.size + INLINE_GAP;
    let height = if tabs {
        ui.available_height()
    } else {
        controls::field_height(ui, theme)
    };
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    controls::reveal_on_focus(&response);
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            if tabs {
                egui::Role::Tab
            } else {
                egui::Role::Button
            },
            ui.is_enabled(),
            selected,
            category.label(),
        )
    });
    controls::tool_background(ui.painter(), theme, rect, &response, selected && !tabs);
    if tabs && selected {
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() - 1.,
            egui::Stroke::new(2., theme.accent_color),
        );
    }
    let color = if selected {
        theme.accent_color
    } else {
        theme.text_color
    };
    let (text_pos, align, left_inset) = if wide {
        (
            rect.left_center() + egui::vec2(text_inset, 0.),
            egui::Align::Min,
            text_inset,
        )
    } else {
        (rect.center(), egui::Align::Center, INLINE_GAP)
    };
    let galley = egui::WidgetText::from(
        egui::RichText::new(category.label())
            .font(font)
            .color(color),
    )
    .into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        (rect.width() - left_inset - INLINE_GAP).max(0.),
        egui::TextStyle::Body,
    );
    let elided = galley.elided;
    let center_y = controls::paint_centered_text(ui.painter(), text_pos, align, galley, color);
    if wide {
        category.icon().paint_for_label(
            ui.painter(),
            egui::pos2(rect.left() + INLINE_GAP + NAV_ICON_SIZE * 0.5, center_y),
            NAV_ICON_SIZE,
            if selected { theme.icon_color } else { color },
        );
    }
    let mut response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if elided {
        response = response.on_hover_text(category.label());
    }
    controls::button_activated(&response)
}
