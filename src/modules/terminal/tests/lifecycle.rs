use super::*;
use xilink_i18n::tr;

impl Terminal {
    pub(crate) fn select_mock_port(&mut self) {
        self.selected_port = "mock".into();
        let (tx, scan) = flume::bounded(1);
        tx.send(Ok(vec!["mock".to_owned()])).unwrap();
        self.initial_port_scan = false;
        self.port_scan = Some(scan);
    }
}

#[test]
fn restart_requires_a_closed_serial_connection() {
    let mut t = Terminal::default();
    assert!(t.ready_for_restart());
    for state in [
        ConnectionState::Opening,
        ConnectionState::Open,
        ConnectionState::Closing,
    ] {
        t.connection.mock_state(state);
        assert!(!t.ready_for_restart());
    }
}

#[test]
fn startup_uses_standard_port_defaults() {
    let terminal = Terminal::new(HistoryPreferences::default());
    assert!(terminal.initial_port_scan);
    assert_eq!(terminal.baud_rate_str, "115200");
    assert_eq!(terminal.data_bits, serialport::DataBits::Eight);
    assert_eq!(terminal.parity, serialport::Parity::None);
    assert_eq!(terminal.stop_bits, serialport::StopBits::One);
    assert_eq!(terminal.flow_control, serialport::FlowControl::None);
    assert!(!terminal.dtr && !terminal.manual_rts);
}

#[test]
fn live_preferences_reformat_history_respect_pause_and_change_the_next_send() {
    let (app, _notices) = crate::core::events::record_notices();
    let (events, bg_rx) = serial::event_channel(Wake::default());
    let (bg_tx, sends) = flume::bounded(1);
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, bg_rx, Some(bg_tx)),
        draft: Draft::with_text("41".into()),
        ..Default::default()
    };
    let now = Local::now();
    events.data(CaptureDirection::Rx, now, b"OK", None);
    t.handle_background_events(&app);
    t.records.refresh_rx_display(Default::default());
    assert_eq!(t.records.lines()[0].text(), "OK");
    let prefs = SerialPreferences {
        receive_format: DisplayMode::Hex,
        send_format: DisplayMode::Hex,
        show_timestamp: true,
        append_crlf: true,
        ..Default::default()
    };
    t.records.refresh_rx_display(prefs);
    let formatted = format!("{} 4F 4B", now.format("[%H:%M:%S.%3f]"));
    assert_eq!(t.records.lines()[0].text(), formatted);
    t.draft.send_data(&t.connection, &app, prefs);
    assert_eq!(sends.try_recv().unwrap().bytes, b"A\r\n");
    t.records.set_paused(true, prefs);
    t.records.set_paused(true, Default::default());
    assert_eq!(
        t.records.display_format(Default::default()),
        (DisplayMode::Hex, true)
    );
    t.records.refresh_rx_display(Default::default());
    assert_eq!(t.records.lines()[0].text(), formatted);
    t.records.set_paused(false, Default::default());
    assert_eq!(t.records.lines()[0].text(), "OK");
}

#[test]
fn port_scans_preserve_user_choice_and_never_switch_a_live_connection() {
    let ctx = egui::Context::default();
    let (app, notices) = crate::core::events::record_notices();
    let mut t = Terminal::default();
    let scan = |t: &mut Terminal, notify, ports: &[&str]| {
        let (tx, rx) = flume::bounded(1);
        tx.send(Ok(ports.iter().map(|p| p.to_string()).collect()))
            .unwrap();
        t.port_scan = Some(rx);
        t.notify_port_scan = notify;
        t.poll_ports(&ctx, &app);
        assert!(t.port_scan.is_none());
    };
    scan(&mut t, false, &["COM3", "COM4"]);
    assert!(notices.is_empty());
    assert_eq!(t.selected_port, "COM3");
    assert_eq!(t.port_settings().unwrap().name, "COM3");
    t.selected_port = "COM4".into();
    scan(&mut t, true, &["COM3", "COM4"]);
    assert_eq!(t.selected_port, "COM4");
    t.connection.mock_state(ConnectionState::Open);
    scan(&mut t, true, &["COM5"]);
    assert_eq!(t.selected_port, "COM4");
    let (events, rx) = serial::event_channel(Wake::default());
    t.connection = Connection::mock(ConnectionState::Open, rx, None);
    events.control(BackgroundEvent::Closed(None));
    t.handle_background_events(&app);
    assert_eq!(t.selected_port, "COM5");
    scan(&mut t, true, &[]);
    assert!(t.selected_port.is_empty());
    assert!(matches!(t.port_settings(), Err(message) if message == tr!(serial.connect_device)));
    scan(&mut t, true, &["COM6", "COM7"]);
    assert_eq!(t.selected_port, "COM6");
    assert_eq!(notices.len(), 4);
}

#[test]
fn no_device_and_invalid_baud_are_rejected_before_spawning_a_worker() {
    let (app, notices) = crate::core::events::record_notices();
    let mut t = Terminal::default();
    t.toggle_port(&app, egui::Context::default(), &Default::default());
    assert!(matches!(
        notices.try_recv(),
        Ok(crate::core::events::Notice { is_error: true, .. })
    ));
    t.selected_port = "mock".into();
    for rate in ["", "0", "-1", "115.2k", "4294967296"] {
        t.baud_rate_str = rate.into();
        t.toggle_port(&app, egui::Context::default(), &Default::default());
        assert_eq!(t.connection.state(), ConnectionState::Closed);
        assert!(!t.connection.has_worker());
        assert!(
            matches!(notices.try_recv(), Ok(crate::core::events::Notice { is_error: true, text }) if text.contains(tr!(serial.invalid_baud)))
        );
    }
}

#[test]
fn closing_with_one_packet_keeps_the_last_data_available_to_copy() {
    let (app, _notices) = crate::core::events::record_notices();
    let (events, rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, rx, None),
        records: Records::new(HistoryPreferences {
            max_packets: 1,
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut prefs = SerialPreferences::default();
    events.data(CaptureDirection::Rx, Local::now(), b"last", None);
    t.handle_background_events(&app);
    t.records.refresh_rx_display(prefs);
    assert_eq!(t.records.visible_texts(prefs), ["last"]);
    t.toggle_port(&app, egui::Context::default(), &Default::default());
    events.control(BackgroundEvent::Closed(None));
    t.handle_background_events(&app);
    assert_eq!(t.connection.state(), ConnectionState::Closed);
    t.records.refresh_rx_display(prefs);
    assert_eq!(t.records.visible_texts(prefs), ["last"]);
    let mut screen = crate::modules::test_ui::TestUi::new();
    let theme = ThemeConfig::default();
    let mut draw = |ui: &mut egui::Ui| {
        theme.apply(ui);
        t.records.show(false, ui, &theme, &app, &mut prefs);
    };
    screen.frame(vec![], &mut draw);
    assert!(screen.node(tr!(records.history_limit)).is_none());
    let copy = screen.click(tr!(records.copy));
    let output = screen.frame(vec![copy], &mut draw);
    assert!(output
        .iter()
        .any(|cmd| matches!(cmd, egui::OutputCommand::CopyText(s) if s == "last")));
}

#[test]
fn open_close_and_reopen_never_join_records_from_different_sessions() {
    let (app, notices) = crate::core::events::record_notices();
    let ctx = egui::Context::default();
    let (events, bg_rx) = serial::event_channel(ctx.clone().into());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Opening, bg_rx, None),
        records: Records::new(HistoryPreferences {
            max_packets: 2,
            ..Default::default()
        }),
        ..Default::default()
    };
    assert!(t.is_connecting());
    events.control(BackgroundEvent::Opened("COM3".into()));
    events.data(CaptureDirection::Rx, Local::now(), b"first", None);
    t.handle_background_events(&app);
    assert!(t.is_open());
    t.toggle_port(&app, ctx.clone(), &Default::default());
    t.toggle_port(&app, ctx, &Default::default());
    assert!(t.connection.close_requested());
    assert!(t.is_closing());
    events.control(BackgroundEvent::Closed(None));
    t.handle_background_events(&app);
    assert_eq!(t.connection.state(), ConnectionState::Closed);
    assert!(
        notices.is_empty(),
        "normal connection changes are status only"
    );
    events.control(BackgroundEvent::Opened("COM4".into()));
    events.data(CaptureDirection::Rx, Local::now(), b"second", None);
    t.handle_background_events(&app);
    t.records.refresh_rx_display(Default::default());
    assert_eq!(
        t.records
            .lines()
            .iter()
            .map(LogLine::text)
            .collect::<Vec<_>>(),
        ["first", "second"]
    );
    drop(events);
    t.handle_background_events(&app);
    assert_eq!(t.connection.state(), ConnectionState::Closed);
    let failure = notices.try_recv().unwrap();
    assert!(failure.is_error);
    assert_eq!(failure.text, tr!(serial.worker_lost));
    assert!(notices.is_empty());
}

#[test]
fn full_and_disconnected_send_queues_do_not_lose_or_lock_the_draft() {
    let (app, notices) = crate::core::events::record_notices();
    let (bg_tx, rx) = flume::bounded(0);
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, Default::default(), Some(bg_tx)),
        draft: Draft::with_text("AT".into()),
        ..Default::default()
    };
    t.draft.send_data(&t.connection, &app, Default::default());
    assert!(!t.draft.send_pending());
    assert!(
        matches!(notices.try_recv(), Ok(crate::core::events::Notice { text, is_error: true }) if text.contains(tr!(serial.queue_full)))
    );
    drop(rx);
    t.draft.send_data(&t.connection, &app, Default::default());
    assert!(!t.draft.send_pending());
    assert_eq!(t.draft.text(), "AT");
    assert!(
        matches!(notices.try_recv(), Ok(crate::core::events::Notice { text, is_error: true }) if text.contains(tr!(serial.disconnected)))
    );
}

#[test]
fn interrupted_send_reports_progress_and_keeps_the_input() {
    let (app, notices) = crate::core::events::record_notices();
    let (bg_tx, _rx) = flume::bounded(1);
    let (events, rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, rx, Some(bg_tx)),
        draft: Draft::with_text("AT".into()),
        ..Default::default()
    };
    t.draft.send_data(&t.connection, &app, Default::default());
    events.control(BackgroundEvent::Closed(None));
    t.handle_background_events(&app);
    assert_eq!(t.draft.text(), "AT");
    assert!(!t.draft.send_pending());
    assert!(
        matches!(notices.try_recv(), Ok(crate::core::events::Notice { text, is_error: true }) if text.contains("0/2"))
    );
}

#[test]
fn text_and_hex_use_byte_limits_and_append_crlf_after_decoding() {
    for invalid in [
        "",
        " ",
        "0",
        "0xFF",
        "FF,00",
        "ZZ",
        tr!(sample.full_width_hex),
    ] {
        assert!(Draft::decode_payload(invalid, DisplayMode::Hex, true).is_err());
    }
    assert_eq!(
        Draft::decode_payload("00 aB\tff\n", DisplayMode::Hex, true).unwrap(),
        [0, 171, 255, 13, 10]
    );
    assert_eq!(
        Draft::decode_payload(concat!(tr!(sample.first), "\n"), DisplayMode::Ascii, true).unwrap(),
        concat!(tr!(sample.first), "\n\r\n").as_bytes()
    );
    let text = tr!(sample.star).repeat(MAX_PAYLOAD_BYTES / 4);
    assert_eq!(
        Draft::decode_payload(&text, DisplayMode::Ascii, false)
            .unwrap()
            .len(),
        256 * 1024
    );
    assert!(Draft::validate_payload(&(text + "x"), DisplayMode::Ascii).is_err());
    let hex = "00  ".repeat(MAX_PAYLOAD_BYTES);
    assert_eq!(
        Draft::decode_payload(&hex, DisplayMode::Hex, false)
            .unwrap()
            .len(),
        256 * 1024
    );
    assert!(Draft::validate_payload(&(hex + " "), DisplayMode::Hex).is_err());
}

#[test]
fn byte_counters_round_and_promote_decimal_units() {
    for (n, expected) in [
        (0, "0 B"),
        (999, "999 B"),
        (1000, "1.00 KB"),
        (1235, "1.24 KB"),
        (999_995, "1.00 MB"),
        (1_000_000_000, "1.00 GB"),
    ] {
        assert_eq!(format_bytes(n), expected);
    }
}

#[test]
fn a_capture_error_at_open_only_appears_in_the_status_bar() {
    let (app, notices) = crate::core::events::record_notices();
    let (events, bg_rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Opening, bg_rx, None),
        ..Default::default()
    };
    t.connection.mock_recording()("directory unavailable");
    events.control(BackgroundEvent::Opened("mock".into()));
    t.handle_background_events(&app);
    assert!(t.is_open());
    assert!(notices.is_empty());
    assert_eq!(
        t.present_capture_error(),
        Some((tr!(status.failed), "directory unavailable"))
    );
}

#[test]
fn status_only_reports_capture_problems_and_identifies_the_previous_session() {
    let (app, _notices) = crate::core::events::record_notices();
    let (_events, rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, rx, None),
        ..Default::default()
    };
    for state in [
        ConnectionState::Closed,
        ConnectionState::Opening,
        ConnectionState::Closing,
        ConnectionState::Open,
    ] {
        t.connection.mock_state(state);
        assert_eq!(t.present_capture_error(), None);
    }
    let fail = t.connection.mock_recording();
    assert_eq!(t.present_capture_error(), None);
    fail("failure");
    t.handle_background_events(&app);
    assert_eq!(
        t.present_capture_error(),
        Some((tr!(status.failed), "failure"))
    );
    t.connection.mock_state(ConnectionState::Closed);
    assert_eq!(
        t.present_capture_error(),
        Some((tr!(status.previous_failed), "failure"))
    );
}

#[test]
fn late_capture_failure_only_belongs_to_the_connection_that_started_it() {
    let (app, _notices) = crate::core::events::record_notices();
    let (_events, rx) = serial::event_channel(Wake::default());
    let mut terminal = Terminal {
        connection: Connection::mock(ConnectionState::Open, rx, None),
        ..Default::default()
    };
    let old = terminal.connection.mock_recording();
    let current = terminal.connection.mock_recording();
    old("previous");
    terminal.handle_background_events(&app);
    assert_eq!(terminal.present_capture_error(), None);
    assert!(terminal.connection.capturing());
    current("current");
    terminal.handle_background_events(&app);
    assert_eq!(
        terminal.present_capture_error(),
        Some((tr!(status.failed), "current"))
    );
}
