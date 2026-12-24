use super::*;
use crate::Icon;
use egui::{pos2, vec2, Event, Pos2, RawInput, Rect, ViewportCommand};

fn screen() -> Rect {
    Rect::from_min_size(Pos2::ZERO, vec2(1024., 720.))
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn frame(
    ctx: &egui::Context,
    window: &mut Window,
    events: Vec<Event>,
    maximized: bool,
) -> Vec<ViewportCommand> {
    let mut input = RawInput {
        screen_rect: Some(screen()),
        events,
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .maximized = Some(maximized);
    let mut output = ctx.run_ui(input, |ui| {
        let title = TitleBar {
            name: "XiLink",
            icon: Icon::Wave,
            action: Icon::Settings,
            action_label: "Settings",
            badge: false,
            active: false,
        };
        window.show(ui, &ThemeConfig::default(), true, title, |_, _| {});
    });
    output.textures_delta.clear();
    output
        .viewport_output
        .remove(&egui::ViewportId::ROOT)
        .unwrap()
        .commands
}

#[test]
fn caption_buttons_request_the_expected_os_actions() {
    for (index, maximized, expected) in [
        (0, false, ViewportCommand::Close),
        (1, false, ViewportCommand::Maximized(true)),
        (1, true, ViewportCommand::Maximized(false)),
        (2, false, ViewportCommand::Minimized(true)),
    ] {
        let ctx = egui::Context::default();
        let mut window = Window {
            init_frames: 2,
            ..Default::default()
        };
        let bounds = screen().shrink(if maximized { 0. } else { SHADOW_MARGIN });
        let height = ThemeConfig::default().title_bar_height as f32;
        let pos = bounds.right_top() + vec2(-height * (0.5 + 0.68 * index as f32), height * 0.5);
        frame(&ctx, &mut window, vec![], maximized);
        let commands = frame(
            &ctx,
            &mut window,
            vec![
                Event::PointerMoved(pos),
                button(pos, true),
                button(pos, false),
            ],
            maximized,
        );
        assert!(
            commands.contains(&expected),
            "{commands:?} expected {expected:?}"
        );
    }
}

#[test]
fn edge_and_title_drag_request_distinct_operations_and_maximized_edges_are_inactive() {
    for (start, delta, maximized, expected) in [
        (
            pos2(20., 300.),
            vec2(-2., 14.),
            false,
            Some(ViewportCommand::BeginResize(egui::ResizeDirection::West)),
        ),
        (
            pos2(300., 40.),
            vec2(24., 12.),
            false,
            Some(ViewportCommand::StartDrag),
        ),
        (pos2(2., 300.), vec2(0., 14.), true, None),
    ] {
        let ctx = egui::Context::default();
        let mut window = Window {
            init_frames: 2,
            ..Default::default()
        };
        frame(&ctx, &mut window, vec![], maximized);
        frame(
            &ctx,
            &mut window,
            vec![Event::PointerMoved(start), button(start, true)],
            maximized,
        );
        let commands = frame(
            &ctx,
            &mut window,
            vec![Event::PointerMoved(start + delta)],
            maximized,
        );
        if let Some(expected) = expected {
            assert!(
                commands.contains(&expected),
                "{commands:?} expected {expected:?}"
            );
        } else {
            assert!(!commands
                .iter()
                .any(|c| matches!(c, ViewportCommand::BeginResize(_))));
        }
    }
}

#[test]
fn dragging_fades_text_without_copying_its_layout() {
    let ctx = egui::Context::default();
    let mut original = None;
    let mut output = ctx.run_ui(Default::default(), |ui| {
        let content = WindowContent {
            rect: screen(),
            outer: screen(),
            radius: 0,
            opacity: 0.5,
            overlay: egui::Color32::BLACK,
            action_active: false,
        };
        let color = egui::Color32::WHITE;
        let galley =
            ui.painter()
                .layout_no_wrap("01 AB ".repeat(2000), egui::FontId::default(), color);
        original = Some(galley.clone());
        content.region(ui, screen(), true, |ui| {
            ui.painter().galley(pos2(10., 10.), galley, color);
        });
        ui.painter().rect_filled(screen(), 0., color);
    });
    output.textures_delta.clear();
    let text = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(text) => Some(text),
            _ => None,
        })
        .unwrap();
    assert!(std::sync::Arc::ptr_eq(&text.galley, &original.unwrap()));
    assert_eq!(text.opacity_factor, 0.5);
    assert!(matches!(&output.shapes.last().unwrap().shape,
        egui::Shape::Rect(r) if r.fill == egui::Color32::WHITE));
}

#[test]
fn only_enabled_drag_changes_opacity_in_both_themes() {
    for appearance in [Appearance::Light, Appearance::Dark] {
        for (alt, drag, enabled, expected) in [
            (true, false, false, 1.),
            (true, false, true, 1.),
            (true, true, false, 1.),
            (false, true, true, 0.),
            (false, true, false, 1.),
        ] {
            let theme = ThemeConfig::for_appearance(appearance);
            let ctx = egui::Context::default();
            let mut window = Window {
                init_frames: 2,
                ..Default::default()
            };
            let mut opacity = Vec::new();
            for i in 0..30 {
                let active = (1..15).contains(&i);
                window.is_dragging_window = active && drag;
                let mut input = RawInput {
                    screen_rect: Some(screen()),
                    time: Some(i as f64 * 0.05),
                    ..Default::default()
                };
                input.events.push(Event::ModifiersChanged(egui::Modifiers {
                    alt: alt && active,
                    ..Default::default()
                }));
                let mut value = None;
                ctx.run_ui(input, |ui| {
                    let title = TitleBar {
                        name: "XiLink",
                        icon: Icon::Wave,
                        action: Icon::Settings,
                        action_label: "Settings",
                        badge: false,
                        active: false,
                    };
                    window.show(ui, &theme, enabled, title, |ui, content| {
                        assert!(content.rect.is_positive());
                        content.region(ui, content.rect, true, |ui| value = Some(ui.opacity()));
                    });
                })
                .textures_delta
                .clear();
                opacity.push(value.unwrap());
            }
            assert_eq!(opacity[0], 1.);
            assert_eq!(opacity[14], expected);
            assert_eq!(opacity[29], 1.);
        }
    }
}
