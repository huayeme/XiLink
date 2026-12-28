use super::*;

#[test]
fn gaps_and_empty_events_never_consume_packet_capacity() {
    let now = Local::now();
    let prefs = SerialPreferences::default();
    let mut records = Records::new(HistoryPreferences {
        max_packets: 2,
        ..Default::default()
    });
    for (direction, transfer, gap, expected) in [
        (CaptureDirection::Rx, None, (1, 0), vec!["a", "b"]),
        (CaptureDirection::Rx, None, (0, 1), vec!["ab"]),
        (
            CaptureDirection::Tx,
            Some((1, false)),
            (0, 1),
            vec![">>> a", ">>> b"],
        ),
        (
            CaptureDirection::Tx,
            Some((1, false)),
            (1, 0),
            vec![">>> ab"],
        ),
    ] {
        records.clear_records();
        records.record(direction, now, vec![b'a'], transfer);
        records.refresh_rx_display(prefs);
        for _ in 0..100 {
            records.gap(gap.0, gap.1);
            records.record(direction, now, Vec::new(), transfer);
        }
        records.record(direction, now, vec![b'b'], transfer);
        records.end_session();
        records.end_session();
        records.refresh_rx_display(prefs);
        assert_eq!(records.visible_texts(prefs), expected);
        assert_eq!(records.omitted(), (gap.0 * 100, gap.1 * 100));
        let (a, b) = records.packets();
        assert_eq!(a.len() + b.len(), 2);
    }
}

#[test]
fn custom_history_limits_apply_to_rows_and_packets_after_clear() {
    let prefs = SerialPreferences::default();
    let mut t = Terminal::new(HistoryPreferences {
        max_packets: 2,
        max_rows: 3,
    });
    let now = Local::now();
    for _ in 0..2 {
        for data in [b"one\ntwo\n".as_slice(), b"three\nfour\n"] {
            t.records
                .record(CaptureDirection::Rx, now, data.to_vec(), None);
        }
        t.records.refresh_rx_display(prefs);
        assert_eq!(t.records.visible_texts(prefs), ["two", "three", "four"]);
        t.records
            .record(CaptureDirection::Rx, now, b"five\n".to_vec(), None);
        t.records
            .record(CaptureDirection::Rx, now, b"six\n".to_vec(), None);
        t.records.refresh_rx_display(prefs);
        assert_eq!(t.records.visible_texts(prefs), ["five", "six"]);
        assert_eq!(t.records.omitted(), (0, 0));
        assert_eq!(t.records.totals(), (28, 0));
        t.records.clear_records();
    }
}

#[test]
fn incremental_filter_agrees_with_full_replay_at_every_utf8_split() {
    use super::records::filter::FilterRule;
    use crate::modules::terminal_log::LogCache;

    let now = Local::now();
    let prefs = SerialPreferences {
        receive_format: DisplayMode::Ascii,
        show_timestamp: true,
        ..Default::default()
    };
    for symbol in ["\u{e9}", "\u{4e2d}", "\u{1f31f}"] {
        for split in 1..symbol.len() {
            let (head, tail) = symbol.as_bytes().split_at(split);
            for sent in [false, true] {
                for query in [symbol, "\u{fffd}", "ok"] {
                    let mut records = Records::default();
                    records.filter_mut().set_rules(vec![FilterRule {
                        id: 1,
                        enabled: true,
                        exclude: false,
                        query: query.into(),
                    }]);
                    let check = |records: &mut Records| {
                        records.refresh_rx_display(prefs);
                        let (a, b) = records.packets();
                        let replay = LogCache::default().render(
                            a.iter().chain(b),
                            prefs.receive_format,
                            prefs.show_timestamp,
                        );
                        let expected: Vec<_> = replay
                            .iter()
                            .filter(|line| line.body().to_lowercase().contains(query))
                            .map(LogLine::text)
                            .collect();
                        assert_eq!(
                            records.visible_texts(prefs),
                            expected,
                            "symbol={symbol}, split={split}, sent={sent}, query={query}"
                        );
                    };
                    let direction = |tx| {
                        if tx {
                            CaptureDirection::Tx
                        } else {
                            CaptureDirection::Rx
                        }
                    };
                    records.record(
                        direction(sent),
                        now,
                        [b"OK".as_slice(), head].concat(),
                        sent.then_some((1, false)),
                    );
                    check(&mut records);
                    records.record(
                        direction(!sent),
                        now,
                        b"other\n".to_vec(),
                        (!sent).then_some((2, true)),
                    );
                    check(&mut records);
                    let frozen = records.visible_texts(prefs);
                    records.set_paused(true, prefs);
                    records.record(
                        direction(sent),
                        now,
                        tail.to_vec(),
                        sent.then_some((1, true)),
                    );
                    records.refresh_rx_display(prefs);
                    assert_eq!(records.visible_texts(prefs), frozen);
                    records.set_paused(false, prefs);
                    check(&mut records);
                    records.end_session();
                    records.record(CaptureDirection::Rx, now, b"OK\n".to_vec(), None);
                    check(&mut records);
                    records.clear_records();
                    check(&mut records);
                }
            }
        }
    }
}

#[test]
fn interleaved_utf8_completion_refreshes_earlier_matches() {
    use super::records::filter::FilterRule;
    let mut records = Records::default();
    let now = Local::now();
    let prefs = SerialPreferences {
        receive_format: DisplayMode::Ascii,
        show_timestamp: false,
        ..Default::default()
    };
    records.filter_mut().set_rules(vec![FilterRule {
        id: 1,
        enabled: true,
        exclude: false,
        query: "\u{fffd}".into(),
    }]);
    records.record(CaptureDirection::Rx, now, vec![b'A', 0xe4], None);
    records.record(CaptureDirection::Tx, now, b"TX".to_vec(), Some((1, true)));
    records.refresh_rx_display(prefs);
    assert_eq!(records.visible_texts(prefs), ["A\u{fffd}"]);
    for id in 2..=100 {
        records.record(CaptureDirection::Tx, now, b"TX".to_vec(), Some((id, true)));
    }
    records.refresh_rx_display(prefs);
    let checked = records.filter_mut().rows_checked;
    records.record(CaptureDirection::Tx, now, b"TX".to_vec(), Some((101, true)));
    records.refresh_rx_display(prefs);
    assert!(records.filter_mut().rows_checked - checked <= 2);
    records.record(CaptureDirection::Rx, now, vec![0xb8, 0xad], None);
    records.refresh_rx_display(prefs);
    assert_eq!(records.lines()[0].text(), "A");
    assert_eq!(records.lines()[102].text(), "\u{4e2d}");
    assert!(records.visible_texts(prefs).is_empty());
    assert_eq!(records.totals(), (4, 202));
}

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
        t.handle_background_events(&app);
        let frame =
            t.records.last_refresh().unwrap_or_else(Instant::now) + Duration::from_millis(41);
        t.records.refresh_rx_frame(&ctx, frame, Default::default());
        assert_eq!(t.records.lines().len(), 1);
    }
    assert_eq!(t.records.totals().0, 32 * 1024 * 1024);
    assert_eq!(t.records.omitted().0, 0);
    let (a, b) = t.records.packets();
    assert_eq!(a.len() + b.len(), 5000);
    let data = t.records.lines()[0].text().as_bytes();
    assert_eq!(data.len(), 5000 * 1024);
    for (index, chunk) in data.chunks(1024).enumerate() {
        let byte = b'A' + ((32768 - 5000 + index) % 26) as u8;
        assert_eq!(chunk, &[byte; 1024]);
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
    t.handle_background_events(&app);
    t.records
        .refresh_rx_frame(&ctx, Instant::now(), Default::default());
    assert_eq!(t.records.lines().len(), 257);
    let last = t.records.last_refresh().unwrap();
    events.data(CaptureDirection::Rx, now, b"final\n", None);
    t.handle_background_events(&app);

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
    t.handle_background_events(&app);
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
    t.handle_background_events(&app);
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

#[test]
fn repeated_prefix_filter_follows_the_stream_across_packet_eviction() {
    use super::records::filter::FilterRule;

    let mut records = Records::default();
    let prefs = SerialPreferences {
        receive_format: DisplayMode::Ascii,
        show_timestamp: false,
        ..Default::default()
    };
    let now = Local::now();
    records.filter_mut().set_rules(vec![FilterRule {
        id: 1,
        enabled: true,
        exclude: false,
        query: format!("{}B", "a".repeat(1024)),
    }]);
    for _ in 0..1024 {
        records.record(CaptureDirection::Rx, now, vec![b'A'; 1024], None);
    }
    records.refresh_rx_display(prefs);
    assert!(records.visible_texts(prefs).is_empty());

    // The last byte arrives in a different packet and changes the same row.
    records.record(CaptureDirection::Rx, now, vec![b'b'], None);
    records.refresh_rx_display(prefs);
    let shown = records.visible_texts(prefs);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].len(), 1024 * 1024 + 1);
    assert!(shown[0].ends_with("Ab"));

    for _ in 0..5000 {
        records.record(CaptureDirection::Rx, now, vec![b'A'], None);
    }
    records.refresh_rx_display(prefs);
    assert!(records.visible_texts(prefs).is_empty());
    assert_eq!(records.lines()[0].raw_bytes().len(), 5000);
    assert_eq!(records.totals(), (1024 * 1024 + 1 + 5000, 0));
}
