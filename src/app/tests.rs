use super::*;
use crate::core::config::{
    CapturePreferences, Change, CheckedDirectory, DisplayMode, SerialPreferences,
};
use crate::core::TestDir;
use crate::modules::test_ui::TestUi;
use eframe::App;
use std::fs;
use xilink_i18n::tr;
use xilink_ui::Appearance;

mod workflows;

fn close_settings() -> String {
    tr!(window.close_panel, title = tr!(settings.title))
}

#[test]
fn settings_changes_apply_to_the_running_terminal() {
    let root = TestDir::new();
    let (tx, rx) = NoticeInbox::new();
    let mut app = MyApp::from_config(tx, rx, config::open_at(root.0.join("app.json")));
    let mut screen = TestUi::new();
    let mut frame = |action: Option<(&str, usize)>| {
        let input = action
            .map(|(name, n)| screen.click_nth(name, n))
            .into_iter()
            .collect();
        screen.frame(input, |ui| {
            let theme = ThemeConfig::for_appearance(app.config.get().appearance);
            theme.apply(ui);
            app.settings
                .show(ui.ctx(), &theme, &mut app.config, &app.notices);
        });
    };
    frame(None);
    frame(None);
    for action in [
        (tr!(settings.serial), 0),
        (tr!(settings.hex), 0),
        (tr!(settings.hex), 1),
        (tr!(settings.timestamp), 0),
        (tr!(settings.auto_scroll), 0),
        (tr!(settings.append_crlf), 0),
        (&close_settings(), 0),
    ] {
        frame(Some(action));
    }
    let expected = SerialPreferences {
        receive_format: DisplayMode::Hex,
        send_format: DisplayMode::Hex,
        show_timestamp: true,
        auto_scroll: false,
        append_crlf: true,
    };
    assert_eq!(app.config.get().serial_preferences, expected);
    assert!(app.inbox.take().is_none());
}

#[test]
fn updated_capture_options_take_effect_on_the_next_connection_without_restart() {
    let config = TestDir::new();
    let records = TestDir::new();
    let (tx, rx) = NoticeInbox::new();
    let mut app = MyApp::from_config(tx.clone(), rx, config::open_at(config.0.join("app.json")));
    app.config.apply(Change::Directory(
        CheckedDirectory::validate(records.0.to_str().unwrap().into(), &config.0).unwrap(),
    ));
    app.config.apply(Change::RecordRaw(true));
    app.terminal
        .run_mock_session(&tx, &app.config.get().capture_preferences, b"first");
    let session = records.only_child();
    assert_eq!(fs::read(session.join("000001-rx.bin")).unwrap(), b"first");
    assert!(!session.join("000001.log").exists());

    app.config.apply(Change::RecordRaw(false));
    app.terminal
        .run_mock_session(&tx, &app.config.get().capture_preferences, b"second");
    assert_eq!(records.only_child(), session);
    assert_eq!(fs::read(session.join("000001-rx.bin")).unwrap(), b"first");
}

#[test]
fn exit_persists_all_settings_from_the_same_edit() {
    let root = TestDir::new();
    let records = TestDir::new();
    let path = root.0.join("XiLink.json");
    let (tx, rx) = NoticeInbox::new();
    let mut app = MyApp::from_config(tx.clone(), rx, config::open_at(path.clone()));
    let serial = SerialPreferences {
        receive_format: DisplayMode::Hex,
        send_format: DisplayMode::Hex,
        show_timestamp: true,
        auto_scroll: false,
        append_crlf: true,
    };
    let capture = CapturePreferences {
        readable: true,
        segment_size_mib: 5,
        segment_duration_minutes: 12,
        directory: records.0.to_str().unwrap().into(),
        ..Default::default()
    };
    for change in [
        Change::Appearance(Appearance::Dark),
        Change::TransparentDrag(false),
        Change::ReceiveFormat(DisplayMode::Hex),
        Change::SendFormat(DisplayMode::Hex),
        Change::AutoScroll(false),
        Change::Timestamp(true),
        Change::AppendCrlf(true),
        Change::RecordLog(true),
        Change::SegmentSize(5.try_into().unwrap()),
        Change::SegmentDuration(12.try_into().unwrap()),
        Change::Directory(CheckedDirectory::validate(capture.directory.clone(), &root.0).unwrap()),
    ] {
        app.config.apply(change);
    }
    app.on_exit(None);
    let (tx, rx) = NoticeInbox::new();
    let mut reopened = MyApp::from_config(tx.clone(), rx, config::open_at(path));
    assert_eq!(reopened.config.get().appearance, Appearance::Dark);
    assert!(!reopened.config.get().drag_transparent_enabled);
    assert_eq!(reopened.config.get().serial_preferences, serial);
    assert_eq!(reopened.config.get().capture_preferences, capture);
    reopened.terminal.run_mock_session(
        &tx,
        &reopened.config.get().capture_preferences,
        b"after restart",
    );
    let session = records.only_child();
    assert!(fs::read_to_string(session.join("000001.log"))
        .unwrap()
        .ends_with(" RX after restart\n"));
    assert!(!session.join("000001-rx.bin").exists());
}

#[test]
fn load_error_allows_session_changes_but_preserves_the_original_file() {
    let root = TestDir::new();
    let file = root.0.join("XiLink.json");
    fs::write(&file, "{broken").unwrap();
    let (tx, rx) = NoticeInbox::new();
    let mut app = MyApp::from_config(tx.clone(), rx, config::open_at(file.clone()));
    assert!(app.persistence.failure().is_some());
    assert!(matches!(
        app.inbox.take(),
        Some(crate::core::events::Notice { is_error: true, .. })
    ));
    app.config.apply(Change::Appearance(Appearance::Dark));
    app.on_exit(None);
    assert_eq!(app.config.get().appearance, Appearance::Dark);
    assert_eq!(fs::read(file).unwrap(), b"{broken");
}

#[test]
fn changing_only_serial_preferences_survives_a_restart() {
    let root = TestDir::new();
    let path = root.0.join("XiLink.json");
    let (tx, rx) = NoticeInbox::new();
    let mut app = MyApp::from_config(tx.clone(), rx, config::open_at(path.clone()));
    let prefs = SerialPreferences {
        append_crlf: true,
        ..Default::default()
    };
    app.config.apply(Change::AppendCrlf(true));
    app.on_exit(None);

    let (tx, rx) = NoticeInbox::new();
    let reopened = MyApp::from_config(tx, rx, config::open_at(path));
    assert_eq!(reopened.config.get().serial_preferences, prefs);
}

#[test]
fn exiting_with_a_live_connection_closes_the_port_and_finalizes_capture() {
    let root = TestDir::new();
    let records = TestDir::new();
    let (tx, rx) = NoticeInbox::new();
    let mut app = MyApp::from_config(tx.clone(), rx, config::open_at(root.0.join("app.json")));
    app.config.apply(Change::RecordRaw(true));
    app.config.apply(Change::Directory(
        CheckedDirectory::validate(records.0.to_str().unwrap().into(), &root.0).unwrap(),
    ));
    app.terminal
        .open_live_mock(&tx, &app.config.get().capture_preferences, b"last packet");
    app.on_exit(None);

    assert!(matches!(
        app.terminal.status_bar_hint().0,
        xilink_ui::controls::Status::Idle
    ));
    let session = records.only_child();
    assert_eq!(
        fs::read(session.join("000001-rx.bin")).unwrap(),
        b"last packet"
    );
    assert_eq!(fs::read_dir(session).unwrap().count(), 1);
}

#[test]
fn owner_rejects_invalid_capture_values_without_writing_them() {
    let root = TestDir::new();
    let file = root.0.join("blocked");
    fs::write(&file, b"unchanged").unwrap();
    let (tx, rx) = NoticeInbox::new();
    let path = root.0.join("app.json");
    let mut app = MyApp::from_config(tx, rx, config::open_at(path.clone()));
    let watcher = app.config.subscribe();
    let invalid = CheckedDirectory::validate(file.to_str().unwrap().to_owned(), &root.0);
    assert_eq!(
        invalid.unwrap_err(),
        crate::core::config::CAPTURE_PATH_IS_FILE
    );
    assert!(std::num::NonZeroU32::new(0)
        .map(Change::SegmentSize)
        .is_none());
    assert!(std::num::NonZeroU32::new(0)
        .map(Change::SegmentDuration)
        .is_none());
    assert!(!watcher.take_changed());
    app.on_exit(None);
    assert_eq!(
        app.config.get().capture_preferences,
        CapturePreferences::default()
    );
    assert!(!path.exists());
}
