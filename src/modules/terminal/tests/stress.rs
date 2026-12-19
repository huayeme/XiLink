use super::*;

#[test]
fn a_sustained_stream_keeps_only_the_latest_5000_packets() {
    let (app, _notices) = crate::core::events::record_notices();
    let ctx = egui::Context::default();
    let (events, bg_rx) = serial::event_channel(ctx.clone().into());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Closed, bg_rx, None),
        ..Default::default()
    };
    let now = Local::now();
    for batch in 0..128 {
        for index in 0..256 {
            let byte = b'A' + ((batch * 256 + index) % 26) as u8;
            events.data(CaptureDirection::Rx, now, &[byte; 1024], None);
        }
        t.handle_background_events(&app, Default::default());
        let frame =
            t.records.last_refresh().unwrap_or_else(Instant::now) + Duration::from_millis(41);
        t.records.refresh_rx_frame(&ctx, frame, Default::default());
        assert_eq!(t.records.lines().len(), ((batch + 1) * 256).min(5000));
    }
    assert_eq!(t.records.totals().0, 32 * 1024 * 1024);
    assert_eq!(t.records.omitted().0, 0);
    let (a, b) = t.records.packets();
    assert_eq!(a.len() + b.len(), 5000);
    for (index, line) in t.records.lines().iter().enumerate() {
        let byte = b'A' + ((32768 - 5000 + index) % 26) as u8;
        assert_eq!(line.text().as_bytes(), &[byte; 1024]);
    }
}

#[test]
fn large_history_schedules_the_remaining_frame_delay_and_shows_the_final_packet() {
    let (app, _notices) = crate::core::events::record_notices();
    let ctx = egui::Context::default();
    let (events, bg_rx) = serial::event_channel(ctx.clone().into());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Closed, bg_rx, None),
        ..Default::default()
    };
    let now = Local::now();
    for _ in 0..257 {
        events.data(CaptureDirection::Rx, now, b"row\n", None);
    }
    t.handle_background_events(&app, Default::default());
    t.records
        .refresh_rx_frame(&ctx, Instant::now(), Default::default());
    assert_eq!(t.records.lines().len(), 257);
    let last = t.records.last_refresh().unwrap();
    events.data(CaptureDirection::Rx, now, b"final\n", None);
    t.handle_background_events(&app, Default::default());

    let (tx, delays) = flume::unbounded();
    ctx.set_repaint_observer(move |request| {
        let _ = tx.send(request.delay);
    });
    t.records
        .refresh_rx_frame(&ctx, last + Duration::from_millis(10), Default::default());
    assert_eq!(delays.try_recv().unwrap(), Duration::from_millis(30));
    assert_eq!(t.records.lines().len(), 257);
    assert_eq!(t.records.totals().0, 257 * 4 + 6);
    // No new bytes arrive to trigger another refresh.
    t.records
        .refresh_rx_frame(&ctx, last + Duration::from_millis(41), Default::default());
    assert_eq!(t.records.lines().len(), 258);
    assert_eq!(t.records.lines().last().unwrap().text(), "final");
    assert!(!t.records.dirty());
}

#[test]
fn tiny_packet_overload_keeps_exact_totals_and_delivers_control_events() {
    let (app, _notices) = crate::core::events::record_notices();
    let (events, bg_rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Open, bg_rx, None),
        ..Default::default()
    };
    let now = Local::now();
    for _ in 0..100_000 {
        events.data(CaptureDirection::Rx, now, b"a", None);
    }
    events.control(BackgroundEvent::Closed(None));
    t.handle_background_events(&app, Default::default());
    assert_eq!(t.connection.state(), ConnectionState::Closed);
    assert_eq!(t.records.totals().0, 100_000);
    assert_eq!(t.records.omitted().0, 95_000);
    t.records.clear_records();
    assert_eq!((t.records.totals().0, t.records.omitted().0), (0, 0));
}

#[test]
fn switching_format_and_timestamp_rebuilds_the_same_retained_packets() {
    let (app, _notices) = crate::core::events::record_notices();
    let (events, bg_rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Closed, bg_rx, None),
        ..Default::default()
    };
    let now = Local::now();
    events.data(CaptureDirection::Rx, now, b"OK\r\n", None);
    events.data(CaptureDirection::Tx, now, b"AT", Some((1, true)));
    t.handle_background_events(&app, Default::default());
    t.records.refresh_rx_display(Default::default());
    assert_eq!(t.records.lines()[0].text(), "OK");
    t.records.refresh_rx_display(SerialPreferences {
        receive_format: DisplayMode::Hex,
        show_timestamp: true,
        ..Default::default()
    });
    let prefix = now.format("[%H:%M:%S.%3f]");
    assert_eq!(t.records.lines()[0].text(), format!("{prefix} 4F 4B 0D 0A"));
    assert_eq!(t.records.lines()[1].text(), format!("{prefix} >>> 41 54"));
    t.records.refresh_rx_display(Default::default());
    assert_eq!(t.records.lines()[1].text(), ">>> AT");
    assert_eq!(t.records.totals(), (4, 2));
}
