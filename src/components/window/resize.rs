use super::{effects::FrameStyle, Window, BTN_RADIUS_RATIO};
const RESIZE_EDGE_WIDTH: f32 = 6.0;
const RESIZE_CORNER_SIZE: f32 = 14.0;

impl Window {
    pub(super) fn interact(
        &mut self,
        ui: &egui::Ui,
        frame: &FrameStyle,
        title_interact: egui::Response,
        is_hovering_buttons: bool,
    ) {
        let ctx = ui.ctx();
        let is_maximized = frame.maximized;
        let absolute_window_rect = frame.rect;
        let actual_corner_radius = f32::from(frame.radius);
        let title_h_f32 = title_interact.rect.height();
        if title_interact.drag_stopped() {
            self.is_dragging_window = false;
            ctx.request_repaint();
        }
        let is_in_ghost_corner = |pos: egui::Pos2| -> bool {
            if is_maximized {
                return false;
            }
            if !absolute_window_rect.contains(pos) {
                return true;
            }
            let r = actual_corner_radius;
            let corners = [
                egui::pos2(
                    absolute_window_rect.min.x + r,
                    absolute_window_rect.min.y + r,
                ),
                egui::pos2(
                    absolute_window_rect.max.x - r,
                    absolute_window_rect.min.y + r,
                ),
                egui::pos2(
                    absolute_window_rect.min.x + r,
                    absolute_window_rect.max.y - r,
                ),
                egui::pos2(
                    absolute_window_rect.max.x - r,
                    absolute_window_rect.max.y - r,
                ),
            ];
            if pos.x < corners[0].x && pos.y < corners[0].y {
                return pos.distance(corners[0]) > r;
            }
            if pos.x > corners[1].x && pos.y < corners[1].y {
                return pos.distance(corners[1]) > r;
            }
            if pos.x < corners[2].x && pos.y > corners[2].y {
                return pos.distance(corners[2]) > r;
            }
            if pos.x > corners[3].x && pos.y > corners[3].y {
                return pos.distance(corners[3]) > r;
            }
            false
        };

        let edge_w = RESIZE_EDGE_WIDTH;
        let is_hovering_resize_edge = if let Some(pointer_pos) = ctx.pointer_latest_pos() {
            !is_maximized
                && (pointer_pos.x < absolute_window_rect.min.x + edge_w
                    || pointer_pos.x > absolute_window_rect.max.x - edge_w
                    || pointer_pos.y < absolute_window_rect.min.y + edge_w
                    || pointer_pos.y > absolute_window_rect.max.y - edge_w)
        } else {
            false
        };

        let pointer_on_window = ctx
            .pointer_interact_pos()
            .is_some_and(|pos| !is_in_ghost_corner(pos));
        if title_interact.double_clicked() && !is_hovering_buttons && pointer_on_window {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!is_maximized));
        }

        if pointer_on_window && !is_hovering_buttons && !is_hovering_resize_edge {
            if title_interact.drag_started() {
                self.is_dragging_window = true;
                ctx.request_repaint();
            }
            if title_interact.dragged() {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
        }

        let base_btn_radius_for_corner = title_h_f32 * BTN_RADIUS_RATIO;
        if !is_maximized {
            let mut corner_w = RESIZE_CORNER_SIZE;
            let safe_corner_w = (title_h_f32 / 2.0) - base_btn_radius_for_corner - 2.0;
            if corner_w > safe_corner_w {
                corner_w = safe_corner_w.max(edge_w);
            }

            let rect = absolute_window_rect;
            let resize_zones = [
                (
                    egui::Rect::from_min_max(
                        egui::pos2(rect.min.x + corner_w, rect.min.y),
                        egui::pos2(rect.max.x - corner_w, rect.min.y + edge_w),
                    ),
                    egui::ResizeDirection::North,
                    egui::CursorIcon::ResizeVertical,
                ),
                (
                    egui::Rect::from_min_max(
                        egui::pos2(rect.min.x + corner_w, rect.max.y - edge_w),
                        egui::pos2(rect.max.x - corner_w, rect.max.y),
                    ),
                    egui::ResizeDirection::South,
                    egui::CursorIcon::ResizeVertical,
                ),
                (
                    egui::Rect::from_min_max(
                        egui::pos2(rect.min.x, rect.min.y + corner_w),
                        egui::pos2(rect.min.x + edge_w, rect.max.y - corner_w),
                    ),
                    egui::ResizeDirection::West,
                    egui::CursorIcon::ResizeHorizontal,
                ),
                (
                    egui::Rect::from_min_max(
                        egui::pos2(rect.max.x - edge_w, rect.min.y + corner_w),
                        egui::pos2(rect.max.x, rect.max.y - corner_w),
                    ),
                    egui::ResizeDirection::East,
                    egui::CursorIcon::ResizeHorizontal,
                ),
                (
                    egui::Rect::from_min_max(
                        rect.min,
                        egui::pos2(rect.min.x + corner_w, rect.min.y + corner_w),
                    ),
                    egui::ResizeDirection::NorthWest,
                    egui::CursorIcon::ResizeNwSe,
                ),
                (
                    egui::Rect::from_min_max(
                        egui::pos2(rect.max.x - corner_w, rect.min.y),
                        egui::pos2(rect.max.x, rect.min.y + corner_w),
                    ),
                    egui::ResizeDirection::NorthEast,
                    egui::CursorIcon::ResizeNeSw,
                ),
                (
                    egui::Rect::from_min_max(
                        egui::pos2(rect.min.x, rect.max.y - corner_w),
                        egui::pos2(rect.min.x + corner_w, rect.max.y),
                    ),
                    egui::ResizeDirection::SouthWest,
                    egui::CursorIcon::ResizeNeSw,
                ),
                (
                    egui::Rect::from_min_max(
                        egui::pos2(rect.max.x - corner_w, rect.max.y - corner_w),
                        rect.max,
                    ),
                    egui::ResizeDirection::SouthEast,
                    egui::CursorIcon::ResizeNwSe,
                ),
            ];

            for (i, (zone, dir, cursor)) in resize_zones.into_iter().enumerate() {
                let response = ui.interact(
                    zone,
                    ui.scope_id().with(("resize_edge", i)),
                    egui::Sense::drag(),
                );
                if response.hovered() || response.dragged() {
                    if let Some(pointer_pos) = ctx.pointer_latest_pos() {
                        if !is_in_ghost_corner(pointer_pos) {
                            if response.hovered() {
                                ctx.set_cursor_icon(cursor);
                            }
                            if response.dragged() {
                                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
                            }
                        }
                    }
                }
            }
        }
    }
}
