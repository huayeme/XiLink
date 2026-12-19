use super::draft::MAX_PAYLOAD_BYTES;
use super::*;
use crate::core::{capture::CaptureDirection, config::DisplayMode};
use crate::modules::terminal_log::LogLine;
use chrono::Local;
use std::time::{Duration, Instant};

mod interactions;
mod lifecycle;
mod stress;

#[test]
fn hovering_the_send_editor_never_covers_the_draft_with_a_tooltip() {
    for (mode, text) in [
        (DisplayMode::Ascii, ""),
        (DisplayMode::Ascii, "AT"),
        (DisplayMode::Hex, ""),
        (DisplayMode::Hex, "01 03"),
        (DisplayMode::Hex, "0G"),
    ] {
        let ctx = egui::Context::default();
        let theme = ThemeConfig::default();
        let (tx, _rx) = crate::core::events::record_notices();
        let mut terminal = Terminal {
            draft: Draft::with_text(text.to_owned()),
            ..Default::default()
        };
        let mut hovered = false;
        for frame in 0..12 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(720., 220.),
                )),
                time: Some(frame as f64 * 0.2),
                events: match frame {
                    0 => vec![egui::Event::PointerMoved(egui::pos2(2., 2.))],
                    1 => vec![egui::Event::PointerMoved(egui::pos2(80., 115.))],
                    _ => vec![],
                },
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                theme.apply(ui);
                let id = ui.make_persistent_id("tx_text");
                terminal.draft.show(
                    &terminal.connection,
                    ui,
                    &theme,
                    &tx,
                    &mut SerialPreferences {
                        send_format: mode,
                        ..Default::default()
                    },
                );
                hovered = ctx.read_response(id).is_some_and(|r| r.hovered());
            })
            .textures_delta
            .clear();
        }
        assert!(hovered);
        assert!(egui::Tooltip::seconds_since_last_tooltip(&ctx).is_infinite());
        assert_eq!(terminal.draft.text(), text);
    }
}

#[test]
fn transparent_frame_keeps_receiving_and_restores_the_latest_display() {
    let ctx = egui::Context::default();
    let (app_tx, _rx) = crate::core::events::record_notices();
    let (sender, receiver) = serial::event_channel(ctx.clone().into());
    let mut terminal = Terminal {
        connection: Connection::mock(ConnectionState::Closed, receiver, None),
        ..Default::default()
    };
    let theme = ThemeConfig::default();
    let mut layout = Terminal::layout();
    let mut frame = |term: &mut Terminal, opacity| {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1024., 670.),
                )),
                ..Default::default()
            },
            |ui| {
                term.handle_background_events(&app_tx, Default::default());
                theme.apply(ui);
                ui.set_opacity(opacity);
                term.show_content(
                    ui,
                    &theme,
                    &app_tx,
                    &mut layout,
                    &mut SerialPreferences::default(),
                    &CapturePreferences::default(),
                );
            },
        )
        .textures_delta
        .clear();
    };
    sender.data(CaptureDirection::Rx, Local::now(), b"abc", None);
    frame(&mut terminal, 0.);
    assert_eq!(terminal.records.totals().0, 3);
    assert!(terminal.records.lines().is_empty());
    sender.data(CaptureDirection::Rx, Local::now(), b"def", None);
    frame(&mut terminal, 0.25);
    assert_eq!(terminal.records.lines()[0].text(), "abcdef");
    frame(&mut terminal, 1.);
    assert_eq!(terminal.records.totals().0, 6);
}

#[test]
fn batches_preserve_read_boundaries_pause_and_clear() {
    let mut terminal = Terminal::default();
    let prefs = SerialPreferences {
        receive_format: DisplayMode::Hex,
        ..Default::default()
    };
    let (app_tx, _rx) = crate::core::events::record_notices();
    let (sender, receiver) = serial::event_channel(Wake::default());
    terminal.connection = Connection::mock(ConnectionState::Closed, receiver, None);
    let now = Local::now();
    for i in 0..1000 {
        sender.data(CaptureDirection::Rx, now, &[(i % 256) as u8, 0x0a], None);
    }
    sender.data(CaptureDirection::Tx, now, &[0xc0], Some((2, false)));
    sender.data(CaptureDirection::Tx, now, &[0xff], Some((2, true)));
    terminal.handle_background_events(&app_tx, Default::default());
    terminal.records.refresh_rx_display(prefs);
    assert_eq!(terminal.records.omitted().0, 0);
    assert_eq!(terminal.records.totals(), (2000, 2));
    assert_eq!(terminal.records.lines().len(), 1001);
    assert_eq!(terminal.records.lines()[999].text(), "E7 0A");
    assert_eq!(terminal.records.lines()[1000].text(), ">>> C0 FF");
    terminal.records.set_paused(true, prefs);
    sender.data(CaptureDirection::Rx, now, &[0x99], None);
    terminal.handle_background_events(&app_tx, Default::default());
    terminal.records.refresh_rx_display(prefs);
    assert_eq!(terminal.records.lines().len(), 1001);
    terminal.records.set_paused(false, prefs);
    assert_eq!(terminal.records.lines()[1001].text(), "99");
    terminal.records.clear_records();
    assert_eq!(terminal.records.totals(), (0, 0));
    assert!(terminal.records.lines().is_empty());
}

#[test]
fn overloaded_queue_reports_exact_gap_then_recovers() {
    let mut terminal = Terminal::default();
    let (app_tx, _rx) = crate::core::events::record_notices();
    let (sender, receiver) = serial::event_channel(Wake::default());
    terminal.connection = Connection::mock(ConnectionState::Closed, receiver, None);
    for _ in 0..300 {
        sender.data(CaptureDirection::Rx, Local::now(), &[b'a'; 1024], None);
    }
    sender.data(
        CaptureDirection::Tx,
        Local::now(),
        &[0x01, 0x02],
        Some((1, true)),
    );
    terminal.handle_background_events(&app_tx, Default::default());
    assert_eq!(terminal.records.totals().0, 300 * 1024);
    assert_eq!(terminal.records.omitted().0, 44 * 1024);
    assert_eq!(terminal.records.omitted().1, 2);
    sender.data(CaptureDirection::Rx, Local::now(), b"ok", None);
    terminal.handle_background_events(&app_tx, Default::default());
    terminal.records.refresh_rx_display(Default::default());
    assert_eq!(terminal.records.lines().last().unwrap().text(), "ok");
    assert_eq!(terminal.records.totals().0, 300 * 1024 + 2);
}

#[test]
fn clearing_after_overload_resets_both_omission_counters() {
    let (app, _notices) = crate::core::events::record_notices();
    let (events, bg_rx) = serial::event_channel(Wake::default());
    let mut t = Terminal {
        connection: Connection::mock(ConnectionState::Closed, bg_rx, None),
        ..Default::default()
    };
    let now = Local::now();
    for _ in 0..serial::DISPLAY_QUEUE_PACKETS {
        events.data(CaptureDirection::Rx, now, b"x", None);
    }
    events.data(CaptureDirection::Rx, now, b"ab", None);
    events.data(CaptureDirection::Tx, now, b"c", Some((1, true)));
    t.handle_background_events(&app, Default::default());
    assert_eq!(t.records.omitted(), (2, 1));
    t.records.clear_records();
    assert_eq!(t.records.omitted(), (0, 0));
    assert_eq!(t.records.totals(), (0, 0));
}
