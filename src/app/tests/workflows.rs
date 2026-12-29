use super::*;
use egui::accesskit::{Role, Toggled};
use std::time::{Duration, Instant};
use xilink_i18n::tr;

fn saved_config(path: &std::path::Path) -> Option<config::AppConfig> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

struct Session {
    app: MyApp,
    screen: TestUi,
    frame: eframe::Frame,
}

impl Session {
    fn start(root: &TestDir) -> Self {
        let (tx, rx) = NoticeInbox::new();
        let mut app = MyApp::from_config(tx, rx, config::open_at(root.0.join("xilink.json")));
        app.terminal.select_mock_port();
        app.settings = SettingsModule::with_mock_default_path(root.0.join("data"));
        let mut session = Self {
            app,
            screen: TestUi::new(),
            frame: eframe::Frame::_new_kittest(),
        };
        session.wait_for("startup", |s| s.node(tr!(port.open)).is_some());
        session
    }

    fn render(&mut self, events: Vec<egui::Event>) {
        self.screen.frame(events, |ui| {
            self.app.logic(ui.ctx(), &mut self.frame);
            self.app.ui(ui, &mut self.frame);
        });
    }

    fn hover_status(&mut self, label: &str) {
        let rect = self.screen.bounds(label);
        self.render(vec![egui::Event::PointerMoved(egui::pos2(
            ((rect.x0 + rect.x1) / 2.) as f32,
            ((rect.y0 + rect.y1) / 2.) as f32,
        ))]);
    }

    fn resize(&mut self, width: f32, height: f32) {
        self.screen.resize(egui::vec2(width, height));
        self.render(vec![]);
        self.render(vec![]);
    }

    fn drag_splitter(
        &mut self,
        name: &str,
        offsets: impl IntoIterator<Item = egui::Vec2>,
        mut check: impl FnMut(&TestUi),
    ) {
        use egui::{Event, Modifiers, PointerButton};
        let split = self.screen.bounds(name);
        let start = egui::pos2(
            (split.x0 + split.x1) as f32 / 2.,
            (split.y0 + split.y1) as f32 / 2.,
        );
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let mut pos = start;
        self.render(vec![Event::PointerMoved(pos), button(pos, true)]);
        for offset in offsets {
            pos = start + offset;
            self.render(vec![Event::PointerMoved(pos)]);
            // The splitter schedules the new panel geometry for the next frame.
            self.render(vec![]);
            check(&self.screen);
        }
        self.render(vec![button(pos, false)]);
        check(&self.screen);
    }

    fn wait_for(&mut self, what: &str, ready: impl Fn(&TestUi) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            self.render(vec![]);
            if ready(&self.screen) {
                return;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn click(&mut self, label: &str) {
        self.click_nth(label, 0);
        if label == close_settings() {
            self.wait_for("settings closed", |s| s.node(&close_settings()).is_none());
        }
    }

    fn click_nth(&mut self, label: &str, index: usize) {
        self.render(vec![self.screen.click_nth(label, index)]);
        self.render(vec![]);
    }

    fn edit(&mut self, old: &str, new: &str) {
        self.render(vec![self.screen.replace(old, new)]);
        self.render(vec![]);
    }

    fn assert_field(&self, value: &str) {
        assert!(
            self.screen.nodes().any(|node| {
                !node.is_disabled() && node.role() == Role::TextInput && node.value() == Some(value)
            }),
            "missing editable value {value:?}"
        );
    }

    fn send_button(&self) -> &egui::accesskit::Node {
        self.screen
            .nodes()
            .find(|node| node.role() == Role::Button && node.label() == Some(tr!(draft.send)))
            .expect("missing send button")
    }

    fn assert_send_enabled(&self, enabled: bool) {
        assert_eq!(!self.send_button().is_disabled(), enabled);
    }

    fn open_capture_page(&mut self) {
        self.click(tr!(settings.title));
        self.click(tr!(settings.capture));
    }

    fn assert_preferences(&self, expected: SerialPreferences) {
        for (name, index, value) in [
            (tr!(settings.timestamp), 0, expected.show_timestamp),
            (tr!(settings.auto_scroll), 0, expected.auto_scroll),
            (tr!(settings.append_crlf), 0, expected.append_crlf),
            (
                tr!(settings.hex),
                0,
                expected.receive_format == DisplayMode::Hex,
            ),
            (
                tr!(settings.hex),
                1,
                expected.send_format == DisplayMode::Hex,
            ),
        ] {
            let actual = self.screen.control(name, index).toggled();
            assert_eq!(actual, Some(Toggled::from(value)), "{name} #{index}");
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.app.on_exit(None);
    }
}

// AccessKit exposes a TextRun with the same value inside each field.
fn input_bounds(ui: &TestUi, value: &str) -> egui::accesskit::Rect {
    ui.nodes()
        .find(|n| n.role() == Role::TextInput && n.value() == Some(value))
        .and_then(|n| n.bounds())
        .unwrap_or_else(|| panic!("missing input {value:?}"))
}

#[test]
fn runtime_log_switch_takes_effect_immediately_and_survives_restart() {
    let root = TestDir::new();
    let logs = root.0.join("logs");
    let config = root.0.join("xilink.json");
    for was_enabled in [false, true] {
        let folder = logs.clone();
        let (log, subscriber) = RuntimeLog::new(move || {
            fs::create_dir_all(&folder)?;
            Ok(folder.clone())
        });
        tracing::subscriber::with_default(subscriber, || {
            let mut session = Session::start(&root);
            session.app.attach_runtime_log(log);
            session.click(tr!(settings.title));
            assert_eq!(session.app.config.get().runtime_log_enabled, was_enabled);
            assert_eq!(logs.exists(), was_enabled);
            if was_enabled {
                tracing::info!("enabled-on-restart");
            }
            session.click(tr!(settings.runtime_log));
            assert_eq!(session.app.config.get().runtime_log_enabled, !was_enabled);
            assert!(!session.app.config.get().capture_preferences.readable);
            if was_enabled {
                tracing::info!("disabled-again");
            } else {
                tracing::info!("enabled-in-settings");
            }
        });
        assert_eq!(
            saved_config(&config).unwrap().runtime_log_enabled,
            !was_enabled
        );
    }
    let files: Vec<_> = fs::read_dir(logs)
        .unwrap()
        .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
        .collect();
    assert_eq!(files.len(), 2);
    assert!(files.iter().any(|s| s.contains("enabled-in-settings")));
    assert!(files.iter().any(|s| s.contains("enabled-on-restart")));
    assert!(files.iter().all(|s| !s.contains("disabled-again")));
    assert!(!root.0.join("data").exists());
}

#[test]
fn cannot_enable_logging_when_the_directory_is_unavailable() {
    let root = TestDir::new();
    let (log, subscriber) = RuntimeLog::new(|| Err(std::io::ErrorKind::PermissionDenied.into()));
    tracing::subscriber::with_default(subscriber, || {
        let mut session = Session::start(&root);
        session.app.attach_runtime_log(log);
        session.click(tr!(settings.title));
        session.click(tr!(settings.runtime_log));
        assert!(!session.app.config.get().runtime_log_enabled);
        assert!(!root.0.join("logs").exists());
        let message = tr!(log.write_failed, error = "");
        session.wait_for("logging error", |screen| {
            screen
                .nodes()
                .any(|node| node.value().is_some_and(|text| text.contains(&message)))
        });
    });
}

#[test]
fn large_counters_and_rates_fit_the_narrowest_sidebar() {
    let screen = egui::Context::default();
    Window::setup(
        &eframe::CreationContext::_new_kittest(screen.clone()),
        Some(include_bytes!("../../static/HarmonyOS.ttf")),
    );
    let theme = ThemeConfig::default();
    let mut output = screen.run_ui(Default::default(), |ui| {
        theme.apply(ui);
        ui.set_width(178.);
        let row = || controls::TransferRow {
            total: "999.99 MB".into(),
            exact_total: "999990000 B".into(),
            rate: "999.99 MB/s".into(),
            exact_rate: "999990000 B/s".into(),
        };
        controls::transfer_stats(ui, &theme, [row(), row()]);
    });
    output.textures_delta.clear();
    let mut count = 0;
    for shape in output.shapes {
        if let egui::Shape::Text(text) = shape.shape {
            if text.galley.job.text.starts_with("999.") {
                assert!(!text.galley.elided, "{}", text.galley.job.text);
                count += 1;
            }
        }
    }
    assert_eq!(count, 4);
}

#[test]
fn spacing_between_controls_in_status_bar_tracks_the_displayed_values() {
    let mut screen = TestUi::new();
    screen.use_app_font();
    let theme = ThemeConfig::default();
    let bar = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(776., 42.));
    for (cpu, memory) in [
        ("0.0%", "116.0 MB"),
        ("9.9%", "38.6 MB"),
        ("10.0%", "1024.0 MB"),
        ("100.0%", "12288.0 MB"),
        ("—", "—"),
    ] {
        screen.frame(vec![], |ui| {
            theme.apply(ui);
            controls::status(ui, &theme, bar, "00:18:42", cpu, memory, None);
        });
        let processor = screen.bounds(tr!(status.cpu));
        let ram = screen.bounds(tr!(status.memory));
        let clock = screen.bounds(tr!(status.duration));
        assert_eq!(ram.x0 - processor.x1, 16. + 1. + 16., "{cpu} {memory}");
        assert_eq!(f64::from(bar.right()) - ram.x1, 1. + 16., "{memory}");
        assert_eq!(clock.x0 - f64::from(bar.left()), 1. + 16.);
    }
}

#[test]
fn spacing_between_controls_in_the_terminal() {
    let root = TestDir::new();
    let mut s = Session::start(&root);
    s.screen.use_app_font();
    for width in [1312., 832.] {
        s.resize(width, 832.);
        let ui = &s.screen;
        let fields = [
            ui.bounds("mock"),
            input_bounds(ui, "115200"),
            ui.bounds("8"),
            ui.bounds(tr!(port.none)),
            ui.bounds("1"),
            ui.bounds(tr!(port.flow_none)),
            ui.bounds(tr!(port.dtr)),
            ui.bounds(tr!(port.open)),
        ];
        for pair in fields.windows(2) {
            assert_eq!(pair[1].y0 - pair[0].y1, 8., "{pair:?}");
        }
        assert_eq!(ui.bounds(tr!(port.refresh)).x0 - fields[0].x1, 8.);
        let dtr = ui.bounds(tr!(port.dtr));
        let rts = ui.bounds(tr!(port.rts));
        let open = ui.bounds(tr!(port.open));
        assert_eq!((dtr.y0, dtr.y1), (rts.y0, rts.y1));
        assert_eq!((dtr.x0, rts.x1), (open.x0, open.x1));
        assert_eq!(rts.x0 - dtr.x1, 8.);
        assert_eq!(
            ui.bounds(tr!(settings.auto_scroll)).y0 - ui.bounds(tr!(settings.timestamp)).y1,
            8.
        );
        let tools = [
            tr!(records.pause),
            tr!(records.nothing_to_copy),
            tr!(records.clear),
        ]
        .map(|name| ui.bounds(name));
        for pair in tools.windows(2) {
            assert_eq!(pair[1].x0 - pair[0].x1, 8.);
        }
        let split = ui.bounds(tr!(layout.resize_sidebar));
        // Measure from the title row, not the shorter text inside it.
        let title_bottom = split.y0 + 1. + 12. + 32.;
        assert_eq!(fields[0].y0 - title_bottom, 8. + 1. + 8.);
        let sent = ui
            .nodes()
            .find(|n| n.role() == Role::Label && n.label().or(n.value()) == Some(tr!(stats.sent)))
            .unwrap()
            .bounds()
            .unwrap();
        // Keep the last metric above the panel border, padding and scroll margin.
        assert!(split.y1 - sent.y1 >= 1. + 12. + 4., "{sent:?} {fields:?}");
        let bottom = ui.bounds(tr!(layout.resize_draft));
        assert_eq!(split.width(), 12.);
        assert_eq!(bottom.height(), 12.);
        let duration = ui.bounds(tr!(status.duration));
        let cpu = ui.bounds(tr!(status.cpu));
        let memory = ui.bounds(tr!(status.memory));
        assert_eq!(duration.y0 - split.y1, 12.);
        assert_eq!(duration.height(), 42.);
        assert!(duration.x1 < cpu.x0 && cpu.x1 < memory.x0);
        assert_eq!(duration.y0, cpu.y0);
        assert_eq!(duration.y0, memory.y0);
        let rates = ui
            .nodes()
            .filter(|n| n.role() == Role::Label && n.value() == Some("0 B/s"))
            .map(|n| n.bounds().unwrap())
            .collect::<Vec<_>>();
        let totals = ui
            .nodes()
            .filter(|n| n.role() == Role::Label && n.value() == Some("0 B"))
            .map(|n| n.bounds().unwrap())
            .collect::<Vec<_>>();
        assert_eq!((totals.len(), rates.len()), (2, 2));
        for total in &totals {
            let rate = rates
                .iter()
                .find(|r| r.y0 == total.y0)
                .expect("rate on the same row as total");
            assert!(total.x1 + 8. <= rate.x0 && rate.x1 <= split.x0);
        }
        let send = s.send_button().bounds().unwrap();
        assert_eq!(send.x0, tools[0].x0);
        assert_eq!(send.x1, tools[2].x1);
        let headers = [(tr!(records.title), tools[0]), (tr!(draft.title), send)];
        for (i, (name, action)) in headers.into_iter().enumerate() {
            assert_eq!(ui.bounds(name).x0 - split.x1, 1. + 16.);
            let text = ui.control(tr!(settings.utf8), i).bounds().unwrap();
            let format = ui.control(tr!(settings.hex), i).bounds().unwrap();
            assert_eq!(text.x1, format.x0);
            // Two points inside the segmented control, then two gaps and a divider.
            assert_eq!(action.x0 - format.x1, 2. + 8. + 1. + 8.);
        }
    }
}

#[test]
fn serial_settings_scroll_only_when_the_window_is_too_short() {
    let root = TestDir::new();
    let mut s = Session::start(&root);
    s.screen.use_app_font();
    // Include the 16-point shadow on each side of the visible window.
    for (height, expected) in [(800., false), (720., true), (800., false)] {
        s.resize(1280. + 32., height + 32.);
        // Let the scrollbar finish animating after the resize.
        s.wait_for(&format!("sidebar scrollbar at height {height}"), |ui| {
            let sidebar_right = ui.bounds(tr!(layout.resize_sidebar)).x0;
            ui.nodes().any(|node| {
                node.role() == Role::ScrollBar
                    && node.bounds().is_some_and(|rect| rect.x1 <= sidebar_right)
            }) == expected
        });
    }
}

#[test]
fn hardware_flow_owns_rts_without_changing_the_manual_choice() {
    let root = TestDir::new();
    let mut s = Session::start(&root);
    s.screen.use_app_font();
    s.resize(832., 592.);
    let dtr = tr!(port.dtr);
    let rts = tr!(port.rts);
    let none = tr!(port.flow_none);
    let hardware = tr!(port.flow_hardware);
    let software = tr!(port.flow_software);
    let toggle = |s: &Session, name| s.screen.node(name).unwrap().toggled();
    let open = s.screen.bounds(tr!(port.open));
    assert!(open.y1 < s.screen.bounds(tr!(layout.resize_sidebar)).y1);
    let rts_position = s.screen.bounds(rts);
    assert_eq!(toggle(&s, dtr), Some(Toggled::False));
    assert_eq!(toggle(&s, rts), Some(Toggled::False));
    s.click(rts);
    s.click(none);
    s.click(hardware);
    assert!(s.screen.node(software).is_none());
    let automatic = s.screen.bounds(tr!(port.automatic));
    assert_eq!(s.screen.bounds(tr!(port.open)), open);
    assert_eq!(automatic.x1, rts_position.x1);
    assert!(automatic.x0 - s.screen.bounds(rts).x1 >= 8.);
    assert_eq!(toggle(&s, rts), None);
    s.click(dtr);
    assert_eq!(toggle(&s, dtr), Some(Toggled::True));
    s.click(tr!(port.open));
    s.wait_for("hardware flow connection", |ui| ui.node("ready").is_some());
    for name in [hardware, dtr] {
        assert!(s.screen.node(name).unwrap().is_disabled());
    }
    assert!(s.screen.node(tr!(port.automatic)).is_some());
    s.click(tr!(port.close));
    s.wait_for("reconfigure serial lines", |ui| {
        ui.node(tr!(port.open)).is_some()
    });
    s.click(hardware);
    s.click(software);
    assert!(s.screen.node(tr!(port.automatic)).is_none());
    assert_eq!(toggle(&s, rts), Some(Toggled::True));
    s.click(rts);
    s.click(software);
    s.click(hardware);
    s.click(hardware);
    s.click(none);
    assert_eq!(toggle(&s, rts), Some(Toggled::False));
    assert_eq!(toggle(&s, dtr), Some(Toggled::True));
    drop(s);
    assert!(!root.0.join("xilink.json").exists());
}

#[test]
fn about_keeps_the_badge_and_aligns_update_actions_in_both_themes() {
    let root = TestDir::new();
    let mut s = Session::start(&root);
    s.screen.use_app_font();
    s.resize(1312., 832.);
    s.app.settings = SettingsModule::with_updates(Updates::sample(
        false,
        vec!["one".into(), "two".into(), "three".into()],
    ));
    s.render(vec![]);
    assert!(s.screen.node(tr!(update.title)).is_none());
    assert!(s.app.settings.update_available());
    s.click(tr!(settings.title));
    s.click(tr!(settings.about));
    for theme in [Appearance::Light, Appearance::Dark] {
        s.app.config.apply(Change::Appearance(theme));
        s.render(vec![]);
        assert!(s.screen.node(tr!(update.available)).is_some());
        assert!(s.screen.node("0.0.2").is_some());
        let check = s.screen.bounds(tr!(update.check));
        let action = s.screen.bounds(tr!(update.download));
        assert_eq!(check.width(), 116.);
        assert_eq!(check.height(), 32.);
        assert_eq!(check.x0, action.x0);
        assert_eq!(check.x1, action.x1);
        assert_eq!(check.height(), action.height());
        assert!(action.y1 <= 638.);
        assert_eq!(s.screen.bounds("two").y0 - s.screen.bounds("one").y1, 8.);
        assert!(s.app.settings.update_available());
    }
    s.click(&close_settings());
    assert!(s.app.settings.update_available());
    s.app.settings = SettingsModule::with_updates(Updates::sample(true, vec!["change".into()]));
    s.render(vec![]);
    s.click(tr!(settings.title));
    s.click(tr!(settings.about));
    assert!(s.screen.node(tr!(update.ready)).is_some());
    assert!(s.screen.node(tr!(update.restart)).unwrap().is_disabled());
    assert!(s.app.settings.update_available());
}

#[test]
fn spacing_between_controls_in_settings() {
    let root = TestDir::new();
    let mut s = Session::start(&root);
    s.screen.use_app_font();
    s.click(tr!(settings.title));
    for width in [1312., 832., 640.] {
        s.resize(width, 832.);
        s.click(tr!(settings.general));
        let ui = &s.screen;
        let first = ui.control(tr!(settings.general), 0).bounds().unwrap();
        let second = ui.control(tr!(settings.capture), 0).bounds().unwrap();
        if width < 792. {
            assert_eq!(second.x0 - first.x1, 8.);
        } else {
            assert_eq!(second.y0 - first.y1, 8.);
        }
        assert_eq!(
            ui.bounds(tr!(settings.dark)).x0 - ui.bounds(tr!(settings.light)).x1,
            12.
        );
        let runtime = ui.control(tr!(settings.runtime_log), 0).bounds().unwrap();
        let drag = ui
            .control(tr!(settings.transparent_drag), 0)
            .bounds()
            .unwrap();
        assert_eq!(runtime.height(), drag.height());
        let packets = input_bounds(ui, "5000");
        assert_eq!(input_bounds(ui, "20000").y0 - packets.y1, 12.);
        s.click(tr!(settings.capture));
        let ui = &s.screen;
        let log = ui.control(tr!(settings.save_log), 0).bounds().unwrap();
        assert_eq!(log.height(), packets.height());
        let size = input_bounds(ui, "64");
        assert_eq!(input_bounds(ui, "30").y0 - size.y1, 12.);
        let path = input_bounds(ui, root.0.join("data").to_str().unwrap());
        let browse = ui.bounds(tr!(settings.browse));
        // A rule with margins, the heading row, then the row gap.
        assert_eq!(path.y0 - log.y1, 16. + 1. + 16. + 24. + 12.);
        assert_eq!(size.y0 - path.y1, path.y0 - log.y1);
        assert_eq!(browse.x0 - path.x1, 8.);
        assert_eq!(ui.bounds(tr!(settings.restore)).x0 - browse.x1, 8.);
    }
}

#[test]
fn dragging_the_sidebar_keeps_the_left_edge_of_its_contents_fixed() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.screen.use_app_font();
    session.resize(1280., 980.);
    let left_edges = |screen: &TestUi| {
        [
            tr!(port.title),
            "115200",
            tr!(port.open),
            tr!(settings.receive),
            tr!(settings.send),
            tr!(stats.title),
        ]
        .map(|name| screen.bounds(name).x0)
    };
    let expected = left_edges(&session.screen);
    let initial = session.screen.bounds(tr!(port.open)).width();
    let mut widths = Vec::new();
    let moves = [-40., -74., -90., -110., -106., -100., -90., 0., 80.];
    session.drag_splitter(
        tr!(layout.resize_sidebar),
        moves.map(|dx| egui::vec2(dx, 0.)),
        |screen| {
            widths.push(screen.bounds(tr!(port.open)).width());
            assert_eq!(left_edges(screen), expected, "widths {widths:?}");
        },
    );
    assert!(widths.iter().any(|&w| w < initial - 70.));
    assert!(widths.iter().any(|&w| w > initial + 35.));
}

#[test]
fn dragging_the_send_splitter_keeps_headers_and_input_anchored_to_their_panels() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.screen.use_app_font();
    session.resize(1312., 592.);
    session.edit("", "AT");
    let offsets = |screen: &TestUi| {
        let top = screen.bounds(tr!(layout.resize_sidebar)).y0;
        let bottom = screen.bounds(tr!(layout.resize_draft)).y1;
        [
            screen.bounds(tr!(records.title)).y0 - top,
            screen.bounds(tr!(draft.title)).y0 - bottom,
            screen.control(tr!(settings.utf8), 1).bounds().unwrap().y0 - bottom,
            screen.bounds("AT").y0 - bottom,
        ]
    };
    let expected = offsets(&session.screen);
    let mut heights = Vec::new();
    let moves = [
        0., -1., -20., -39., -40., -80., -180., -194., -180., -20., 0.,
    ];
    session.drag_splitter(
        tr!(layout.resize_draft),
        moves.map(|dy| egui::vec2(0., dy)),
        |screen| {
            let column = screen.bounds(tr!(layout.resize_sidebar));
            let split = screen.bounds(tr!(layout.resize_draft));
            heights.push((split.y0 - column.y0, column.y1 - split.y1));
            let actual = offsets(screen);
            assert!(
                actual
                    .iter()
                    .zip(expected)
                    .all(|(a, b)| (a - b).abs() < 0.1),
                "split {split:?}, offsets {actual:?}, expected {expected:?}"
            );
        },
    );
    assert!(heights.iter().any(|&(rx, tx)| rx < 140. && tx > 140.));
    assert!(heights.iter().any(|&(rx, tx)| rx > 140. && tx < 140.));
}

#[test]
fn resizing_window_height_keeps_sidebar_rows_in_place() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.screen.use_app_font();
    let rows = |screen: &TestUi| {
        [
            "115200",
            tr!(port.open),
            tr!(settings.receive),
            tr!(settings.send),
            tr!(stats.title),
        ]
        .map(|name| screen.bounds(name).y0 - screen.bounds(tr!(port.title)).y0)
    };
    session.resize(1312., 832.);
    let expected = rows(&session.screen);
    for height in [803., 802., 801., 800., 752., 801., 802., 980.] {
        session.resize(1312., height);
        assert_eq!(rows(&session.screen), expected, "height {height}");
    }
}

#[test]
fn resizing_settings_keeps_the_content_aligned_with_the_navigation() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.screen.use_app_font();
    session.click(tr!(settings.title));
    let offsets = |screen: &TestUi| {
        let nav = screen.control(tr!(settings.general), 0).bounds().unwrap();
        let row = screen
            .control(tr!(settings.transparent_drag), 0)
            .bounds()
            .unwrap();
        [nav.width(), row.x0 - nav.x1]
    };
    session.resize(1312., 960.);
    let expected = offsets(&session.screen);
    for width in [
        1319., 1320., 1463., 1464., 1920., 1464., 1463., 1320., 1319.,
    ] {
        session.resize(width, 960.);
        assert_eq!(offsets(&session.screen), expected, "width {width}");
    }
}

#[test]
fn wide_window_gives_extra_space_to_the_terminal() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    for width in [2560., 3840., 832.] {
        session.screen.resize(egui::vec2(width, 1568.));
        session.render(vec![]);
        let button = session.screen.control(tr!(port.open), 0).bounds().unwrap();
        let baud = session.screen.node("115200").unwrap().bounds().unwrap();
        assert!(button.width() <= 310., "{button:?}");
        assert!(baud.width() <= 250., "{baud:?}");
        assert!(baud.x1 <= button.x1 + 1.);
    }
}

impl Session {
    fn scroll_general_to_history(&mut self) {
        let row = self.screen.bounds(tr!(settings.light));
        self.render(vec![
            egui::Event::PointerMoved(egui::pos2(row.x0 as f32 + 20., row.y0 as f32 + 20.)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0., -600.),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        self.render(vec![]);
    }
}

#[test]
fn general_settings_scroll_to_both_history_fields_without_moving_navigation() {
    for (width, height) in [(1280., 800.), (800., 560.), (700., 560.)] {
        let root = TestDir::new();
        let mut session = Session::start(&root);
        session.screen.use_app_font();
        session.resize(width + 32., height + 32.);
        session.click(tr!(settings.title));
        let nav = session
            .screen
            .control(tr!(settings.general), 0)
            .bounds()
            .unwrap();
        let close = session.screen.bounds(&close_settings());
        let before = input_bounds(&session.screen, "20000");
        session.scroll_general_to_history();
        session.wait_for("both history fields visible", |ui| {
            let packets = input_bounds(ui, "5000");
            let rows = input_bounds(ui, "20000");
            packets.y0 > close.y1
                && rows.y1 < f64::from(height + 32.) - close.y0 + 1.
                && rows.y1 < before.y1
        });
        assert_eq!(
            session
                .screen
                .control(tr!(settings.general), 0)
                .bounds()
                .unwrap(),
            nav
        );
        session.type_field("20000", &["123"]);
        session.click(tr!(settings.capture));
        assert_eq!(session.app.config.get().history.max_rows, 123);
    }
}

#[test]
fn wide_window_keeps_both_appearance_cards_in_proportion() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.click(tr!(settings.title));
    for (size, dialog_height) in [
        (egui::vec2(2560., 1568.), 600.),
        (egui::vec2(1312., 832.), 510.),
        (egui::vec2(832., 592.), 500.),
    ] {
        session.screen.resize(size);
        session.render(vec![]);
        session.render(vec![]);
        let light = session
            .screen
            .control(tr!(settings.light), 0)
            .bounds()
            .unwrap();
        let dark = session
            .screen
            .control(tr!(settings.dark), 0)
            .bounds()
            .unwrap();
        assert!(light.x1 < dark.x0 && (light.width() - dark.width()).abs() < 1.);
        assert!(
            (light.width() - light.height() * 1.6).abs() < 1.,
            "{light:?}"
        );
        let row = session
            .screen
            .control(tr!(settings.transparent_drag), 0)
            .bounds()
            .unwrap();
        assert!((light.x0 - row.x0).abs() < 1. && (dark.x1 - row.x1).abs() < 1.);
        let nav = session
            .screen
            .control(tr!(settings.general), 0)
            .bounds()
            .unwrap();
        assert!(
            (24.0..=44.0).contains(&(row.x0 - nav.x1)),
            "{nav:?} {row:?}"
        );
        assert!(row.width() <= 720.);
        let reset = session
            .screen
            .control(tr!(settings.restore), 0)
            .bounds()
            .unwrap();
        assert!(
            reset.y1 < f64::from((size.y + dialog_height) * 0.5) - 10.,
            "{reset:?}"
        );
    }
}

#[test]
fn wide_window_keeps_the_directory_and_actions_in_one_form_column() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.screen.resize(egui::vec2(2560., 1568.));
    session.open_capture_page();
    let screen = &session.screen;
    let folder = screen
        .node(root.0.join("data").to_str().unwrap())
        .unwrap()
        .bounds()
        .unwrap();
    let browse = screen.control(tr!(settings.browse), 0).bounds().unwrap();
    let row = screen.control(tr!(settings.save_log), 0).bounds().unwrap();
    assert!(folder.width() <= 550., "{folder:?}");
    assert!(row.width() <= 720. && row.x0 <= folder.x0 && browse.x1 <= row.x1);
    assert!(folder.x1 < browse.x0 && folder.y0 < browse.y1 && folder.y1 > browse.y0);
}

#[test]
fn settings_tabs_keep_the_active_page_and_edits_when_the_sidebar_returns() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.click(tr!(settings.title));
    // With the window shadow and margins, 792 is exactly a 720-wide dialog.
    for (width, tabs) in [(792., false), (791., true), (640., true), (1312., false)] {
        session.screen.resize(egui::vec2(width, 620.));
        session.render(vec![]);
        session.render(vec![]);
        let first = session
            .screen
            .control(tr!(settings.general), 0)
            .bounds()
            .unwrap();
        let last = session
            .screen
            .control(tr!(settings.capture), 0)
            .bounds()
            .unwrap();
        if tabs {
            assert!(
                first.x1 < last.x0 && first.y0 == last.y0,
                "{first:?} {last:?}"
            );
            assert_eq!(
                session.screen.control(tr!(settings.capture), 0).role(),
                Role::Tab
            );
        } else {
            assert!(first.y1 < last.y0 && first.x0 == last.x0);
        }
        if width == 791. {
            session.click(tr!(settings.transparent_drag));
            session.click(tr!(settings.capture));
            session.edit("64", "80");
        }
        if width != 792. {
            session.assert_field("80");
        }
    }
    session.click(tr!(settings.general));
    assert_eq!(
        session
            .screen
            .control(tr!(settings.transparent_drag), 0)
            .toggled(),
        Some(Toggled::False)
    );
    session.click(&close_settings());
}

#[test]
fn compact_settings_tabs_are_clear_of_window_notifications() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.screen.resize(egui::vec2(640., 480.));
    session.click(tr!(settings.title));
    session.app.notices.info("test notification");
    session.render(vec![]);
    session.render(vec![]);
    let notice = session
        .screen
        .node("test notification")
        .unwrap()
        .bounds()
        .unwrap();
    let tab = session
        .screen
        .control(tr!(settings.capture), 0)
        .bounds()
        .unwrap();
    assert!(notice.y1 + 13. <= tab.y0, "{notice:?} {tab:?}");
}

#[test]
fn main_edits_reach_disk_before_exit_and_survive_restart() {
    let root = TestDir::new();
    let path = root.0.join("xilink.json");
    let mut session = Session::start(&root);
    session.assert_preferences(SerialPreferences::default());
    for name in [
        tr!(settings.timestamp),
        tr!(settings.auto_scroll),
        tr!(settings.append_crlf),
        tr!(settings.hex),
    ] {
        session.click(name);
    }
    let changed = SerialPreferences {
        receive_format: DisplayMode::Hex,
        send_format: DisplayMode::Ascii,
        show_timestamp: true,
        auto_scroll: false,
        append_crlf: true,
    };
    session.assert_preferences(changed);
    // Exit also saves dirty settings, so read the actual file while the app is running.
    session.wait_for("background save of the last edit", |_| {
        saved_config(&path).is_some_and(|config| config.serial_preferences == changed)
    });
    drop(session);
    let reopened = Session::start(&root);
    reopened.assert_preferences(changed);
}

#[test]
fn tab_reveals_history_limits_and_exit_saves_the_focused_edit() {
    use egui::{Event, Key, Modifiers};
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.screen.use_app_font();
    session.resize(832., 592.);
    session.click(tr!(settings.title));
    let close = session.screen.bounds(&close_settings());
    for value in ["5000", "20000"] {
        for _ in 0..16 {
            session.press_key(Key::Tab, Modifiers::NONE);
            if session.screen.focused().and_then(|n| n.value()) == Some(value) {
                break;
            }
        }
        assert_eq!(
            session.screen.focused().and_then(|n| n.value()),
            Some(value)
        );
        session.wait_for("focused history field inside settings", |ui| {
            let bounds = input_bounds(ui, value);
            bounds.y0 > close.y1 && bounds.y1 < 592. - close.y0 + 1.
        });
    }
    session.press_key(Key::A, Modifiers::COMMAND | Modifiers::CTRL);
    session.render(vec![Event::Text("123".into())]);
    drop(session);
    let reopened = Session::start(&root);
    assert_eq!(reopened.app.config.get().history.max_rows, 123);
}

#[test]
fn history_limits_are_editable_and_survive_restart() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.resize(1680., 1100.);
    session.click(tr!(settings.title));
    session.scroll_general_to_history();
    session.assert_field("5000");
    session.assert_field("20000");
    session.edit("5000", "0");
    session.edit("20000", "4294967295");
    session.assert_field("5000");
    session.assert_field("20000");
    session.edit("5000", "321");
    session.type_field("20000", &["12", "34"]);
    session.click(&close_settings());
    drop(session);
    let mut reopened = Session::start(&root);
    reopened.click(tr!(settings.title));
    reopened.assert_field("321");
    reopened.assert_field("1234");
}

#[test]
fn two_windows_save_independent_preferences_before_exit_and_on_close() {
    let root = TestDir::new();
    let path = root.0.join("xilink.json");
    let mut a = Session::start(&root);
    let mut b = Session::start(&root);
    a.click(tr!(settings.append_crlf));
    a.wait_for("first window save", |_| {
        saved_config(&path).is_some_and(|c| c.serial_preferences.append_crlf)
    });
    b.click(tr!(settings.timestamp));
    b.wait_for("second window save", |_| {
        saved_config(&path).is_some_and(|c| c.serial_preferences.show_timestamp)
    });
    let mut expected = SerialPreferences {
        append_crlf: true,
        show_timestamp: true,
        ..Default::default()
    };
    assert_eq!(saved_config(&path).unwrap().serial_preferences, expected);
    a.render(vec![]);
    a.assert_preferences(SerialPreferences {
        append_crlf: true,
        ..Default::default()
    });
    b.assert_preferences(SerialPreferences {
        show_timestamp: true,
        ..Default::default()
    });
    a.click(tr!(settings.auto_scroll));
    drop(a);
    drop(b);
    expected.auto_scroll = false;
    Session::start(&root).assert_preferences(expected);
}

#[test]
fn paused_controls_describe_the_frozen_records_until_resume() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.click(tr!(port.open));
    session.wait_for("mock input", |s| s.node("ready").is_some());
    session.click(tr!(records.pause));
    // Even an external configuration change must not reformat the frozen snapshot.
    session
        .app
        .config
        .apply(Change::ReceiveFormat(DisplayMode::Hex));
    session.app.config.apply(Change::Timestamp(true));
    session.render(vec![]);
    for name in [tr!(settings.hex), tr!(settings.timestamp)] {
        let frozen = session
            .screen
            .nodes()
            .find(|n| n.label() == Some(name) && n.is_disabled())
            .unwrap();
        assert_eq!(frozen.toggled(), Some(Toggled::False), "{name}");
    }
    assert!(session.screen.node("ready").is_some());
    let prefs = session.app.config.get().serial_preferences;
    assert_eq!(prefs.receive_format, DisplayMode::Hex);
    assert!(prefs.show_timestamp);
    session.click(tr!(records.resume));
    session.assert_preferences(prefs);
    assert!(session.screen.nodes().any(|n| n
        .value()
        .is_some_and(|v| v.starts_with('[') && v.ends_with("72 65 61 64 79 0A"))));
}

#[test]
fn ordered_input_clear_does_not_end_the_paused_format() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.click(tr!(port.open));
    session.wait_for("mock input", |s| s.node("ready").is_some());
    session.click(tr!(records.pause));
    // Even an external configuration change must not reformat the frozen snapshot.
    session
        .app
        .config
        .apply(Change::ReceiveFormat(DisplayMode::Hex));
    session.app.config.apply(Change::Timestamp(true));
    session.render(vec![]);
    session.click(tr!(records.clear));
    assert!(session.screen.node(tr!(records.paused)).is_some());
    for name in [tr!(settings.hex), tr!(settings.timestamp)] {
        let frozen = session
            .screen
            .nodes()
            .find(|n| n.label() == Some(name) && n.is_disabled())
            .unwrap();
        assert_eq!(frozen.toggled(), Some(Toggled::False), "{name}");
    }
    session.click(tr!(records.resume));
    for name in [tr!(settings.hex), tr!(settings.timestamp)] {
        assert_eq!(
            session.screen.control(name, 0).toggled(),
            Some(Toggled::True)
        );
    }
}

#[test]
fn settings_change_a_live_session_and_clear_leaves_the_capture_log_intact() {
    let root = TestDir::new();
    let records = TestDir::new();
    let mut session = Session::start(&root);
    session.open_capture_page();
    let default = root.0.join("data");
    session.edit(default.to_str().unwrap(), records.0.to_str().unwrap());
    session.click(tr!(settings.save_log));
    session.click(&close_settings());
    session.click(tr!(port.open));
    session.wait_for("mock input", |s| s.node("ready").is_some());
    session.click(tr!(settings.title));
    session.click(tr!(settings.save_log));
    assert!(!session.app.config.get().capture_preferences.readable);
    session.click(&close_settings());
    for name in [
        tr!(settings.timestamp),
        tr!(settings.auto_scroll),
        tr!(settings.append_crlf),
        tr!(settings.hex),
    ] {
        session.click(name);
    }
    let mut expected = SerialPreferences {
        receive_format: DisplayMode::Hex,
        send_format: DisplayMode::Ascii,
        show_timestamp: true,
        auto_scroll: false,
        append_crlf: true,
    };
    session.assert_preferences(expected);
    assert!(session.screen.nodes().any(|n| n
        .value()
        .is_some_and(|v| v.starts_with('[') && v.ends_with("72 65 61 64 79 0A"))));
    session.click_nth(tr!(settings.hex), 1);
    expected.send_format = DisplayMode::Hex;
    session.assert_preferences(expected);
    session.edit("", "4142");
    session.click(tr!(draft.send));
    session.wait_for("transmit statistics", |s| {
        s.node(&tr!(stats.byte_count, bytes = 4)).is_some()
    });
    assert!(session
        .screen
        .node(&tr!(stats.byte_count, bytes = 6))
        .is_some());
    session.click(tr!(records.clear));
    let zeroes = session
        .screen
        .nodes()
        .filter(|n| n.role() == Role::Label && n.value() == Some(&tr!(stats.byte_count, bytes = 0)))
        .count();
    assert_eq!(zeroes, 2);
    drop(session);
    let saved = records.recorded_bytes();
    assert_eq!(saved.rx, b"ready\n");
    assert_eq!(saved.tx, b"AB\r\n");
}

#[test]
fn a_bad_directory_is_visible_before_and_after_opening_and_does_not_stop_input() {
    let root = TestDir::new();
    let file = root.0.join("notadir.txt");
    fs::write(&file, b"do not overwrite").unwrap();
    let mut session = Session::start(&root);
    session.open_capture_page();
    let default = root.0.join("data");
    session.edit(default.to_str().unwrap(), file.to_str().unwrap());
    session.click(tr!(settings.save_log));
    session.wait_for("directory warning", |s| {
        s.node(tr!(directory.is_file)).is_some()
    });
    session.edit(
        file.to_str().unwrap(),
        root.0.join("lost").to_str().unwrap(),
    );
    session.click(&close_settings());
    let file = root.0.join("lost");
    fs::write(&file, b"do not overwrite").unwrap();
    session.click(tr!(port.open));
    let has_failure = |screen: &TestUi| {
        screen.nodes().any(|n| {
            n.role() == Role::Label
                && n.value()
                    .is_some_and(|v| v.contains(tr!(directory.is_file)) && v.contains("lost"))
        })
    };
    session.wait_for("capture failure and incoming data", |s| {
        s.node(tr!(status.failed)).is_some()
            && s.node("ready").is_some()
            && s.node(&tr!(stats.byte_count, bytes = 6)).is_some()
    });
    session.click(tr!(records.clear));
    session.wait_for("clear feedback", |s| s.node(tr!(records.cleared)).is_some());
    assert!(!has_failure(&session.screen));
    session.hover_status(tr!(status.failed));
    session.wait_for("failed path in status details", has_failure);
    session.render(vec![egui::Event::PointerGone]);
    session.click(tr!(port.close));
    session.wait_for("disconnect", |s| s.node(tr!(port.open)).is_some());
    let records = TestDir::new();
    session.open_capture_page();
    session.edit(file.to_str().unwrap(), records.0.to_str().unwrap());
    session.click(&close_settings());
    session.click(tr!(port.open));
    session.wait_for("input after correcting the path", |s| {
        s.node("ready").is_some()
    });
    drop(session);
    assert_eq!(fs::read(file).unwrap(), b"do not overwrite");
    assert_eq!(records.recorded_bytes().rx, b"ready\n");
}

#[test]
fn capture_fields_expose_defaults_and_only_persist_valid_edits() {
    let root = TestDir::new();
    let default = root.0.join("data");
    let mut session = Session::start(&root);
    session.open_capture_page();
    session.assert_field(default.to_str().unwrap());
    let custom = root.0.join("custom");
    session.edit(default.to_str().unwrap(), custom.to_str().unwrap());
    session.assert_field(custom.to_str().unwrap());
    session.click(tr!(settings.restore));
    session.assert_field(default.to_str().unwrap());
    session.edit("64", "12");
    session.edit("30", "45");
    session.edit("12", "0");
    assert!(session
        .screen
        .node(&tr!(
            settings.positive_number,
            label = tr!(settings.size_limit)
        ))
        .is_some());
    session.edit("45", "1.5");
    assert!(session
        .screen
        .node(&tr!(
            settings.positive_number,
            label = tr!(settings.duration_limit)
        ))
        .is_some());
    session.click(&close_settings());
    drop(session);
    let config = saved_config(&root.0.join("xilink.json")).unwrap();
    assert!(config.capture_preferences.directory.is_empty());
    let mut reopened = Session::start(&root);
    reopened.open_capture_page();
    reopened.assert_field(default.to_str().unwrap());
    reopened.assert_field("12");
    reopened.assert_field("45");
    assert!(!default.exists() && !custom.exists());
}

#[test]
fn one_byte_over_the_utf8_limit_disables_send_explains_why_and_recovers() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.click(tr!(port.open));
    session.wait_for("mock connection", |s| s.node("ready").is_some());
    let exact = tr!(sample.first).repeat(87_381) + "a";
    assert_eq!(exact.len(), 262_144);
    session.edit("", &exact);
    session.assert_send_enabled(true);
    let over = format!("{exact}b");
    session.edit(&exact, &over);
    session.assert_send_enabled(false);
    assert!(session
        .screen
        .nodes()
        .any(|n| n.role() == Role::Label
            && n.value().is_some_and(|v| v.contains(tr!(draft.utf8_limit)))));
    session.edit(&over, "A");
    session.assert_send_enabled(true);
    session.click(tr!(draft.send));
    session.wait_for("valid send", |s| {
        s.node(&tr!(stats.byte_count, bytes = 1)).is_some()
    });
}

impl Session {
    fn select_field(&mut self, old: &str) {
        self.select_input(Role::TextInput, old);
    }

    fn select_input(&mut self, role: Role, old: &str) {
        use egui::{Event, Key, Modifiers, PointerButton};
        let text = self
            .screen
            .nodes()
            .find(|n| n.role() == role && n.value() == Some(old) && !n.is_disabled())
            .unwrap();
        let r = text.bounds().unwrap();
        let pos = egui::pos2((r.x0 + r.x1) as f32 / 2., (r.y0 + r.y1) as f32 / 2.);
        self.render(vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            self.render(vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        self.press_key(Key::A, Modifiers::COMMAND | Modifiers::CTRL);
    }

    fn press_key(&mut self, key: egui::Key, modifiers: egui::Modifiers) {
        for pressed in [true, false] {
            self.render(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            }]);
        }
    }

    fn type_field(&mut self, old: &str, items: &[&str]) {
        self.select_field(old);
        for &item in items {
            self.render(vec![egui::Event::Text(item.into())]);
            self.render(vec![]);
        }
        self.assert_field(&items.concat());
    }

    fn click_after(&mut self, label: &str, index: usize, mut events: Vec<egui::Event>) {
        let r = self.screen.control(label, index).bounds().unwrap();
        let pos = egui::pos2((r.x0 + r.x1) as f32 / 2., (r.y0 + r.y1) as f32 / 2.);
        self.render(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        self.render(events);
        self.render(vec![]);
    }

    fn start_recording(&mut self, root: &TestDir, records: &TestDir) {
        self.open_capture_page();
        self.edit(
            root.0.join("data").to_str().unwrap(),
            records.0.to_str().unwrap(),
        );
        self.click(tr!(settings.save_log));
        self.click(&close_settings());
        self.click(tr!(port.open));
        self.wait_for("mock input", |s| s.node("ready").is_some());
    }
}

fn shortcut(pressed: bool) -> egui::Event {
    egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::CTRL | egui::Modifiers::COMMAND,
    }
}

fn preedit(text: &str) -> egui::Event {
    egui::Event::Ime(egui::ImeEvent::Preedit {
        text: text.into(),
        active_range_chars: None,
    })
}

#[test]
fn other_controls_do_not_rebuild_the_long_send_draft() {
    let root = TestDir::new();
    let mut s = Session::start(&root);
    let draft = tr!(sample.device).repeat(9000);
    s.edit("", &draft);
    let mut counts = Vec::new();
    let mut check = |s: &Session, action| {
        let field = s
            .screen
            .nodes()
            .find(|n| n.role() == Role::MultilineTextInput)
            .unwrap();
        assert!(field.value() == Some(draft.as_str()));
        counts.push((action, s.screen.nodes().count()));
    };
    s.render(vec![s.screen.replace("115200", "9600")]);
    s.assert_field("9600");
    check(&s, "baud automation");
    s.select_field("9600");
    s.render(vec![egui::Event::Text("115200".into())]);
    s.assert_field("115200");
    check(&s, "baud typing");
    s.render(vec![s.screen.click(tr!(settings.title))]);
    check(&s, "settings");
    s.render(vec![]);
    s.click(tr!(settings.capture));
    s.select_field("64");
    s.render(vec![egui::Event::Text("32".into())]);
    s.assert_field("32");
    check(&s, "settings typing");
    s.click(&close_settings());
    s.edit(&draft, "AT");
    assert!(s.screen.node("AT").is_some());
    assert!(counts.iter().all(|(_, n)| *n < 256), "{counts:?}");
}

#[test]
fn ctrl_a_then_delete_removes_only_the_draft_without_a_clear_button() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.click(tr!(port.open));
    session.wait_for("mock connection", |s| s.node("ready").is_some());
    session.edit("", concat!("AT\n", tr!(sample.test)));
    session.assert_send_enabled(true);
    assert!(session.screen.node(tr!(sample.removed_clear)).is_none());
    assert!(session
        .screen
        .node(tr!(sample.removed_clear_input))
        .is_none());
    session.select_input(Role::MultilineTextInput, concat!("AT\n", tr!(sample.test)));
    session.press_key(egui::Key::Delete, egui::Modifiers::NONE);
    session.assert_send_enabled(false);
    assert!(session.screen.node(tr!(records.clear)).is_some());
    assert!(session.screen.node("ready").is_some());
    session.render(vec![egui::Event::Text("B".into())]);
    assert!(session.screen.node("B").is_some());
    session.assert_send_enabled(true);
}

#[cfg(windows)]
#[test]
fn windows_paste_preserves_line_endings_through_send() {
    use egui::{Event, Key, Modifiers};
    assert!(!crate::native_window().1.clipboard_shortcuts);
    for (key, modifiers, original, append) in [
        (
            Key::V,
            Modifiers::CTRL | Modifiers::COMMAND,
            "AT+RESET\r\nAT+START\r\n",
            false,
        ),
        (
            Key::Insert,
            Modifiers::SHIFT,
            concat!(tr!(sample.pair), "\n\r\nA\rB\n"),
            true,
        ),
        (Key::Paste, Modifiers::NONE, "A\nB\n", false),
    ] {
        let root = TestDir::new();
        let records = TestDir::new();
        let mut s = Session::start(&root);
        s.start_recording(&root, &records);
        if append {
            s.click(tr!(settings.append_crlf));
        }
        s.edit("", "old");
        s.select_input(Role::MultilineTextInput, "old");
        let paste = Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let mut events = vec![paste, shortcut(true), shortcut(false)];
        clipboard::translate(&mut events, || Some(original.to_owned()));
        s.render(events);
        s.wait_for("driver accepted bytes", |ui| {
            ui.nodes()
                .any(|n| n.value().is_some_and(|v| v.contains(">>>")))
        });
        assert!(s.screen.node(original).is_some());
        drop(s);
        let suffix = if append { "\r\n" } else { "" };
        assert_eq!(
            records.recorded_bytes().tx,
            format!("{original}{suffix}").as_bytes()
        );
    }
}

#[test]
fn ordered_input_shortcut_uses_both_options_at_the_keypress() {
    for (label, index, expected) in [
        (tr!(settings.hex), 1, &b"41"[..]),
        (tr!(settings.append_crlf), 0, b"41"),
        (tr!(settings.utf8), 1, b"A\r\n"),
    ] {
        let root = TestDir::new();
        let records = TestDir::new();
        let mut s = Session::start(&root);
        s.start_recording(&root, &records);
        let accessible = label == tr!(settings.utf8);
        if accessible {
            s.click_nth(tr!(settings.hex), 1);
            s.click(tr!(settings.append_crlf));
        }
        s.edit("", "41");
        s.select_input(Role::MultilineTextInput, "41");
        let mut events = vec![shortcut(true), shortcut(false)];
        if accessible {
            events.push(s.screen.click_nth(label, index));
            s.render(events);
            s.render(vec![]);
        } else {
            s.click_after(label, index, events);
        }
        assert_eq!(
            s.screen.control(label, index).toggled(),
            Some(Toggled::True)
        );
        s.wait_for("driver accepted bytes", |ui| {
            ui.nodes()
                .any(|n| n.value().is_some_and(|v| v.contains(">>>")))
        });
        drop(s);
        assert_eq!(records.recorded_bytes().tx, expected, "{label}");
    }
}

#[test]
fn send_click_and_settings_click_obey_input_order_in_both_directions() {
    for send_first in [true, false] {
        let root = TestDir::new();
        let records = TestDir::new();
        let mut s = Session::start(&root);
        s.start_recording(&root, &records);
        s.edit("", "41");
        let send = s.screen.click(tr!(draft.send));
        let hex = s.screen.click_nth(tr!(settings.hex), 1);
        s.render(if send_first {
            vec![send, hex]
        } else {
            vec![hex, send]
        });
        s.wait_for("driver accepted bytes", |ui| {
            ui.nodes()
                .any(|n| n.value().is_some_and(|v| v.contains(">>>")))
        });
        assert_eq!(
            s.screen.control(tr!(settings.hex), 1).toggled(),
            Some(Toggled::True)
        );
        drop(s);
        let expected: &[u8] = if send_first { b"41" } else { b"A" };
        assert_eq!(records.recorded_bytes().tx, expected);
    }
}

#[test]
fn ordered_input_send_button_includes_the_last_character() {
    let root = TestDir::new();
    let records = TestDir::new();
    let mut s = Session::start(&root);
    s.start_recording(&root, &records);
    s.edit("", "A");
    s.select_input(Role::MultilineTextInput, "A");
    s.render(vec![egui::Event::Text("A".into())]);
    s.click_after(tr!(draft.send), 0, vec![egui::Event::Text("T".into())]);
    s.wait_for("driver accepted bytes", |ui| {
        ui.nodes()
            .any(|n| n.value().is_some_and(|v| v.contains(">>>")))
    });
    drop(s);
    assert_eq!(records.recorded_bytes().tx, b"AT");
}

#[test]
fn ordered_input_open_uses_complete_confirmed_baud_rate() {
    for composing in [false, true] {
        let root = TestDir::new();
        let mut s = Session::start(&root);
        let events = if composing {
            s.select_field("115200");
            s.render(vec![preedit("9600")]);
            vec![]
        } else {
            s.type_field("115200", &["11520"]);
            vec![egui::Event::Text("0".into())]
        };
        s.click_after(tr!(port.open), 0, events);
        assert!(s.screen.node("115200").is_some());
        s.wait_for("mock input", |ui| ui.node("ready").is_some());
    }
}

#[test]
fn ordered_input_switch_and_close_submit_complete_fields() {
    let root = TestDir::new();
    let mut s = Session::start(&root);
    s.open_capture_page();
    s.type_field("64", &["1"]);
    s.click_after(
        tr!(settings.general),
        0,
        vec![egui::Event::Text(".5".into())],
    );
    s.click(tr!(settings.capture));
    s.type_field("30", &["1"]);
    s.click_after(&close_settings(), 0, vec![egui::Event::Paste("2".into())]);
    s.wait_for("settings closed", |ui| ui.node(&close_settings()).is_none());
    drop(s);
    let mut reopened = Session::start(&root);
    reopened.open_capture_page();
    reopened.assert_field("64");
    reopened.assert_field("12");
}

#[test]
fn ordered_input_preedit_cannot_overwrite_a_segment_limit() {
    let root = TestDir::new();
    let mut s = Session::start(&root);
    s.open_capture_page();
    s.select_field("64");
    s.render(vec![preedit("12")]);
    s.assert_field("12");
    s.select_field("30");
    s.render(vec![preedit("23")]);
    drop(s);
    let mut reopened = Session::start(&root);
    reopened.open_capture_page();
    reopened.assert_field("64");
    reopened.assert_field("30");
}

#[test]
fn ordered_input_directory_only_saves_confirmed_text() {
    for (composing, events, suffix) in [
        (true, vec![], ""),
        (
            true,
            vec![egui::Event::Ime(egui::ImeEvent::Commit(
                tr!(sample.ime).into(),
            ))],
            tr!(sample.ime),
        ),
        (false, vec![egui::Event::Text("2".into())], "2"),
    ] {
        let root = TestDir::new();
        let mut s = Session::start(&root);
        s.open_capture_page();
        let base = root.0.join("other");
        let path = base.to_str().unwrap();
        s.type_field(root.0.join("data").to_str().unwrap(), &[path]);
        if composing {
            s.render(vec![preedit("ni")]);
        }
        s.click_after(&close_settings(), 0, events);
        s.wait_for("settings closed", |ui| ui.node(&close_settings()).is_none());
        drop(s);
        let saved = saved_config(&root.0.join("xilink.json")).unwrap();
        assert_eq!(
            saved.capture_preferences.directory,
            format!("{path}{suffix}")
        );
    }
}

#[test]
fn split_hex_byte_blocks_send_and_preserves_the_draft() {
    let root = TestDir::new();
    let records = TestDir::new();
    let mut session = Session::start(&root);
    session.start_recording(&root, &records);
    session.click_nth(tr!(settings.hex), 1);
    session.edit("", "4 1");
    session.assert_send_enabled(false);
    session.select_input(Role::MultilineTextInput, "4 1");
    session.render(vec![shortcut(true), shortcut(false)]);
    session.render(vec![]);
    assert!(session.screen.node(tr!(draft.odd_hex)).is_some());
    assert!(session.screen.node("4 1").is_some());
    session.edit("4 1", "41 54");
    session.assert_send_enabled(true);
    session.click(tr!(draft.send));
    session.wait_for("corrected HEX sent", |ui| {
        ui.node(&tr!(stats.byte_count, bytes = 2)).is_some()
    });
    drop(session);
    assert_eq!(records.recorded_bytes().tx, b"AT");
}

#[test]
fn shortcut_validates_and_captures_only_hex_entered_before_the_keypress() {
    use egui::Event;
    let root = TestDir::new();
    let records = TestDir::new();
    let mut session = Session::start(&root);
    session.start_recording(&root, &records);
    session.click_nth(tr!(settings.hex), 1);
    session.edit("", "00");
    session.select_input(Role::MultilineTextInput, "00");
    session.render(vec![
        Event::Text("4".into()),
        shortcut(true),
        shortcut(false),
        Event::Text("1".into()),
    ]);
    session.render(vec![]);
    assert!(session.screen.node(tr!(draft.odd_hex)).is_some());
    session.assert_send_enabled(true);
    session.render(vec![
        Event::Text("54".into()),
        shortcut(true),
        shortcut(false),
        Event::Text("F".into()),
    ]);
    // The byte count can update before the driver drains. Only then does
    // the send button reflect validation of the next draft.
    session.wait_for("AT drained", |s| {
        s.node(&tr!(stats.byte_count, bytes = 2)).is_some() && s.node(tr!(draft.sending)).is_none()
    });
    assert!(session.screen.node("4154F").is_some());
    session.assert_send_enabled(false);
    drop(session);
    assert_eq!(records.recorded_bytes().tx, b"AT");
}

fn assert_invalid_limits_not_committed(size: &[&str], duration: &[&str]) {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.open_capture_page();
    session.type_field("64", size);
    assert!(session
        .screen
        .node(&tr!(
            settings.positive_number,
            label = tr!(settings.size_limit)
        ))
        .is_some());
    session.type_field("30", duration);
    assert!(session
        .screen
        .node(&tr!(
            settings.positive_number,
            label = tr!(settings.duration_limit)
        ))
        .is_some());
    session.click(&close_settings());
    drop(session);
    assert!(!root.0.join("xilink.json").try_exists().unwrap());
    let mut reopened = Session::start(&root);
    reopened.open_capture_page();
    reopened.assert_field("64");
    reopened.assert_field("30");
}

#[test]
fn segment_limits_validate_the_entire_paste_before_saving() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.open_capture_page();
    session.select_field("64");
    session.render(vec![egui::Event::Paste("000000000012".into())]);
    session.select_field("30");
    session.render(vec![egui::Event::Paste("00000000001.5".into())]);
    assert!(session
        .screen
        .node(&tr!(
            settings.positive_number,
            label = tr!(settings.duration_limit)
        ))
        .is_some());
    session.click(&close_settings());
    drop(session);
    let saved = saved_config(&root.0.join("xilink.json"))
        .unwrap()
        .capture_preferences;
    assert_eq!(saved.segment_size_mib, 12);
    assert_eq!(saved.segment_duration_minutes, 30);
}

#[test]
fn invalid_limits_in_single_edits_keep_original_values() {
    assert_invalid_limits_not_committed(&["1.5"], &["2.3"]);
}

#[test]
fn invalid_limits_typed_one_key_at_a_time_keep_original_values() {
    assert_invalid_limits_not_committed(&["1", ".", "5"], &["2", ".", "3"]);
}

#[test]
fn serial_status_and_action_follow_open_and_close() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    assert!(session.screen.node(tr!(status.disconnected)).is_some());
    session.click(tr!(port.open));
    session.wait_for("ready", |screen| screen.node("ready").is_some());
    assert!(session.screen.node(tr!(status.disconnected)).is_none());
    assert!(session.app.terminal.connected_for().is_some());
    session.render(vec![]);
    assert!(session
        .screen
        .node(&tr!(serial.opened, port = "mock"))
        .is_none());
    for name in [tr!(port.flow_none), tr!(port.dtr), tr!(port.rts)] {
        assert!(session.screen.node(name).unwrap().is_disabled());
    }
    session.click(tr!(port.close));
    session.wait_for("closed", |screen| {
        screen.node(tr!(port.open)).is_some() && screen.node(tr!(status.disconnected)).is_some()
    });
    session.render(vec![]);
    assert!(session.screen.node(tr!(serial.closed)).is_none());
    for name in [tr!(port.flow_none), tr!(port.dtr), tr!(port.rts)] {
        assert!(!session.screen.node(name).unwrap().is_disabled());
    }
}

#[test]
fn capture_failure_stays_in_the_status_bar_until_reconnect() {
    let root = TestDir::new();
    let bad = root.0.join("blocked");
    let good = TestDir::new();
    let mut session = Session::start(&root);
    session.open_capture_page();
    session.edit(root.0.join("data").to_str().unwrap(), bad.to_str().unwrap());
    session.click(tr!(settings.save_log));
    session.click(&close_settings());
    fs::write(&bad, "test").unwrap();
    session.click(tr!(port.open));
    let has_error = |screen: &TestUi| {
        screen.nodes().any(|n| {
            n.value().is_some_and(|v| {
                v.contains(&tr!(
                    capture.stopped,
                    reason = tr!(capture.prepare_failed, error = "")
                ))
            })
        })
    };
    session.wait_for("failure with incoming data", |screen| {
        screen.node(tr!(status.failed)).is_some()
            && screen.node(&tr!(stats.byte_count, bytes = 6)).is_some()
    });
    session.render(vec![]);
    assert!(
        !has_error(&session.screen),
        "capture failure was also toasted"
    );
    session.hover_status(tr!(status.failed));
    session.wait_for("capture failure details", has_error);
    session.render(vec![egui::Event::PointerGone]);
    session.click(tr!(port.close));
    session.wait_for("closed", |screen| screen.node(tr!(port.open)).is_some());
    assert!(session.screen.node(tr!(status.previous_failed)).is_some());
    session.open_capture_page();
    session.edit(bad.to_str().unwrap(), good.0.to_str().unwrap());
    session.click(&close_settings());
    session.click(tr!(port.open));
    session.wait_for("data after reconnect", |screen| {
        screen.node(&tr!(stats.byte_count, bytes = 12)).is_some()
    });
    assert!(session.screen.node(tr!(status.previous_failed)).is_none());
    assert!(session.screen.node(tr!(status.failed)).is_none());
    assert!(session.app.terminal.connected_for().is_some());
    let stale_error = has_error(&session.screen);
    drop(session);
    assert_eq!(good.recorded_bytes().rx, b"ready\n");
    assert!(
        !stale_error,
        "previous capture failure still displayed on a working connection"
    );
}

#[test]
fn closing_settings_retries_a_recovered_directory_and_persists_it() {
    let root = TestDir::new();
    let path = root.0.join("capture");
    fs::write(&path, b"keep").unwrap();
    let mut session = Session::start(&root);
    session.open_capture_page();
    session.edit(
        root.0.join("data").to_str().unwrap(),
        path.to_str().unwrap(),
    );
    session.click(tr!(settings.save_log));
    session.wait_for("rejected directory", |s| {
        s.node(tr!(directory.is_file)).is_some()
    });
    assert!(session
        .app
        .config
        .get()
        .capture_preferences
        .directory
        .is_empty());
    fs::rename(&path, root.0.join("original")).unwrap();
    fs::create_dir(&path).unwrap();
    session.click(&close_settings());
    assert_eq!(
        session.app.config.get().capture_preferences.directory,
        path.to_str().unwrap()
    );
    drop(session);
    let mut reopened = Session::start(&root);
    reopened.open_capture_page();
    reopened.assert_field(path.to_str().unwrap());
    assert_eq!(fs::read(root.0.join("original")).unwrap(), b"keep");
}

#[test]
fn visible_default_directory_warning_rechecks_on_refocus_and_page_entry() {
    let root = TestDir::new();
    let path = root.0.join("data");
    fs::write(&path, b"keep").unwrap();
    let mut session = Session::start(&root);
    session.open_capture_page();
    let warning = |s: &TestUi| s.node(tr!(directory.is_file)).is_some();
    session.wait_for("invalid default directory", warning);
    fs::rename(&path, root.0.join("original")).unwrap();
    // An external rename and ordinary repaints must not trigger another check.
    let until = Instant::now() + Duration::from_millis(350);
    while Instant::now() < until {
        session.render(vec![]);
        assert!(warning(&session.screen));
        std::thread::sleep(Duration::from_millis(5));
    }
    session.render(vec![egui::Event::WindowFocused(false)]);
    session.render(vec![egui::Event::WindowFocused(true)]);
    session.wait_for("default directory recovered", |s| !warning(s));
    session.click(tr!(settings.general));
    fs::rename(root.0.join("original"), &path).unwrap();
    session.click(tr!(settings.capture));
    session.wait_for("default directory invalid on page entry", warning);
    assert!(session
        .app
        .config
        .get()
        .capture_preferences
        .directory
        .is_empty());
    drop(session);
    assert_eq!(fs::read(&path).unwrap(), b"keep");
    assert!(!root.0.join("xilink.json").exists());
}

#[test]
fn existing_file_does_not_displace_valid_directory_on_restart() {
    let root = TestDir::new();
    let good = TestDir::new();
    let bad = root.0.join("bad");
    fs::write(&bad, b"test").unwrap();
    let mut session = Session::start(&root);
    session.open_capture_page();
    session.edit(
        root.0.join("data").to_str().unwrap(),
        good.0.to_str().unwrap(),
    );
    session.click(tr!(settings.save_log));
    session.click(&close_settings());
    drop(session);

    let mut session = Session::start(&root);
    session.open_capture_page();
    session.assert_field(good.0.to_str().unwrap());
    session.edit(good.0.to_str().unwrap(), bad.to_str().unwrap());
    session.wait_for("invalid directory", |screen| {
        screen.node(tr!(directory.is_file)).is_some()
    });
    session.click(&close_settings());
    drop(session);

    let mut session = Session::start(&root);
    session.click(tr!(port.open));
    session.wait_for("input after restart", |screen| {
        screen.node("ready").is_some()
    });
    let saved = session
        .app
        .config
        .get()
        .capture_preferences
        .directory
        .clone();
    drop(session);
    assert_eq!(saved, good.0.to_str().unwrap());
    assert_eq!(good.recorded_bytes().rx, b"ready\n");
}

#[test]
fn main_panel_updates_settings_and_saves_the_last_edit_on_exit() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    for name in [
        tr!(settings.hex),
        tr!(settings.timestamp),
        tr!(settings.auto_scroll),
        tr!(settings.append_crlf),
    ] {
        session.render(vec![session.screen.click(name)]);
    }
    session.render(vec![session.screen.click_nth(tr!(settings.hex), 1)]);
    let expected = SerialPreferences {
        receive_format: DisplayMode::Hex,
        send_format: DisplayMode::Hex,
        show_timestamp: true,
        auto_scroll: false,
        append_crlf: true,
    };
    assert_eq!(session.app.config.get().serial_preferences, expected);
    drop(session);
    Session::start(&root).assert_preferences(expected);
}

#[test]
fn focused_valid_capture_edits_survive_exit_without_dismissing_settings() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.open_capture_page();
    session.type_field("64", &["1", "2"]);
    session.type_field("30", &["4", "5"]);
    drop(session);
    let mut next = Session::start(&root);
    next.open_capture_page();
    next.assert_field("12");
    next.assert_field("45");
}

#[test]
fn unfinished_path_is_validated_on_exit_even_without_another_frame() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.open_capture_page();
    let default = root.0.join("data");
    let custom = root.0.join("subdir");
    session.type_field(default.to_str().unwrap(), &[custom.to_str().unwrap()]);
    drop(session);
    let mut next = Session::start(&root);
    next.open_capture_page();
    next.assert_field(custom.to_str().unwrap());
    assert!(!custom.exists());
}

#[test]
fn switching_pages_commits_only_complete_valid_fields() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.open_capture_page();
    session.type_field("64", &["1", "2"]);
    session.click(tr!(settings.general));
    session.click(tr!(settings.capture));
    session.assert_field("12");
    session.type_field("12", &["9", ".", "0"]);
    session.click(tr!(settings.general));
    session.click(tr!(settings.capture));
    session.assert_field("12");
}

#[test]
fn alternating_edits_survive_an_unrelated_notification_backlog_and_restart() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    let original_drag = session.app.config.get().drag_transparent_enabled;
    for _ in 0..3 {
        session.click(tr!(settings.timestamp));
        session.click(tr!(settings.title));
        session.click(tr!(settings.transparent_drag));
        session.click(&close_settings());
        session.click(tr!(settings.auto_scroll));
        session.click_nth(tr!(settings.hex), 1);
    }
    for _ in 0..50_000 {
        session.app.notices.info("busy");
    }
    let last = session.screen.click(tr!(settings.append_crlf));
    session
        .screen
        .frame(vec![last], |ui| session.app.ui(ui, &mut session.frame));
    let expected = SerialPreferences {
        receive_format: DisplayMode::Ascii,
        send_format: DisplayMode::Hex,
        show_timestamp: true,
        auto_scroll: false,
        append_crlf: true,
    };
    assert_eq!(session.app.config.get().serial_preferences, expected);
    drop(session);
    let reopened = Session::start(&root);
    reopened.assert_preferences(expected);
    assert_ne!(
        reopened.app.config.get().drag_transparent_enabled,
        original_drag
    );
}

#[test]
fn reconnect_before_the_first_status_draw_reports_the_old_failure_once() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    session.app.terminal.mock_capture_failure("late write");
    session.click(tr!(port.open));
    session.wait_for("reconnected", |s| s.node("ready").is_some());
    session.render(vec![]);
    let previous = tr!(
        capture.previous_failed,
        port = "mock",
        reason = "late write"
    );
    assert!(session.screen.node(&previous).is_some());
    assert!(session.screen.node(tr!(status.disconnected)).is_none());
    assert!(session.app.terminal.connected_for().is_some());
}

#[test]
fn simultaneous_capture_and_config_errors_are_only_in_the_status_bar() {
    let root = TestDir::new();
    let mut session = Session::start(&root);
    let path = root.0.join("xilink.json");
    fs::write(&path, b"{broken").unwrap();
    session.click(tr!(settings.append_crlf));
    let unsaved = tr!(config.unsaved);
    session.wait_for("config failure", |s| s.node(unsaved).is_some());
    session
        .app
        .terminal
        .mock_capture_failure("capture write failed");
    session.render(vec![]);
    session.render(vec![]);
    let visible = |screen: &TestUi, text: &str| {
        screen
            .nodes()
            .any(|node| node.value().is_some_and(|value| value.contains(text)))
    };
    let both = tr!(
        status.combined,
        capture = tr!(status.previous_failed),
        config = unsaved
    );
    assert!(session.screen.node(&both).is_some());
    assert!(!visible(&session.screen, tr!(config.conflict)));
    assert!(!visible(&session.screen, "capture write failed"));
    session.hover_status(&both);
    session.wait_for("both failure details", |s| {
        visible(s, tr!(config.conflict)) && visible(s, "capture write failed")
    });
    session.render(vec![egui::Event::PointerGone]);
    session.click(tr!(port.open));
    session.wait_for("reconnected", |screen| screen.node("ready").is_some());
    session.hover_status(unsaved);
    session.wait_for("remaining config error", |s| {
        visible(s, tr!(config.conflict))
    });
    assert!(!visible(&session.screen, "capture write failed"));
    session.render(vec![egui::Event::PointerGone]);
    fs::remove_file(path).unwrap();
    session.click(tr!(settings.timestamp));
    session.wait_for("config recovered", |s| {
        s.node(unsaved).is_none() && s.node(tr!(status.duration)).is_some()
    });
    assert!(!visible(&session.screen, tr!(config.conflict)));
}
