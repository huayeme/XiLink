use eframe::egui::{pos2, vec2, CursorIcon, Rect, Sense, Ui};

#[cfg(test)]
mod tests;

pub struct PanelConfig {
    pub sidebar_ratio: f32,
    pub bottom_ratio: f32,
    pub min_sidebar: f32,
    pub max_sidebar: f32,
    pub min_content: f32,
    pub min_bottom: f32,
    pub max_sidebar_ratio: f32,
    pub max_bottom_ratio: f32,
    pub min_bottom_ratio_cap: f32,
}

pub struct ThreePanelLayout {
    config: PanelConfig,
    left: Splitter,
    bottom: Splitter,
}

pub struct PanelRects {
    pub sidebar: Rect,
    pub top: Rect,
    pub bottom: Rect,
    total: Rect,
    sidebar_split: Split,
    bottom_split: Split,
}

#[derive(Clone, Copy)]
struct Split {
    grip: Rect,
    size: f32,
    min: f32,
    max: f32,
    scale: f32,
}

#[derive(Clone, Copy, Debug, Hash)]
enum Side {
    Left,
    Bottom,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Limit {
    Min,
    Max,
}

struct Splitter {
    ratio: f32,
    limit: Option<Limit>,
}

impl Splitter {
    fn new(ratio: f32) -> Self {
        Self { ratio, limit: None }
    }

    fn show(&mut self, ui: &Ui, split: Split, side: Side, name: &str) -> Option<PanelLimit> {
        let cursor = match side {
            Side::Left => CursorIcon::ResizeHorizontal,
            Side::Bottom => CursorIcon::ResizeVertical,
        };
        let response = ui
            .interact(split.grip, ui.scope_id().with(side), Sense::drag())
            .on_hover_cursor(cursor);
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Splitter, ui.is_enabled(), name));
        let size = match side {
            Side::Left => vec2(3., 34.),
            Side::Bottom => vec2(34., 3.),
        };
        let color = if response.hovered() || response.dragged() {
            ui.visuals().hyperlink_color
        } else {
            ui.visuals().text_color().gamma_multiply(0.20)
        };
        ui.painter().rect_filled(
            Rect::from_center_size(split.grip.center(), size.min(split.grip.size())),
            2,
            color,
        );
        if response.dragged() {
            ui.ctx().set_cursor_icon(cursor);
        }
        let delta = response.drag_delta();
        let delta = match side {
            Side::Left => delta.x,
            Side::Bottom => -delta.y,
        };
        if response.drag_stopped() {
            self.limit = None;
        }
        if delta == 0. || split.scale == 0. {
            return None;
        }

        let target = split.size + delta;
        let limit = if target <= split.min && delta < 0. {
            Some(Limit::Min)
        } else if target >= split.max && delta > 0. {
            Some(Limit::Max)
        } else {
            None
        };
        let changed = limit != self.limit;
        self.limit = limit;
        let size = target.clamp(split.min, split.max);
        if size != split.size {
            self.ratio = size / split.scale;
            ui.ctx().request_repaint();
        }
        if !changed {
            return None;
        }
        Some(match (side, limit?) {
            (Side::Left, Limit::Min) => PanelLimit::SidebarMin,
            (Side::Left, Limit::Max) => PanelLimit::SidebarMax,
            (Side::Bottom, Limit::Min) => PanelLimit::BottomMin,
            (Side::Bottom, Limit::Max) => PanelLimit::TopMin,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum PanelLimit {
    SidebarMin,
    SidebarMax,
    BottomMin,
    TopMin,
}

impl ThreePanelLayout {
    pub fn new(config: PanelConfig) -> Self {
        Self {
            left: Splitter::new(config.sidebar_ratio),
            bottom: Splitter::new(config.bottom_ratio),
            config,
        }
    }

    pub fn compute(&self, total: Rect, spacing: f32) -> PanelRects {
        let spacing = spacing
            .max(8.)
            .min(total.width() / 4.)
            .min(total.height() / 3.);
        let width_scale = total.width() - spacing;
        let config = &self.config;
        let side = config.min_sidebar.max(0.);
        let content = config.min_content.max(0.);
        let floor_scale = (width_scale / (side + content).max(1.)).min(1.);
        let min_side = side * floor_scale;
        let max_side = (width_scale * config.max_sidebar_ratio)
            .min(config.max_sidebar)
            .min(width_scale - content * floor_scale)
            .max(min_side);
        let left_width = (width_scale * self.left.ratio).clamp(min_side, max_side);
        let data_width = (width_scale - left_width).max(0.);

        let height_scale = total.height() - spacing;
        let max_bottom = height_scale * config.max_bottom_ratio.clamp(0., 1.);
        let min_bottom = config
            .min_bottom
            .max(0.)
            .min(height_scale * config.min_bottom_ratio_cap.clamp(0., 1.))
            .min(max_bottom);
        let bottom_height = (height_scale * self.bottom.ratio).clamp(min_bottom, max_bottom);
        let top_height = height_scale - bottom_height;

        let sidebar = Rect::from_min_size(total.min, vec2(left_width, total.height()));
        let top = Rect::from_min_size(
            pos2(sidebar.right() + spacing, total.top()),
            vec2(data_width, top_height),
        );
        let bottom = Rect::from_min_size(
            pos2(top.left(), top.bottom() + spacing),
            vec2(data_width, bottom_height),
        );
        PanelRects {
            sidebar,
            top,
            bottom,
            total,
            sidebar_split: Split {
                grip: Rect::from_min_size(sidebar.right_top(), vec2(spacing, total.height())),
                size: left_width,
                min: min_side,
                max: max_side,
                scale: width_scale,
            },
            bottom_split: Split {
                grip: Rect::from_min_max(top.left_bottom(), bottom.right_top()),
                size: bottom_height,
                min: min_bottom,
                max: max_bottom,
                scale: height_scale,
            },
        }
    }

    pub fn handle_splitters(
        &mut self,
        ui: &mut Ui,
        rects: &PanelRects,
        sidebar_hint: &str,
        bottom_hint: &str,
    ) -> Option<PanelLimit> {
        let left = self
            .left
            .show(ui, rects.sidebar_split, Side::Left, sidebar_hint);
        let bottom = self
            .bottom
            .show(ui, rects.bottom_split, Side::Bottom, bottom_hint);
        ui.allocate_rect(rects.total, Sense::hover());
        left.or(bottom)
    }
}
