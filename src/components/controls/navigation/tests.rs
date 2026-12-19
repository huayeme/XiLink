use super::*;
use egui::{pos2, vec2, Event, Modifiers};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Page(&'static str);

impl NavigationPage for Page {
    const ALL: &'static [Self] = &[Self("General"), Self("Serial"), Self("Files")];
    fn label(self) -> &'static str {
        self.0
    }
    fn icon(self) -> Icon {
        Icon::Settings
    }
}

#[test]
fn compact_tabs_stay_clickable_while_the_body_scrolls() {
    let ctx = egui::Context::default();
    let theme = ThemeConfig::default();
    let mut current = Page::ALL[0];
    let mut frame = |events| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(640., 480.),
            )),
            events,
            ..Default::default()
        };
        let mut top = 0.;
        ctx.run_ui(input, |ui| {
            theme.apply(ui);
            let closed = navigation_dialog(
                ui.ctx(),
                &theme,
                egui::Id::unique("test-dialog"),
                "Settings",
                &mut current,
                |ui, _| {
                    top = ui.cursor().top();
                    ui.add_space(1000.);
                },
            );
            assert!(!closed);
        })
        .textures_delta
        .clear();
        (current, top)
    };
    frame(vec![]);
    let (_, start) = frame(vec![]);
    frame(vec![
        Event::PointerMoved(pos2(320., 250.)),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0., -300.),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        },
    ]);
    assert!(frame(vec![]).1 < start);
    let pos = pos2(250., 100.);
    frame(vec![Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        frame(vec![Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }]);
    }
    assert_eq!(frame(vec![]).0, Page::ALL[1]);
}
