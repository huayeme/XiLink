use super::*;
use crate::modules::test_ui::TestUi;
use egui::{Event, ImeEvent, Key, Modifiers, OutputCommand};
use xilink_i18n::tr;

fn click(pos: egui::Pos2) -> Vec<Event> {
    let button = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    vec![Event::PointerMoved(pos), button(true), button(false)]
}

fn editor(
    ctx: &egui::Context,
    t: &mut Terminal,
    app: &Notices,
    mut prefs: SerialPreferences,
    events: Vec<Event>,
) -> (egui::Id, egui::Rect) {
    let mut result = None;
    let theme = ThemeConfig::default();
    controls::prepare_input(ctx, &events);
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(720., 220.),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            theme.apply(ui);
            t.draft.show(&t.connection, ui, &theme, app, &mut prefs);
            let button = ui.make_persistent_id(egui::IdSalt::new("send"));
            result = Some((
                ui.make_persistent_id("tx_text"),
                ctx.read_response(button).unwrap().rect,
            ));
        },
    )
    .textures_delta
    .clear();
    result.unwrap()
}

fn ctrl_enter(repeat: bool) -> Event {
    Event::Key {
        key: Key::Enter,
        physical_key: None,
        pressed: true,
        repeat,
        modifiers: Modifiers::CTRL,
    }
}

#[test]
fn ctrl_enter_requires_editor_focus_and_ignores_key_repeat() {
    let ctx = egui::Context::default();
    let (app, _notices) = crate::core::events::record_notices();
    let (bg_tx, requests) = flume::bounded(4);
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, Default::default(), Some(bg_tx)),
        draft: Draft::with_text("AT".into()),
        ..Default::default()
    };
    let prefs = SerialPreferences {
        append_crlf: true,
        ..Default::default()
    };
    let (id, _) = editor(&ctx, &mut t, &app, prefs, vec![ctrl_enter(false)]);
    assert!(requests.is_empty());
    ctx.memory_mut(|m| m.request_focus(id));
    editor(&ctx, &mut t, &app, prefs, vec![ctrl_enter(true)]);
    assert!(requests.is_empty());
    editor(
        &ctx,
        &mut t,
        &app,
        prefs,
        vec![Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Modifiers::CTRL,
        }],
    );
    editor(&ctx, &mut t, &app, prefs, vec![ctrl_enter(false)]);
    assert_eq!(requests.try_recv().unwrap().bytes, b"AT\r\n");
    assert_eq!(t.draft.text(), "AT");
}

#[test]
fn ctrl_enter_sends_the_draft_at_the_keypress_and_keeps_later_edits() {
    for (initial, before, after, sent, remaining) in [
        (
            "AT",
            vec![],
            vec![Event::Key {
                key: Key::Backspace,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            }],
            "AT",
            "A",
        ),
        (
            "A",
            vec![Event::Text("T".into())],
            vec![Event::Paste("+NEXT".into())],
            "AT",
            "AT+NEXT",
        ),
        (
            "",
            vec![Event::Ime(ImeEvent::Commit(tr!(sample.first).into()))],
            vec![Event::Text(tr!(sample.second).into())],
            tr!(sample.first),
            tr!(sample.pair),
        ),
    ] {
        let ctx = egui::Context::default();
        let (app, _notices) = crate::core::events::record_notices();
        let (bg_tx, requests) = flume::bounded(2);
        let mut t = Terminal {
            connection: Connection::mock(ConnectionState::Open, Default::default(), Some(bg_tx)),
            draft: Draft::with_text(initial.into()),
            ..Default::default()
        };
        let prefs = SerialPreferences {
            append_crlf: true,
            ..Default::default()
        };
        let (id, _) = editor(&ctx, &mut t, &app, prefs, vec![]);
        ctx.memory_mut(|m| m.request_focus(id));
        let events = before
            .into_iter()
            .chain([ctrl_enter(false)])
            .chain(after)
            .collect();
        editor(&ctx, &mut t, &app, prefs, events);
        assert_eq!(
            requests.try_recv().unwrap().bytes,
            format!("{sent}\r\n").as_bytes()
        );
        assert!(requests.is_empty());
        assert_eq!(t.draft.text(), remaining);
        assert!(t.draft.interrupted().is_some());
        assert_eq!(t.draft.text(), remaining);
    }
}

#[test]
fn composing_text_is_never_sent_by_shortcut() {
    let ctx = egui::Context::default();
    let (app, notices) = crate::core::events::record_notices();
    let (bg_tx, requests) = flume::bounded(4);
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, Default::default(), Some(bg_tx)),
        draft: Draft::with_text("AT".into()),
        ..Default::default()
    };
    let prefs = SerialPreferences::default();
    let (id, _) = editor(&ctx, &mut t, &app, prefs, vec![]);
    ctx.memory_mut(|m| m.request_focus(id));
    editor(
        &ctx,
        &mut t,
        &app,
        prefs,
        vec![
            Event::Ime(ImeEvent::Preedit {
                text: "ni".into(),
                active_range_chars: None,
            }),
            ctrl_enter(false),
        ],
    );
    assert!(requests.is_empty());
    assert_eq!(t.draft.baseline(), Some("AT"));
    assert!(
        matches!(notices.try_recv(), Ok(crate::core::events::Notice {text, is_error:true}) if text.contains(tr!(draft.confirm_ime)))
    );
    editor(
        &ctx,
        &mut t,
        &app,
        prefs,
        vec![Event::Ime(ImeEvent::Commit(tr!(sample.ime).into()))],
    );
    assert!(t.draft.baseline().is_none());
    assert!(t.draft.text().contains(tr!(sample.ime)));
    assert!(requests.is_empty());
}

#[test]
fn oversized_drafts_report_the_limit_once_until_corrected() {
    let (app, notices) = crate::core::events::record_notices();
    let ctx = egui::Context::default();
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, Default::default(), None),
        ..Default::default()
    };
    for (format, content, limit) in [
        (
            DisplayMode::Ascii,
            tr!(sample.first).repeat(MAX_PAYLOAD_BYTES / 3 + 1),
            tr!(draft.utf8_limit),
        ),
        (
            DisplayMode::Hex,
            "01".repeat(MAX_PAYLOAD_BYTES + 1),
            tr!(draft.hex_limit),
        ),
        (
            DisplayMode::Hex,
            " ".repeat(MAX_PAYLOAD_BYTES * 4 + 1),
            tr!(draft.hex_text_limit),
        ),
    ] {
        let prefs = SerialPreferences {
            send_format: format,
            ..Default::default()
        };
        t.draft.replace_draft(content);
        editor(&ctx, &mut t, &app, prefs, vec![]);
        editor(&ctx, &mut t, &app, prefs, vec![]);
        assert!(
            matches!(notices.try_recv(), Ok(crate::core::events::Notice { is_error: true, text }) if text.contains(limit))
        );
        assert!(notices.is_empty());
        assert!(!t.draft.send_pending());
        t.draft.replace_draft("41".into());
        editor(&ctx, &mut t, &app, prefs, vec![]);
        assert!(t.draft.draft_validation(prefs.send_format).is_ok());
    }
}

#[test]
fn send_button_rejects_invalid_input_and_blocks_duplicates_until_drained() {
    let ctx = egui::Context::default();
    let (app, _notices) = crate::core::events::record_notices();
    let (bg_tx, requests) = flume::bounded(4);
    let (events, bg_rx) = serial::event_channel(ctx.clone().into());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Closed, bg_rx, Some(bg_tx)),
        draft: Draft::with_text("01".into()),
        ..Default::default()
    };
    let prefs = SerialPreferences {
        send_format: DisplayMode::Hex,
        ..Default::default()
    };
    let (_, button) = editor(&ctx, &mut t, &app, prefs, vec![]);
    let press = |t: &mut Terminal| {
        editor(&ctx, t, &app, prefs, vec![]);
        editor(&ctx, t, &app, prefs, click(button.center()));
    };
    press(&mut t);
    assert!(requests.is_empty());
    t.connection.mock_state(ConnectionState::Open);
    t.draft.replace_draft("0G".into());
    press(&mut t);
    assert!(requests.is_empty());
    t.draft.replace_draft("0a FF".into());
    press(&mut t);
    press(&mut t);
    assert_eq!(requests.len(), 1);
    assert_eq!(requests.try_recv().unwrap().bytes, [10, 255]);
    events.control(BackgroundEvent::SendDrained(serial::SendOrigin::Manual));
    t.handle_background_events(&app);
    press(&mut t);
    assert_eq!(requests.try_recv().unwrap().bytes, [10, 255]);
}

#[test]
fn receive_and_send_format_controls_change_only_their_own_bytes() {
    let (app, _notices) = crate::core::events::record_notices();
    let (bg_tx, requests) = flume::bounded(1);
    let (events, bg_rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, bg_rx, Some(bg_tx)),
        draft: Draft::with_text("41".into()),
        ..Default::default()
    };
    events.data(CaptureDirection::Rx, Local::now(), b"OK", None);
    t.handle_background_events(&app);
    t.records.refresh_rx_display(Default::default());
    let theme = ThemeConfig::default();
    let mut rx = TestUi::new();
    let mut tx = TestUi::new();
    let mut rx_prefs = SerialPreferences::default();
    let mut tx_prefs = SerialPreferences::default();
    let mut receive = |t: &mut Terminal, action: Option<&str>| {
        let input = action.map(|name| rx.click(name)).into_iter().collect();
        rx.frame(input, |ui| {
            theme.apply(ui);
            t.records
                .show(t.connection.connected(), ui, &theme, &app, &mut rx_prefs);
        });
    };
    let mut send = |t: &mut Terminal, action: Option<&str>| {
        let input = action.map(|name| tx.click(name)).into_iter().collect();
        tx.frame(input, |ui| {
            theme.apply(ui);
            t.draft.show(&t.connection, ui, &theme, &app, &mut tx_prefs);
        });
    };
    receive(&mut t, None);
    receive(&mut t, Some(tr!(settings.hex)));
    assert_eq!(t.records.lines()[0].text(), "4F 4B");
    send(&mut t, None);
    send(&mut t, Some(tr!(draft.send)));
    assert_eq!(requests.try_recv().unwrap().bytes, b"41");
    events.control(BackgroundEvent::SendDrained(serial::SendOrigin::Manual));
    t.handle_background_events(&app);
    receive(&mut t, Some(tr!(settings.utf8)));
    send(&mut t, Some(tr!(settings.hex)));
    send(&mut t, Some(tr!(draft.send)));
    assert_eq!(requests.try_recv().unwrap().bytes, b"A");
    assert_eq!(rx_prefs.receive_format, DisplayMode::Ascii);
    assert_eq!(t.records.lines()[0].text(), "OK");
}

#[test]
fn copy_preserves_long_lines_and_real_line_breaks() {
    let mut screen = TestUi::new();
    let (app, _notices) = crate::core::events::record_notices();
    let (events, bg_rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Closed, bg_rx, None),
        ..Default::default()
    };
    let theme = ThemeConfig::default();
    let mut frame = |t: &mut Terminal, tool: Option<&str>| {
        t.handle_background_events(&app);
        t.records.refresh_rx_display(Default::default());
        let input = tool.map(|name| screen.click(name)).into_iter().collect();
        screen.frame(input, |ui| {
            theme.apply(ui);
            t.records.show(
                t.connection.connected(),
                ui,
                &theme,
                &app,
                &mut Default::default(),
            );
        })
    };
    let long = format!(
        "{}{}{}",
        "A".repeat(1023),
        tr!(sample.cent),
        "B".repeat(2049)
    );
    let input = format!("{long}\r\nnext");
    for bytes in input.as_bytes().chunks(1024) {
        events.data(CaptureDirection::Rx, Local::now(), bytes, None);
    }
    frame(&mut t, None);
    let copied = frame(&mut t, Some(tr!(records.copy)));
    assert!(copied
        .iter()
        .any(|c| matches!(c, OutputCommand::CopyText(s) if s == &format!("{long}\nnext"))));
    assert_eq!(t.records.lines().len(), 2);
}

#[test]
fn history_limit_notice_tracks_the_rows_available_to_copy() {
    let mut screen = TestUi::new();
    let (app, _notices) = crate::core::events::record_notices();
    let theme = ThemeConfig::default();
    let mut records = Records::default();
    let now = Local::now();
    let mut frame = |records: &mut Records, mode, tool: Option<&str>, limited| {
        let mut prefs = SerialPreferences {
            receive_format: mode,
            ..Default::default()
        };
        records.refresh_rx_display(prefs);
        let input = tool.map(|name| screen.click(name)).into_iter().collect();
        let output = screen.frame(input, |ui| {
            theme.apply(ui);
            records.show(true, ui, &theme, &app, &mut prefs);
        });
        assert_eq!(screen.node(tr!(records.history_limit)).is_some(), limited);
        output
    };
    let text = DisplayMode::Ascii;
    for batch in 0..220 {
        let data: String = (0..100).map(|i| format!("{}\n", batch * 100 + i)).collect();
        records.record(CaptureDirection::Rx, now, data.into_bytes(), None);
        if batch == 199 {
            frame(&mut records, text, None, false);
        }
    }
    frame(&mut records, text, None, true);
    let copied = frame(&mut records, text, Some(tr!(records.copy)), true);
    assert!(copied
        .iter()
        .any(|cmd| matches!(cmd, OutputCommand::CopyText(s)
        if s.lines().count() == 20_000 && s.starts_with("2000\n") && s.ends_with("\n21999"))));
    assert_eq!(records.omitted(), (0, 0));
    // HEX still has all the packets. Returning to text reapplies the row limit.
    frame(&mut records, DisplayMode::Hex, None, false);
    frame(&mut records, text, None, true);
    frame(&mut records, text, Some(tr!(records.clear)), false);
    // A single chunk can hit the row limit before chunks are combined.
    records.record(CaptureDirection::Rx, now, vec![b'\n'; 20_001], None);
    frame(&mut records, text, None, true);
    frame(&mut records, text, Some(tr!(records.clear)), false);

    // Only a new data packet can evict history, even when the ring is full.
    records.end_session();
    for _ in 0..5000 {
        records.record(CaptureDirection::Rx, now, vec![b'a'], None);
    }
    frame(&mut records, text, None, false);
    records.end_session();
    frame(&mut records, text, None, false);
    records.record(CaptureDirection::Rx, now, vec![b'b'], None);
    frame(&mut records, text, None, true);
    assert_eq!(records.totals(), (5001, 0));
    assert_eq!(records.omitted(), (0, 0));
    frame(&mut records, text, Some(tr!(records.clear)), false);
}

#[test]
fn pause_copy_resume_and_clear_follow_the_visible_snapshot() {
    let mut screen = TestUi::new();
    let (app, notices) = crate::core::events::record_notices();
    let (events, bg_rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Closed, bg_rx, None),
        ..Default::default()
    };
    let theme = ThemeConfig::default();
    let mut frame = |t: &mut Terminal, tool: Option<&str>| {
        t.handle_background_events(&app);
        t.records.refresh_rx_display(Default::default());
        let input = tool.map(|name| screen.click(name)).into_iter().collect();
        screen.frame(input, |ui| {
            theme.apply(ui);
            t.records.show(
                t.connection.connected(),
                ui,
                &theme,
                &app,
                &mut Default::default(),
            );
        })
    };
    events.data(CaptureDirection::Rx, Local::now(), b"first\n", None);
    frame(&mut t, None);
    frame(&mut t, Some(tr!(records.pause)));
    assert!(t.records.paused());
    events.data(CaptureDirection::Rx, Local::now(), b"second\n", None);
    let copied = frame(&mut t, Some(tr!(records.copy)));
    assert_eq!(t.records.totals().0, 13);
    assert!(copied
        .iter()
        .any(|c| matches!(c, OutputCommand::CopyText(s) if s == "first")));
    frame(&mut t, Some(tr!(records.resume)));
    let copied = frame(&mut t, Some(tr!(records.copy)));
    assert!(copied
        .iter()
        .any(|c| matches!(c, OutputCommand::CopyText(s) if s == "first\nsecond")));
    frame(&mut t, Some(tr!(records.clear)));
    for expected in [
        tr!(records.paused),
        tr!(records.copied),
        tr!(records.resumed),
        tr!(records.copied),
        tr!(records.cleared),
    ] {
        let notice = notices.try_recv().unwrap();
        assert!(!notice.is_error);
        assert_eq!(notice.text, expected);
    }
    assert!(notices.is_empty());
    assert!(t.records.packets().0.is_empty() && t.records.packets().1.is_empty());
    assert_eq!(t.records.totals().0, 0);
    assert!(t.records.lines().is_empty());
}

#[test]
fn open_button_starts_the_worker_and_receives_from_the_selected_device() {
    let (app, notices) = crate::core::events::record_notices();
    let mut t = Terminal {
        available_ports: vec!["mock".into()],
        selected_port: "mock".into(),
        ..Default::default()
    };
    let theme = ThemeConfig::default();
    let mut screen = TestUi::new();
    let mut frame = |ui: &mut egui::Ui| {
        theme.apply(ui);
        ui.set_width(300.);
        t.config(
            ui,
            &theme,
            &app,
            &mut Default::default(),
            &Default::default(),
        );
    };
    screen.frame(vec![], &mut frame);
    screen.frame(vec![screen.click(tr!(port.open))], frame);
    assert!(t.is_connecting());
    t.on_exit(&app);
    assert!(notices.is_empty());
    assert_eq!(t.connection.state(), ConnectionState::Closed);
    t.records.refresh_rx_display(Default::default());
    assert_eq!(t.records.lines()[0].text(), "ready");
}

#[test]
fn auto_scroll_switch_holds_visible_rows_then_jumps_to_the_latest_record() {
    let (app, _notices) = crate::core::events::record_notices();
    let (events, bg_rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Closed, bg_rx, None),
        ..Default::default()
    };
    let theme = ThemeConfig::default();
    let mut config = crate::core::config::ConfigStore::default();
    let mut layout = Terminal::layout();
    let mut screen = TestUi::new();
    let mut frame = |screen: &mut TestUi, input| {
        t.handle_background_events(&app);
        screen.frame(input, |ui| {
            theme.apply(ui);
            crate::modules::serial_controls(&mut config, |prefs, capture| {
                t.show_content(ui, &theme, &app, &mut layout, prefs, capture);
            });
        });
        t.records.lines().len()
    };
    let now = Local::now();
    let append = |start| {
        for n in start..start + 100 {
            events.data(
                CaptureDirection::Rx,
                now,
                format!("row-{n}\n").as_bytes(),
                None,
            );
        }
    };
    append(0);
    assert_eq!(frame(&mut screen, vec![]), 100);
    assert!(screen.node("row-99").is_some());
    let disable = screen.click(tr!(settings.auto_scroll));
    frame(&mut screen, vec![disable]);
    append(100);
    assert_eq!(frame(&mut screen, vec![]), 200);
    assert!(screen.node("row-99").is_some());
    assert!(screen.node("row-199").is_none());
    let enable = screen.click(tr!(settings.auto_scroll));
    frame(&mut screen, vec![enable]);
    assert!(screen.node("row-199").is_some());
    assert!(screen.node("row-99").is_none());
}

#[test]
fn auto_scroll_off_keeps_the_view_on_retained_rows_after_eviction() {
    let (app, _notices) = crate::core::events::record_notices();
    let (events, bg_rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, bg_rx, None),
        ..Default::default()
    };
    let theme = ThemeConfig::default();
    let mut prefs = SerialPreferences::default();
    let mut screen = TestUi::new();
    let now = Local::now();
    let mut render = |screen: &mut TestUi, range: std::ops::Range<usize>, follow| {
        for n in range {
            events.data(
                CaptureDirection::Rx,
                now,
                format!("row-{}\nrow-{}\n", n * 2, n * 2 + 1).as_bytes(),
                None,
            );
        }
        prefs.auto_scroll = follow;
        t.handle_background_events(&app);
        t.records.refresh_rx_display(prefs);
        screen.frame(vec![], |ui| {
            theme.apply(ui);
            t.records
                .show(t.connection.connected(), ui, &theme, &app, &mut prefs);
        });
        assert_eq!(t.records.omitted(), (0, 0));
    };
    render(&mut screen, 0..5000, true);
    render(&mut screen, 0..0, false);
    assert!(screen.node("row-9999").is_some());
    render(&mut screen, 5000..5100, false);
    assert!(screen.node("row-9999").is_some());
    assert!(screen.node("row-10199").is_none());
    render(&mut screen, 5100..10100, false);
    assert!(screen.node("row-10200").is_some());
    render(&mut screen, 0..0, true);
    assert!(screen.node("row-20199").is_some());
}

#[test]
fn deleting_draft_text_does_not_change_an_in_flight_send() {
    let (app, _notices) = crate::core::events::record_notices();
    let (bg_tx, requests) = flume::bounded(1);
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, Default::default(), Some(bg_tx)),
        draft: Draft::with_text("01 FF".into()),
        ..Default::default()
    };
    let mut prefs = SerialPreferences {
        send_format: DisplayMode::Hex,
        append_crlf: true,
        ..Default::default()
    };
    t.draft.send_data(&t.connection, &app, prefs);
    let mut screen = TestUi::new();
    let theme = ThemeConfig::default();
    let mut frame = |ui: &mut egui::Ui| {
        theme.apply(ui);
        t.draft.show(&t.connection, ui, &theme, &app, &mut prefs);
    };
    screen.frame(vec![], &mut frame);
    screen.frame(vec![screen.replace("01 FF", "")], frame);
    assert_eq!(t.draft.text(), "");
    assert_eq!(prefs.send_format, DisplayMode::Hex);
    assert!(prefs.append_crlf && t.draft.send_pending());
    assert_eq!(requests.try_recv().unwrap().bytes, [1, 255, 13, 10]);
    assert!(t.draft.interrupted().is_some());
    assert_eq!(t.draft.text(), "");
    assert!(!t.draft.send_pending());
    assert!(requests.is_empty());
}

#[test]
fn interruption_keeps_current_input_and_settings_without_adding_actions() {
    let (app, _notices) = crate::core::events::record_notices();
    let (bg_tx, requests) = flume::bounded(1);
    let (events, rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, rx, Some(bg_tx)),
        draft: Draft::with_text("01 FF".into()),
        ..Default::default()
    };
    let mut prefs = SerialPreferences::default();
    let theme = ThemeConfig::default();
    let mut screen = TestUi::new();
    let mut buttons = |t: &mut Terminal, prefs: &mut SerialPreferences| {
        screen.frame(vec![], |ui| {
            theme.apply(ui);
            t.draft.show(&t.connection, ui, &theme, &app, prefs);
        });
        screen
            .nodes()
            .filter(|n| n.role() == egui::accesskit::Role::Button)
            .count()
    };
    let initial = buttons(&mut t, &mut prefs);
    let sent = SerialPreferences {
        send_format: DisplayMode::Hex,
        append_crlf: true,
        ..Default::default()
    };
    t.draft.send_data(&t.connection, &app, sent);
    assert_eq!(requests.try_recv().unwrap().bytes, [1, 255, 13, 10]);
    t.draft.replace_draft("next".into());
    events.control(BackgroundEvent::Closed(None));
    t.handle_background_events(&app);

    assert_eq!(buttons(&mut t, &mut prefs), initial);
    assert_eq!(t.draft.text(), "next");
    t.draft.replace_draft(String::new());
    assert_eq!(buttons(&mut t, &mut prefs), initial);
    assert_eq!(t.draft.text(), "");
    assert_eq!(prefs, SerialPreferences::default());
    assert!(requests.is_empty());
}

#[test]
fn device_and_framing_selectors_apply_the_selected_values() {
    let mut screen = TestUi::new();
    let mut t = Terminal {
        available_ports: vec!["COM1".into(), "COM2".into()],
        selected_port: "COM1".into(),
        ..Default::default()
    };
    let (app, _notices) = crate::core::events::record_notices();
    let theme = ThemeConfig::default();
    let mut prefs = SerialPreferences::default();
    let mut frame = |name: Option<&str>| {
        let events = name.map(|s| screen.click(s)).into_iter().collect();
        screen.frame(events, |ui| {
            theme.apply(ui);
            ui.set_width(300.);
            t.config(ui, &theme, &app, &mut prefs, &Default::default());
        });
    };
    frame(None);
    for (open, select) in [
        ("COM1", "COM2"),
        (tr!(port.common_baud), "9600"),
        ("8", "7"),
        (tr!(port.none), tr!(port.even)),
        ("1", "2"),
        (tr!(port.flow_none), tr!(port.flow_software)),
    ] {
        frame(Some(open));
        frame(None);
        frame(Some(select));
        frame(None);
    }
    frame(Some(tr!(port.dtr)));
    frame(Some(tr!(port.rts)));
    frame(Some(tr!(settings.timestamp)));
    frame(Some(tr!(settings.auto_scroll)));
    frame(Some(tr!(settings.append_crlf)));
    let settings = t.port_settings().unwrap();
    assert_eq!(settings.name, "COM2");
    assert_eq!(settings.baud_rate, 9600);
    assert_eq!(settings.data_bits, serialport::DataBits::Seven);
    assert_eq!(settings.parity, serialport::Parity::Even);
    assert_eq!(settings.stop_bits, serialport::StopBits::Two);
    assert_eq!(settings.flow_control, serialport::FlowControl::Software);
    assert!(settings.dtr && settings.manual_rts);
    assert!(prefs.show_timestamp && prefs.append_crlf && !prefs.auto_scroll);
    assert_eq!(
        t.run_mock_session(&app, &Default::default(), b"OK"),
        serialport::new("COM2", 9600)
            .data_bits(serialport::DataBits::Seven)
            .parity(serialport::Parity::Even)
            .stop_bits(serialport::StopBits::Two)
            .flow_control(serialport::FlowControl::Software)
            .timeout(Duration::from_millis(50))
    );
}

#[test]
fn manual_baud_rate_is_used_and_locked_during_communication() {
    let mut screen = TestUi::new();
    let mut terminal = Terminal {
        available_ports: vec!["COM1".into()],
        selected_port: "COM1".into(),
        ..Default::default()
    };
    let theme = ThemeConfig::default();
    let (app, _notices) = crate::core::events::record_notices();
    let mut frame = |t: &mut Terminal, replace: Option<(&str, &str)>| {
        let events = replace
            .map(|(old, new)| screen.replace(old, new))
            .into_iter()
            .collect();
        screen.frame(events, |ui| {
            theme.apply(ui);
            ui.set_width(300.);
            t.config(
                ui,
                &theme,
                &app,
                &mut Default::default(),
                &Default::default(),
            );
        });
    };
    frame(&mut terminal, None);
    frame(&mut terminal, Some(("115200", "250000")));
    assert_eq!(terminal.port_settings().unwrap().baud_rate, 250000);
    assert_eq!(
        terminal.run_mock_session(&app, &Default::default(), b"OK"),
        serialport::new("COM1", 250000).timeout(Duration::from_millis(50))
    );
    terminal.connection.mock_state(ConnectionState::Open);
    frame(&mut terminal, Some(("250000", "4800")));
    assert_eq!(terminal.port_settings().unwrap().baud_rate, 250000);
}

#[test]
fn settings_overlay_blocks_pending_edits_to_the_underlying_draft() {
    let mut screen = TestUi::new();
    let mut t = Terminal {
        draft: Draft::with_text("original".into()),
        ..Default::default()
    };
    let theme = ThemeConfig::default();
    let (app, _notices) = crate::core::events::record_notices();
    screen.frame(vec![], |ui| {
        theme.apply(ui);
        t.draft
            .show(&t.connection, ui, &theme, &app, &mut Default::default());
    });
    let replace = screen.replace("original", "unexpected");
    screen.frame(vec![replace], |ui| {
        theme.apply(ui);
        ui.disable();
        t.draft
            .show(&t.connection, ui, &theme, &app, &mut Default::default());
    });
    assert_eq!(t.draft.text(), "original");
}

#[test]
fn timestamp_switch_updates_existing_records_without_new_input() {
    let (app, _notices) = crate::core::events::record_notices();
    let (events, bg_rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Closed, bg_rx, None),
        ..Default::default()
    };
    let now = Local::now();
    events.data(CaptureDirection::Rx, now, b"OK\n", None);
    t.handle_background_events(&app);
    t.records.refresh_rx_display(Default::default());
    let mut screen = TestUi::new();
    let theme = ThemeConfig::default();
    let mut prefs = SerialPreferences::default();
    let mut frame = |t: &mut Terminal, click: bool| {
        let input = if click {
            vec![screen.click(tr!(settings.timestamp))]
        } else {
            vec![]
        };
        screen.frame(input, |ui| {
            theme.apply(ui);
            ui.set_width(300.);
            t.config(ui, &theme, &app, &mut prefs, &Default::default());
            t.records.refresh_rx_display(prefs);
        });
    };
    frame(&mut t, false);
    assert_eq!(t.records.lines()[0].text(), "OK");
    frame(&mut t, true);
    assert_eq!(
        t.records.lines()[0].text(),
        format!("{} OK", now.format("[%H:%M:%S.%3f]"))
    );
    frame(&mut t, true);
    assert_eq!(t.records.lines()[0].text(), "OK");
}

#[test]
fn editor_results_do_not_depend_on_frame_boundaries() {
    let preedit = |text: &str| {
        Event::Ime(ImeEvent::Preedit {
            text: text.into(),
            active_range_chars: None,
        })
    };
    let backspace = Event::Key {
        key: Key::Backspace,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    for (events, expected) in [
        (
            vec![
                preedit("ni"),
                backspace.clone(),
                preedit(""),
                ctrl_enter(false),
            ],
            "AT",
        ),
        (
            vec![backspace, preedit("ni"), preedit(""), ctrl_enter(false)],
            "A",
        ),
        (
            vec![
                preedit("ni"),
                Event::Ime(ImeEvent::Commit(tr!(sample.ime).into())),
                ctrl_enter(false),
            ],
            concat!("AT", tr!(sample.ime)),
        ),
    ] {
        for breaks in 0..(1 << (events.len() - 1)) {
            let ctx = egui::Context::default();
            let (app, _notices) = crate::core::events::record_notices();
            let (tx, sent) = flume::bounded(2);
            let mut t = Terminal {
                connection: Connection::mock(ConnectionState::Open, Default::default(), Some(tx)),
                draft: Draft::with_text("AT".into()),
                ..Default::default()
            };
            let prefs = SerialPreferences::default();
            let (id, _) = editor(&ctx, &mut t, &app, prefs, vec![]);
            ctx.memory_mut(|m| m.request_focus(id));
            let mut batch = Vec::new();
            for (i, event) in events.iter().enumerate() {
                batch.push(event.clone());
                if breaks & (1 << i) != 0 || i + 1 == events.len() {
                    editor(&ctx, &mut t, &app, prefs, std::mem::take(&mut batch));
                }
            }
            assert_eq!(t.draft.text(), expected, "frame breaks {breaks:b}");
            assert_eq!(sent.try_recv().unwrap().bytes, expected.as_bytes());
            assert!(sent.is_empty());
        }
    }
}

#[test]
fn a_rejected_shortcut_does_not_consume_a_later_valid_command() {
    let ctx = egui::Context::default();
    let (app, _notices) = crate::core::events::record_notices();
    let (tx, sent) = flume::bounded(2);
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, Default::default(), Some(tx)),
        draft: Draft::with_text("4".into()),
        ..Default::default()
    };
    let prefs = SerialPreferences {
        send_format: DisplayMode::Hex,
        append_crlf: true,
        ..Default::default()
    };
    let (id, _) = editor(&ctx, &mut t, &app, prefs, vec![]);
    ctx.memory_mut(|m| m.request_focus(id));
    let mut release = ctrl_enter(false);
    if let Event::Key { pressed, .. } = &mut release {
        *pressed = false;
    }
    editor(
        &ctx,
        &mut t,
        &app,
        prefs,
        vec![
            ctrl_enter(false),
            release,
            Event::Text("1".into()),
            ctrl_enter(false),
        ],
    );
    assert_eq!(sent.try_recv().unwrap().bytes, b"A\r\n");
    assert!(sent.is_empty());
}

#[test]
fn ordered_input_ime_cancel_keeps_deletion_and_restores_replaced_selection() {
    for (key, modifiers, confirmed) in [
        (Key::Backspace, Modifiers::NONE, "A"),
        (Key::A, Modifiers::CTRL | Modifiers::COMMAND, "AT"),
    ] {
        let ctx = egui::Context::default();
        let (app, _notices) = crate::core::events::record_notices();
        let mut t = Terminal {
            draft: Draft::with_text("AT".into()),
            ..Default::default()
        };
        let prefs = SerialPreferences::default();
        let (id, _) = editor(&ctx, &mut t, &app, prefs, vec![]);
        ctx.memory_mut(|m| m.request_focus(id));
        let preedit = |text: &str| {
            Event::Ime(ImeEvent::Preedit {
                text: text.into(),
                active_range_chars: None,
            })
        };
        editor(
            &ctx,
            &mut t,
            &app,
            prefs,
            vec![
                Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                },
                preedit("ni"),
            ],
        );
        assert_eq!(t.draft.baseline(), Some(confirmed));
        let cancel = if key == Key::A {
            vec![preedit("")]
        } else {
            click(egui::pos2(2., 2.))
        };
        editor(&ctx, &mut t, &app, prefs, cancel);
        editor(&ctx, &mut t, &app, prefs, vec![]);
        assert_eq!(t.draft.text(), confirmed);
        assert!(t.draft.baseline().is_none());
    }
}

#[test]
fn confirmed_text_survives_click_outside_next_composition() {
    for same_frame in [false, true] {
        let ctx = egui::Context::default();
        let (app, _notices) = crate::core::events::record_notices();
        let mut t = Terminal {
            draft: Draft::with_text("AT".into()),
            ..Default::default()
        };
        let prefs = SerialPreferences::default();
        let (id, _) = editor(&ctx, &mut t, &app, prefs, vec![]);
        ctx.memory_mut(|m| m.request_focus(id));
        let preedit = |text: &str| {
            Event::Ime(ImeEvent::Preedit {
                text: text.into(),
                active_range_chars: None,
            })
        };
        editor(&ctx, &mut t, &app, prefs, vec![preedit("ni")]);
        let mut events = vec![
            preedit(""),
            Event::Ime(ImeEvent::Commit(tr!(sample.ime).into())),
        ];
        if same_frame {
            events.push(preedit("hao"));
        }
        editor(&ctx, &mut t, &app, prefs, events);
        if !same_frame {
            editor(&ctx, &mut t, &app, prefs, vec![preedit("hao")]);
        }
        assert_eq!(t.draft.text(), concat!("AT", tr!(sample.ime), "hao"));
        editor(&ctx, &mut t, &app, prefs, click(egui::pos2(2., 2.)));
        editor(&ctx, &mut t, &app, prefs, vec![]);
        assert!(!ctx.memory(|m| m.has_focus(id)));
        assert_eq!(
            t.draft.text(),
            concat!("AT", tr!(sample.ime)),
            "same_frame={same_frame}"
        );
    }
}

#[test]
fn port_selector_defaults_to_first_available_port_and_shows_empty_without_devices() {
    let mut screen = TestUi::new();
    let mut terminal = Terminal::default();
    let (app, _notices) = crate::core::events::record_notices();
    let theme = ThemeConfig::default();
    let mut prefs = SerialPreferences::default();
    let mut draw = |screen: &mut TestUi, t: &mut Terminal| {
        screen.frame(vec![], |ui| {
            theme.apply(ui);
            ui.set_width(300.);
            t.poll_ports(ui.ctx(), &app);
            t.config(ui, &theme, &app, &mut prefs, &Default::default());
        });
    };

    let (tx, rx) = flume::bounded(1);
    terminal.port_scan = Some(rx);
    draw(&mut screen, &mut terminal);
    assert!(screen.node(tr!(port.scanning)).is_some());

    tx.send(Ok(vec!["COM3".into(), "COM4".into()])).unwrap();
    draw(&mut screen, &mut terminal);
    assert_eq!(terminal.selected_port, "COM3");
    assert!(screen.node("COM3").is_some());
    assert!(screen.node(tr!(port.empty)).is_none());

    let (tx, rx) = flume::bounded(1);
    tx.send(Ok(Vec::new())).unwrap();
    terminal.port_scan = Some(rx);
    draw(&mut screen, &mut terminal);
    assert!(terminal.selected_port.is_empty());
    assert!(screen.node(tr!(port.empty)).is_some());
    assert!(screen.node("COM3").is_none());
}

#[test]
fn multi_rule_filter_matches_body_only_and_supports_hex_and_regex() {
    use super::records::filter::{FilterCombine, FilterRule};

    let (app, _notices) = crate::core::events::record_notices();
    let (events, rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, rx, None),
        ..Default::default()
    };
    let now = Local::now();
    events.data(CaptureDirection::Tx, now, b"AT+VER?\r\n", Some((1, true)));
    events.data(CaptureDirection::Rx, now, b"[SENSOR] temp=36.4C\r\n", None);
    events.data(CaptureDirection::Rx, now, b"[SENSOR] temp=36.5C\r\n", None);
    events.data(CaptureDirection::Rx, now, b"[ERROR] timeout\r\n", None);
    t.handle_background_events(&app);

    let stamped = SerialPreferences {
        show_timestamp: true,
        ..Default::default()
    };
    t.records.refresh_rx_display(stamped);

    // Body-only: searching ">>>" or timestamp brackets should not match prefix/timestamp.
    t.records.filter_mut().set_rules(vec![FilterRule {
        id: 1,
        enabled: true,
        exclude: false,
        query: ">>>".into(),
    }]);
    assert!(t.records.visible_texts(stamped).is_empty());

    // Multi-rule OR + exclude: SENSOR or ERROR, excluding 36.4
    t.records.filter_mut().set_rules(vec![
        FilterRule {
            id: 1,
            enabled: true,
            exclude: false,
            query: "sensor".into(),
        },
        FilterRule {
            id: 2,
            enabled: true,
            exclude: false,
            query: "ERROR".into(),
        },
        FilterRule {
            id: 3,
            enabled: true,
            exclude: true,
            query: "36.4".into(),
        },
    ]);
    t.records
        .filter_mut()
        .set_options(FilterCombine::Any, false, false, true);
    let shown = t.records.visible_texts(stamped);
    assert_eq!(shown.len(), 2);
    assert!(shown[0].ends_with("[SENSOR] temp=36.5C"));
    assert!(shown[1].ends_with("[ERROR] timeout"));

    // Match case enabled: lowercase "sensor" no longer matches "[SENSOR]"
    t.records
        .filter_mut()
        .set_options(FilterCombine::Any, true, false, true);
    let shown = t.records.visible_texts(stamped);
    assert_eq!(shown.len(), 1);
    assert!(shown[0].ends_with("[ERROR] timeout"));

    // Combine All: require both "SENSOR" and "36.5"
    t.records.filter_mut().set_rules(vec![
        FilterRule {
            id: 1,
            enabled: true,
            exclude: false,
            query: "SENSOR".into(),
        },
        FilterRule {
            id: 2,
            enabled: true,
            exclude: false,
            query: "36.5".into(),
        },
    ]);
    t.records
        .filter_mut()
        .set_options(FilterCombine::All, true, false, true);
    let shown = t.records.visible_texts(stamped);
    assert_eq!(shown.len(), 1);
    assert!(shown[0].ends_with("[SENSOR] temp=36.5C"));

    // Regex mode + invalid regex tolerance: invalid rule records error and does not block valid rule
    t.records.filter_mut().set_rules(vec![
        FilterRule {
            id: 1,
            enabled: true,
            exclude: false,
            query: r"temp=\d+\.\d+".into(),
        },
        FilterRule {
            id: 2,
            enabled: true,
            exclude: false,
            query: "[invalid".into(),
        },
    ]);
    t.records
        .filter_mut()
        .set_options(FilterCombine::Any, false, true, true);
    assert!(t.records.filter_mut().rule_errors(DisplayMode::Ascii)[0].is_none());
    assert!(t.records.filter_mut().rule_errors(DisplayMode::Ascii)[1].is_some());
    assert_eq!(t.records.visible_texts(stamped).len(), 2);

    // HEX mode relaxed matching ("4154" matches "41 54 2B ...")
    let hex_prefs = SerialPreferences {
        receive_format: DisplayMode::Hex,
        show_timestamp: false,
        ..Default::default()
    };
    t.records.refresh_rx_display(hex_prefs);
    t.records.filter_mut().set_rules(vec![FilterRule {
        id: 1,
        enabled: true,
        exclude: false,
        query: "4154".into(),
    }]);
    t.records
        .filter_mut()
        .set_options(FilterCombine::Any, false, false, true);
    let shown = t.records.visible_texts(hex_prefs);
    assert_eq!(shown.len(), 1);
    assert!(shown[0].starts_with(">>> 41 54"));

    // Highlight range calculation skips prefix and merges overlapping hits
    let mut ranges = Vec::new();
    let first = t.records.lines()[0].clone();
    t.records
        .filter_mut()
        .highlighter(DisplayMode::Hex)
        .collect(&first, 0..first.text().len(), &mut ranges);
    assert_eq!(ranges, vec![4..9]);
}

#[test]
fn filter_works_while_paused_copies_only_matches_and_tracks_drawer_badge() {
    use super::records::filter::FilterRule;

    let mut screen = TestUi::new();
    let (app, _notices) = crate::core::events::record_notices();
    let (events, rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, rx, None),
        ..Default::default()
    };
    let mut layout = Terminal::layout();
    let theme = ThemeConfig::default();
    let mut prefs = SerialPreferences::default();
    let now = Local::now();
    events.data(CaptureDirection::Rx, now, b"alpha\nbeta\ngamma\n", None);
    t.handle_background_events(&app);
    t.records.refresh_rx_display(prefs);

    // Pause display, then open filter via Ctrl+F and filter for "beta"
    t.records.set_paused(true, prefs);
    events.data(CaptureDirection::Rx, now, b"beta-new\n", None);
    t.handle_background_events(&app);

    let ctrl_f = Event::Key {
        key: Key::F,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::COMMAND,
    };
    screen.frame(vec![ctrl_f], |ui| {
        theme.apply(ui);
        t.show_content(
            ui,
            &theme,
            &app,
            &mut layout,
            &mut prefs,
            &Default::default(),
        );
    });
    assert!(t.title_tools(prefs)[0].active);
    assert!(!t.title_tools(prefs)[0].badge);
    // Filter starts empty until the user clicks "Add rule".
    assert!(screen.node(tr!(filter.include)).is_none());
    assert!(screen.node(tr!(filter.add_rule)).is_some());

    // Clicking "Add rule" adds one rule, clicking mode toggles include/exclude, and removing empties the list.
    for event in [Some(screen.click(tr!(filter.add_rule))), None] {
        screen.frame(event.into_iter().collect(), |ui| {
            theme.apply(ui);
            t.show_content(
                ui,
                &theme,
                &app,
                &mut layout,
                &mut prefs,
                &Default::default(),
            );
        });
    }
    assert!(screen.node(tr!(filter.include)).is_some());
    for event in [Some(screen.click(tr!(filter.include))), None] {
        screen.frame(event.into_iter().collect(), |ui| {
            theme.apply(ui);
            t.show_content(
                ui,
                &theme,
                &app,
                &mut layout,
                &mut prefs,
                &Default::default(),
            );
        });
    }
    assert!(screen.node(tr!(filter.exclude)).is_some());
    for event in [Some(screen.click(tr!(filter.remove_rule))), None] {
        screen.frame(event.into_iter().collect(), |ui| {
            theme.apply(ui);
            t.show_content(
                ui,
                &theme,
                &app,
                &mut layout,
                &mut prefs,
                &Default::default(),
            );
        });
    }
    assert!(screen.node(tr!(filter.exclude)).is_none());
    assert!(screen.node(tr!(filter.include)).is_none());

    t.records.filter_mut().set_rules(vec![FilterRule {
        id: 1,
        enabled: true,
        exclude: false,
        query: "beta".into(),
    }]);
    // While paused, only the frozen "beta" matches, not the unrefreshed "beta-new".
    assert_eq!(t.records.visible_texts(prefs), vec!["beta"]);

    // Closing filter drawer while a rule is active turns on the title bar badge.
    t.toggle_title_tool(0);
    assert!(!t.title_tools(prefs)[0].active);
    assert!(t.title_tools(prefs)[0].badge);

    // Copy action copies only filtered rows.
    screen.frame(vec![], |ui| {
        theme.apply(ui);
        t.show_content(
            ui,
            &theme,
            &app,
            &mut layout,
            &mut prefs,
            &Default::default(),
        );
    });
    let copy_event = screen.click(tr!(records.copy));
    let commands = screen.frame(vec![copy_event], |ui| {
        theme.apply(ui);
        t.show_content(
            ui,
            &theme,
            &app,
            &mut layout,
            &mut prefs,
            &Default::default(),
        );
    });
    assert!(commands
        .iter()
        .any(|c| matches!(c, OutputCommand::CopyText(text) if text == "beta")));

    // Non-matching query displays the no-match empty state.
    t.records.filter_mut().set_rules(vec![FilterRule {
        id: 1,
        enabled: true,
        exclude: false,
        query: "zzz".into(),
    }]);
    screen.frame(vec![], |ui| {
        theme.apply(ui);
        t.show_content(
            ui,
            &theme,
            &app,
            &mut layout,
            &mut prefs,
            &Default::default(),
        );
    });
    assert!(screen
        .node(tr!(filter.no_match))
        .unwrap()
        .description()
        .is_none());

    // Resuming picks up "beta-new" incrementally when filter matches it.
    t.records.filter_mut().set_rules(vec![FilterRule {
        id: 1,
        enabled: true,
        exclude: false,
        query: "beta".into(),
    }]);
    t.records.set_paused(false, prefs);
    assert_eq!(t.records.visible_texts(prefs), vec!["beta", "beta-new"]);
}

#[test]
fn resuming_filtered_display_uses_the_new_rows_on_the_first_frame() {
    use super::records::filter::FilterRule;

    let (app, _notices) = crate::core::events::record_notices();
    let theme = ThemeConfig::default();
    let now = Local::now();
    // Evict the original packet. The old index can be out of bounds or point to a non-match.
    for (first, expected) in [
        (b"x".as_slice(), tr!(filter.no_match)),
        (b"hit-new\n", "hit-new"),
    ] {
        let mut screen = TestUi::new();
        let mut prefs = SerialPreferences::default();
        let mut records = Records::default();
        records.record(
            CaptureDirection::Rx,
            now,
            b"other\nhit-old\n".to_vec(),
            None,
        );
        records.refresh_rx_display(prefs);
        records.filter_mut().set_rules(vec![FilterRule {
            id: 1,
            enabled: true,
            exclude: false,
            query: "hit".into(),
        }]);
        records.set_paused(true, prefs);
        records.record(CaptureDirection::Rx, now, first.to_vec(), None);
        for _ in 1..5000 {
            records.record(CaptureDirection::Rx, now, vec![b'x'], None);
        }
        let mut draw = |ui: &mut egui::Ui| {
            theme.apply(ui);
            records.show(true, ui, &theme, &app, &mut prefs);
        };
        screen.frame(vec![], &mut draw);
        assert!(screen.node("hit-old").is_some());
        assert!(screen.node(tr!(records.history_limit)).is_none());
        let resume = screen.click(tr!(records.resume));
        screen.frame(vec![resume], &mut draw);
        assert!(screen.node(tr!(records.history_limit)).is_some());
        assert!(screen.node(expected).is_some());
        assert!(!records.paused());
        assert_eq!(records.lines().len(), if first == b"x" { 1 } else { 2 });
        assert_eq!(
            records.totals(),
            ((b"other\nhit-old\n".len() + first.len() + 4999) as u64, 0)
        );
    }
}

#[test]
fn filter_panel_edits_update_records_and_header_in_the_same_frame() {
    use super::records::filter::FilterRule;

    let mut screen = TestUi::new();
    let (app, _notices) = crate::core::events::record_notices();
    let (events, rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Closed, rx, None),
        ..Default::default()
    };
    let mut layout = Terminal::layout();
    let theme = ThemeConfig::default();
    let mut prefs = SerialPreferences::default();
    events.data(CaptureDirection::Rx, Local::now(), b"alpha\nbeta\n", None);
    t.handle_background_events(&app);
    t.records.refresh_rx_display(prefs);
    t.records.filter_mut().set_rules(vec![FilterRule {
        id: 1,
        enabled: true,
        exclude: false,
        query: "beta".into(),
    }]);
    t.open_filter();

    let mut step = |screen: &mut TestUi, t: &mut Terminal, events: Vec<Event>| {
        screen.frame(events, |ui| {
            theme.apply(ui);
            t.show_content(
                ui,
                &theme,
                &app,
                &mut layout,
                &mut prefs,
                &Default::default(),
            );
        });
    };

    step(&mut screen, &mut t, vec![]);
    assert!(screen.node("alpha").is_none());
    assert!(screen.node("beta").is_some());
    assert!(screen.node("1 / 2").is_some());

    // Disabling the only active rule must immediately reveal "alpha" and hide the match count
    // without leaving a stale frame on screen.
    let toggle = screen.click(tr!(filter.toggle_rule));
    step(&mut screen, &mut t, vec![toggle]);
    assert!(screen.node("alpha").is_some());
    assert!(screen.node("1 / 2").is_none());

    // Re-enabling must immediately filter "alpha" back out and restore "1 / 2".
    let toggle = screen.click(tr!(filter.toggle_rule));
    step(&mut screen, &mut t, vec![toggle]);
    assert!(screen.node("alpha").is_none());
    assert!(screen.node("1 / 2").is_some());

    // Collapsing the drawer must hide the filter panel immediately in the same frame.
    let collapse = screen.click(tr!(filter.collapse));
    step(&mut screen, &mut t, vec![collapse]);
    assert!(screen.node(tr!(filter.collapse)).is_none());
    assert!(!t.title_tools(prefs)[0].active);
    assert!(t.title_tools(prefs)[0].badge);
}

#[test]
fn schedule_drawer_manages_items_sends_and_stops_on_disconnect() {
    use super::schedule::ScheduleItem;

    let mut screen = TestUi::new();
    let (app, notices) = crate::core::events::record_notices();
    let (events, bg_rx) = serial::event_channel(Wake::default());
    let (bg_tx, requests) = flume::bounded(2);
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, bg_rx, Some(bg_tx)),
        ..Default::default()
    };
    let mut layout = Terminal::layout();
    let theme = ThemeConfig::default();
    let mut prefs = SerialPreferences::default();

    let mut step = |screen: &mut TestUi, t: &mut Terminal, input: Vec<Event>| {
        screen.frame(input, |ui| {
            theme.apply(ui);
            t.handle_background_events(&app);
            t.poll_schedule(ui.ctx(), &app);
            t.show_content(
                ui,
                &theme,
                &app,
                &mut layout,
                &mut prefs,
                &Default::default(),
            );
        });
    };

    // Open schedule drawer via title tool index 1.
    t.toggle_title_tool(1);
    step(&mut screen, &mut t, vec![]);
    assert!(t.title_tools(Default::default())[1].active);
    assert!(!t.title_tools(Default::default())[1].badge);
    assert!(screen.node(tr!(schedule.add_item)).is_some());

    // Add an item, toggle UTF-8 -> HEX, then remove it.
    let add = screen.click(tr!(schedule.add_item));
    step(&mut screen, &mut t, vec![add]);
    step(&mut screen, &mut t, vec![]);
    assert_eq!(t.schedule.items().len(), 1);
    assert!(screen.node(tr!(schedule.switch_to_hex)).is_some());
    step(&mut screen, &mut t, vec![Event::Text("AT".into())]);
    assert_eq!(t.schedule.start_disabled_reason(&t.connection), None);

    let to_hex = screen.click(tr!(schedule.switch_to_hex));
    step(&mut screen, &mut t, vec![to_hex]);
    step(&mut screen, &mut t, vec![]);
    assert_eq!(t.schedule.items()[0].format, DisplayMode::Hex);
    assert_eq!(
        t.schedule.start_disabled_reason(&t.connection),
        Some(tr!(draft.invalid_hex))
    );

    let remove = screen.click(tr!(schedule.remove_item));
    step(&mut screen, &mut t, vec![remove]);
    step(&mut screen, &mut t, vec![]);
    assert!(t.schedule.items().is_empty());

    // Configure an item and trigger one-shot send before starting the timer.
    t.schedule
        .set_items(vec![ScheduleItem::command("AT+PING", "200", "2")]);
    t.schedule.set_append_crlf(true);
    step(&mut screen, &mut t, vec![]);

    let once = screen.click(tr!(schedule.send_once));
    step(&mut screen, &mut t, vec![once]);
    assert_eq!(requests.try_recv().unwrap().bytes, b"AT+PING\r\n");
    assert!(t.draft.send_pending());
    events.control(BackgroundEvent::SendDrained(serial::SendOrigin::Manual));
    step(&mut screen, &mut t, vec![]);
    assert!(!t.draft.send_pending());

    // Start timed sending, collapse drawer -> badge turns on while running.
    let start = screen.click(tr!(schedule.start));
    step(&mut screen, &mut t, vec![start]);
    assert!(t.schedule.is_running());
    assert_eq!(requests.try_recv().unwrap().bytes, b"AT+PING\r\n");
    let run_id = t.schedule.active_run_id().unwrap();

    t.toggle_title_tool(1);
    assert!(!t.title_tools(Default::default())[1].active);
    assert!(t.title_tools(Default::default())[1].badge);

    // Manual send works alongside scheduled run without corrupting scheduled state.
    t.draft.replace_draft("MANUAL".into());
    t.draft
        .send_data(&t.connection, &app, SerialPreferences::default());
    assert_eq!(requests.try_recv().unwrap().bytes, b"MANUAL");
    events.control(BackgroundEvent::SendDrained(serial::SendOrigin::Manual));
    step(&mut screen, &mut t, vec![]);
    assert!(!t.draft.send_pending());
    assert!(t.schedule.is_running());

    // Reopen the panel and verify progress after the packet drains.
    t.toggle_title_tool(1);
    events.control(BackgroundEvent::SendDrained(serial::SendOrigin::Scheduled(
        run_id,
    )));
    step(&mut screen, &mut t, vec![]);
    assert!(screen.node("1 / 2").is_some());
    t.toggle_title_tool(1);

    // Unexpected disconnect stops scheduled sending and reconnect does not auto-resume.
    events.control(BackgroundEvent::Closed(None));
    step(&mut screen, &mut t, vec![]);
    assert!(!t.schedule.is_running());
    assert!(!t.title_tools(Default::default())[1].badge);
    assert!(notices
        .try_iter()
        .any(|n| n.is_error && n.text.contains(tr!(schedule.disconnected))));

    events.control(BackgroundEvent::Opened("COM3".into()));
    step(&mut screen, &mut t, vec![]);
    assert!(!t.schedule.is_running());
}

#[test]
fn filter_badge_requires_an_effective_rule() {
    use super::records::filter::{FilterCombine, FilterRule};
    let mut t = Terminal::default();
    for (mode, query, regex, expected) in [
        (DisplayMode::Ascii, "[", true, false),
        (DisplayMode::Hex, "  ", false, false),
        (DisplayMode::Ascii, "A", false, true),
        (DisplayMode::Ascii, "", false, false),
    ] {
        let prefs = SerialPreferences {
            receive_format: mode,
            ..Default::default()
        };
        t.records.filter_mut().set_rules(vec![FilterRule {
            id: 1,
            enabled: true,
            exclude: false,
            query: query.into(),
        }]);
        t.records
            .filter_mut()
            .set_options(FilterCombine::Any, false, regex, true);
        t.records.refresh_rx_display(prefs);
        assert_eq!(t.records.filter_mut().is_filtering(mode), expected);
        assert_eq!(t.title_tools(prefs)[0].badge, expected);
    }
    let ascii = SerialPreferences {
        receive_format: DisplayMode::Ascii,
        ..Default::default()
    };
    let hex = SerialPreferences {
        receive_format: DisplayMode::Hex,
        ..ascii
    };
    t.records.filter_mut().set_rules(vec![FilterRule {
        id: 1,
        enabled: true,
        exclude: false,
        query: "  ".into(),
    }]);
    t.records.set_paused(true, ascii);
    assert!(t.title_tools(hex)[0].badge);
    t.records.set_paused(false, hex);
    assert!(!t.title_tools(hex)[0].badge);
    t.records.filter_mut().set_rules(vec![
        FilterRule {
            id: 1,
            enabled: true,
            exclude: false,
            query: "[".into(),
        },
        FilterRule {
            id: 2,
            enabled: true,
            exclude: false,
            query: "B".into(),
        },
    ]);
    t.records
        .filter_mut()
        .set_options(FilterCombine::Any, false, true, true);
    assert!(t.title_tools(ascii)[0].badge);
}

#[test]
fn dense_highlights_are_bounded_on_a_long_record() {
    use super::records::filter::FilterRule;
    let mut t = Terminal::default();
    let now = Local::now();
    for _ in 0..1024 {
        t.records
            .record(CaptureDirection::Rx, now, vec![b'A'; 1024], None);
    }
    let prefs = SerialPreferences {
        receive_format: DisplayMode::Ascii,
        show_timestamp: false,
        ..Default::default()
    };
    t.records.refresh_rx_display(prefs);
    let line = t.records.lines()[0].clone();
    assert_eq!(line.body().len(), 1 << 20);
    for count in [1, 64] {
        t.records.filter_mut().set_rules(
            (0..count)
                .map(|id| FilterRule {
                    id,
                    enabled: true,
                    exclude: false,
                    query: "A".into(),
                })
                .collect(),
        );
        assert_eq!(t.records.visible_texts(prefs)[0].len(), 1 << 20);
        let mut ranges = Vec::new();
        let mut highlighter = t.records.filter_mut().highlighter(DisplayMode::Ascii);
        for start in [0, 500_000, (1 << 20) - 120] {
            ranges.clear();
            let span = start..start + 120;
            highlighter.collect(&line, span.clone(), &mut ranges);
            assert_eq!(ranges.as_slice(), std::slice::from_ref(&span));
            assert!(ranges.capacity() <= 8, "capacity {}", ranges.capacity());
        }
    }
}
