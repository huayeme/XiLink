use super::{Window, DEFAULT_VISUAL_SIZE, SHADOW_MARGIN};
use crate::theme::setup_custom_fonts;
use xilink_i18n::tr;
pub(super) const MIN_VISUAL_WIDTH: f32 = 800.0;
pub(super) const MIN_VISUAL_HEIGHT: f32 = 560.0;

impl Window {
    pub fn native_options(
        icon_data: Option<std::sync::Arc<egui::IconData>>,
    ) -> eframe::NativeOptions {
        let mut viewport = egui::ViewportBuilder::default()
            .with_decorations(false)
            .with_transparent(true)
            .with_visible(false)
            .with_inner_size(DEFAULT_VISUAL_SIZE + egui::Vec2::splat(SHADOW_MARGIN * 2.))
            .with_min_inner_size([
                MIN_VISUAL_WIDTH + SHADOW_MARGIN * 2.0,
                MIN_VISUAL_HEIGHT + SHADOW_MARGIN * 2.0,
            ]);

        if let Some(icon) = icon_data {
            viewport = viewport.with_icon(icon);
        }

        eframe::NativeOptions {
            viewport,
            persist_window: false,
            ..Default::default()
        }
    }

    pub fn setup(cc: &eframe::CreationContext<'_>, font: Option<&'static [u8]>) {
        #[cfg(windows)]
        if let Some(window) = cc.winit_window() {
            use winit::platform::windows::WindowExtWindows;
            window.set_undecorated_shadow(false);
        }
        setup_custom_fonts(&cc.egui_ctx, font);
    }

    pub fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let work_area = window_work_area(frame, ctx).filter(egui::Rect::is_positive);
        if let Some(area) = work_area {
            let minimum = minimum_window_size(area.size());
            if self.window_min_size != Some(minimum) {
                self.window_min_size = Some(minimum);
                ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(minimum));
            }
        }

        if self.init_frames < 2 {
            self.startup_frame_count = self.startup_frame_count.saturating_add(1);
            if let Some(area) = work_area {
                if self.init_frames == 0 {
                    let os_target = startup_window_size(area.size());
                    let center_pos = area.center() - os_target / 2.;

                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(os_target));
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(center_pos));

                    self.init_frames = 1;
                    ctx.request_repaint();
                } else if self.init_frames == 1 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    self.init_frames = 2;
                    ctx.request_repaint();
                }
            } else if self.startup_frame_count > 5 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                self.init_frames = 2;
                ctx.request_repaint();
            } else {
                ctx.request_repaint();
            }
        }
    }

    pub(super) fn check_minimum(&mut self, visual_size: egui::Vec2, current_time: f64) {
        if self.ignore_min_size_toast_frames > 0 {
            self.ignore_min_size_toast_frames -= 1;
        } else {
            let minimum = self
                .window_min_size
                .map_or(egui::vec2(MIN_VISUAL_WIDTH, MIN_VISUAL_HEIGHT), |size| {
                    size - egui::Vec2::splat(2. * SHADOW_MARGIN)
                });
            let hit_x = visual_size.x <= minimum.x + 1.0;
            let hit_y = visual_size.y <= minimum.y + 1.0;

            let mut just_hit_x = false;
            let mut just_hit_y = false;

            if hit_x && !self.window_min_x_toast_shown {
                self.window_min_x_toast_shown = true;
                just_hit_x = true;
            } else if visual_size.x > minimum.x + 5.0 {
                self.window_min_x_toast_shown = false;
            }

            if hit_y && !self.window_min_y_toast_shown {
                self.window_min_y_toast_shown = true;
                just_hit_y = true;
            } else if visual_size.y > minimum.y + 5.0 {
                self.window_min_y_toast_shown = false;
            }

            let min_size_text = if just_hit_x && just_hit_y {
                Some(tr!(window.min_size))
            } else if just_hit_x {
                Some(tr!(window.min_width))
            } else if just_hit_y {
                Some(tr!(window.min_height))
            } else {
                None
            };
            if let Some(text) = min_size_text {
                self.notify(text.to_string(), false, current_time);
            }
        }
    }
}
fn minimum_window_size(work_area: egui::Vec2) -> egui::Vec2 {
    (egui::vec2(MIN_VISUAL_WIDTH, MIN_VISUAL_HEIGHT) + egui::Vec2::splat(2. * SHADOW_MARGIN))
        .min(work_area)
}

fn startup_window_size(work_area: egui::Vec2) -> egui::Vec2 {
    let shadow = egui::Vec2::splat(SHADOW_MARGIN * 2.);
    let available = (work_area - shadow).max(egui::Vec2::ZERO);
    // 80 x 50 is the smallest 16:10 step with both dimensions in tens.
    let step = egui::vec2(80., 50.);
    let width = (work_area.x * 0.5)
        .max(DEFAULT_VISUAL_SIZE.x)
        .min(available.x);
    let steps = (width / step.x).min(available.y / step.y).floor();
    (step * steps + shadow)
        .max(minimum_window_size(work_area))
        .min(work_area)
}

fn window_work_area(frame: &eframe::Frame, ctx: &egui::Context) -> Option<egui::Rect> {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        };
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(handle) = frame.window_handle() {
            if let RawWindowHandle::Win32(handle) = handle.as_raw() {
                let mut info = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let ok = unsafe {
                    let monitor = MonitorFromWindow(
                        HWND(handle.hwnd.get() as *mut _),
                        MONITOR_DEFAULTTONEAREST,
                    );
                    GetMonitorInfoW(monitor, &mut info).as_bool()
                };
                if ok {
                    let r = info.rcWork;
                    let scale = ctx.pixels_per_point();
                    return Some(egui::Rect::from_min_max(
                        egui::pos2(r.left as f32 / scale, r.top as f32 / scale),
                        egui::pos2(r.right as f32 / scale, r.bottom as f32 / scale),
                    ));
                }
            }
        }
    }
    #[cfg(not(windows))]
    let _ = frame;
    ctx.input(|i| i.viewport().monitor_size)
        .map(|size| egui::Rect::from_min_size(egui::Pos2::ZERO, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_respects_available_desktop_and_minimum_size() {
        for (width, height) in [
            (640., 480.),
            (1280., 720.),
            (1920., 1080.),
            (3840., 2160.),
            (1080., 1920.),
        ] {
            let area = egui::vec2(width, height);
            let minimum = minimum_window_size(area);
            let startup = startup_window_size(area);
            assert_eq!(minimum, egui::vec2(832., 592.).min(area));
            assert_eq!(startup.min(area), startup);
            assert_eq!(startup.max(minimum), startup);
        }
    }

    #[test]
    fn startup_uses_round_visual_sizes_after_desktop_scaling() {
        let shadow = egui::Vec2::splat(2. * SHADOW_MARGIN);
        for (width, height, scale, expected) in [
            (1920., 1032., 1., egui::vec2(1280., 800.)),
            (3840., 2064., 2., egui::vec2(1280., 800.)),
            (3840., 2112., 1., egui::vec2(1920., 1200.)),
            (1920., 1020., 1.25, egui::vec2(1200., 750.)),
            (1280., 672., 1., egui::vec2(960., 600.)),
            (1080., 1872., 1., egui::vec2(1040., 650.)),
        ] {
            let area = egui::vec2(width, height) / scale;
            assert_eq!(startup_window_size(area) - shadow, expected, "{area:?}");
        }
    }
}
