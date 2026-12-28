use super::*;

fn layout() -> ThreePanelLayout {
    ThreePanelLayout::new(PanelConfig {
        sidebar_ratio: 0.25,
        bottom_ratio: 0.2,
        min_sidebar: 228.,
        max_sidebar: 360.,
        min_content: 280.,
        min_bottom: 100.,
        max_sidebar_ratio: 0.35,
        max_bottom_ratio: 0.7,
        min_bottom_ratio_cap: 0.4,
    })
    .with_right(RightPanelConfig {
        ratio: 0.24,
        min: 248.,
        max: 400.,
        max_ratio: 0.36,
    })
}

#[test]
fn resizing_preserves_gaps_and_panel_bounds_at_small_and_large_sizes() {
    let layout = layout();
    for size in [
        vec2(420., 240.),
        vec2(800., 560.),
        vec2(1280., 800.),
        vec2(3840., 2160.),
    ] {
        let outer = Rect::from_min_size(pos2(16., 48.), size);
        let r = layout.compute(outer, 12.);
        assert!(r.sidebar.is_positive() && r.top.is_positive() && r.bottom.is_positive());
        assert_eq!(r.sidebar.height(), size.y);
        assert_eq!(r.top.left(), r.bottom.left());
        assert!((r.bottom.bottom() - outer.bottom()).abs() < 0.01);
        assert!((r.bottom.right() - outer.right()).abs() < 0.01);
        assert!((r.top.left() - r.sidebar.right() - 12.).abs() < 0.01);
        assert!((r.bottom.top() - r.top.bottom() - 12.).abs() < 0.01);
        if size.x >= 800. {
            assert!((228.0..=360.0).contains(&r.sidebar.width()));
            assert!(r.top.width() >= 280.);
            assert!(r.bottom.height() >= 100.);
        }
        let with_right = layout.compute_with_right(outer, 12., true);
        let right = with_right.right.expect("right panel rect");
        assert!(
            with_right.sidebar.is_positive() && with_right.top.is_positive() && right.is_positive()
        );
        assert_eq!(right.height(), size.y);
        assert!((right.right() - outer.right()).abs() < 0.01);
        assert!((right.left() - with_right.top.right() - 12.).abs() < 0.01);
        if size.x >= 1200. {
            assert!((248.0..=400.0).contains(&right.width()));
            assert!(with_right.top.width() >= 280.);
        }
    }
}

#[test]
fn splitter_drags_clamp_in_both_directions_and_only_notify_once_per_limit() {
    for (side, movement, expected) in [
        (Side::Left, vec2(-240., 0.), PanelLimit::SidebarMin),
        (Side::Left, vec2(400., 0.), PanelLimit::SidebarMax),
        (Side::Right, vec2(260., 0.), PanelLimit::RightMin),
        (Side::Right, vec2(-420., 0.), PanelLimit::RightMax),
        (Side::Bottom, vec2(0., 130.), PanelLimit::BottomMin),
        (Side::Bottom, vec2(0., -460.), PanelLimit::TopMin),
    ] {
        let ctx = egui::Context::default();
        let mut layout = layout();
        let area = Rect::from_min_size(egui::Pos2::ZERO, vec2(1280., 800.));
        let right_open = matches!(side, Side::Right);
        let rects = layout.compute_with_right(area, 12., right_open);
        let split = match side {
            Side::Left => rects.sidebar_split,
            Side::Right => rects.right_split.unwrap(),
            Side::Bottom => rects.bottom_split,
        };
        let start = split.grip.center();
        let mut frame = |events| {
            let mut limit = None;
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(area),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let r = layout.compute_with_right(area, 12., right_open);
                    limit = layout.handle_splitters_with_right(
                        ui,
                        &r,
                        "side",
                        "bottom",
                        right_open.then_some("right"),
                    );
                },
            )
            .textures_delta
            .clear();
            limit
        };
        frame(vec![]);
        frame(vec![
            egui::Event::PointerMoved(start),
            egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        let to_limit = frame(vec![egui::Event::PointerMoved(start + movement)]);
        assert_eq!(to_limit.as_ref(), Some(&expected));
        assert!(frame(vec![egui::Event::PointerMoved(start + movement * 1.01)]).is_none());
        let after = layout.compute_with_right(area, 12., right_open);
        let size = match side {
            Side::Left => after.sidebar.width(),
            Side::Right => after.right.unwrap().width(),
            Side::Bottom => after.bottom.height(),
        };
        let target = match expected {
            PanelLimit::SidebarMin | PanelLimit::RightMin | PanelLimit::BottomMin => split.min,
            PanelLimit::SidebarMax | PanelLimit::RightMax | PanelLimit::TopMin => split.max,
        };
        assert!((target - size).abs() < 0.01);
    }
}
