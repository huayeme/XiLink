use super::*;
use crate::core::TestDir;
use std::fs;
use xilink_i18n::tr;

#[test]
fn portable_names_are_lowercase_on_disk() {
    let dir = TestDir::new();
    let (config, file) = ConfigFile::open_at(dir.0.join(CONFIG_FILE)).unwrap();
    file.save(&config).unwrap();
    assert_lowercase_files(&dir);
}

fn assert_lowercase_files(dir: &TestDir) {
    let mut names: Vec<_> = fs::read_dir(&dir.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["xilink.json", "xilink.json.lock"]);
}

#[test]
fn first_launch_and_repeated_saves_round_trip_every_setting() {
    let dir = TestDir::new();
    let path = dir.0.join(CONFIG_FILE);
    let (mut config, file) = ConfigFile::open_at(path.clone()).unwrap();
    assert!(!path.exists());
    assert_eq!(config.appearance, Appearance::Light);
    assert!(config.drag_transparent_enabled);
    assert!(!config.runtime_log_enabled);
    assert_eq!(config.serial_preferences, SerialPreferences::default());
    assert!(!config.capture_preferences.readable);
    file.save(&config).unwrap();
    config.appearance = Appearance::Dark;
    config.drag_transparent_enabled = false;
    config.runtime_log_enabled = true;
    config.serial_preferences = SerialPreferences {
        receive_format: DisplayMode::Hex,
        send_format: DisplayMode::Hex,
        show_timestamp: true,
        auto_scroll: false,
        append_crlf: true,
    };
    config.capture_preferences = CapturePreferences {
        readable: true,
        directory: tr!(sample.folder).into(),
        segment_size_mib: 32,
        segment_duration_minutes: 15,
    };
    file.save(&config).unwrap();
    let (saved, _) = ConfigFile::open_at(path).unwrap();
    assert_eq!(saved.appearance, Appearance::Dark);
    assert!(!saved.drag_transparent_enabled);
    assert!(saved.runtime_log_enabled);
    assert_eq!(saved.serial_preferences, config.serial_preferences);
    assert_eq!(saved.capture_preferences, config.capture_preferences);
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2); // JSON and its lock
}

#[test]
fn history_limits_merge_separately_and_accept_legacy_files() {
    let dir = TestDir::new();
    let path = dir.0.join(CONFIG_FILE);
    let mut original = serde_json::to_value(AppConfig::default()).unwrap();
    original.as_object_mut().unwrap().remove("history");
    fs::write(&path, serde_json::to_vec(&original).unwrap()).unwrap();
    let (a, first) = ConfigFile::open_at(path.clone()).unwrap();
    let (b, second) = ConfigFile::open_at(path.clone()).unwrap();
    assert_eq!(
        serde_json::to_value(&a).unwrap()["history"]["max_packets"],
        5000
    );
    let edit = |config: AppConfig, key: &str, number: u32| {
        let mut json = serde_json::to_value(config).unwrap();
        json["history"][key] = number.into();
        AppConfig::from_saved_json(&serde_json::to_vec(&json).unwrap()).unwrap()
    };
    first.save(&edit(a, "max_packets", 10)).unwrap();
    second.save(&edit(b, "max_rows", 9)).unwrap();
    let (saved, _) = ConfigFile::open_at(path).unwrap();
    let json = serde_json::to_value(&saved).unwrap();
    assert_eq!(json["history"]["max_packets"], 10);
    assert_eq!(json["history"]["max_rows"], 9);
    let fixed = edit(edit(saved, "max_packets", 0), "max_rows", u32::MAX);
    assert_eq!(fixed, AppConfig::default());
}

#[test]
fn zero_rotation_limits_revert_to_safe_defaults_without_losing_other_settings() {
    let mut config = AppConfig::default();
    config.capture_preferences.readable = true;
    config.capture_preferences.segment_size_mib = 0;
    config.capture_preferences.segment_duration_minutes = 0;
    let bytes = serde_json::to_vec(&config).unwrap();
    let fixed = AppConfig::from_saved_json(&bytes).unwrap();
    assert_eq!(
        fixed.capture_preferences,
        CapturePreferences {
            readable: true,
            segment_size_mib: 64,
            segment_duration_minutes: 30,
            ..Default::default()
        }
    );
}

#[test]
fn file_safety_damaged_and_oversized_files_are_rejected_without_overwrite() {
    let dir = TestDir::new();
    let path = dir.0.join(CONFIG_FILE);
    for (bytes, message) in [
        (
            b"{invalid".to_vec(),
            tr!(
                config.invalid,
                path = path.display(),
                error = AppConfig::from_saved_json(b"{invalid").unwrap_err()
            ),
        ),
        (
            vec![b' '; MAX_CONFIG_BYTES as usize + 1],
            tr!(config.too_large).to_owned(),
        ),
    ] {
        fs::write(&path, &bytes).unwrap();
        let error = ConfigFile::open_at(path.clone()).err().unwrap();
        assert!(error.contains(&message));
        assert!(fs::read(&path).unwrap() == bytes);
    }
}

#[test]
fn file_safety_windows_merge_only_their_edits_and_keep_unknown_fields() {
    let dir = TestDir::new();
    let path = dir.0.join(CONFIG_FILE);
    let (mut a, first) = ConfigFile::open_at(path.clone()).unwrap();
    let (mut b, second) = ConfigFile::open_at(path.clone()).unwrap();
    a.runtime_log_enabled = true;
    a.serial_preferences.show_timestamp = true;
    first.save(&a).unwrap();
    let mut json = serde_json::to_value(&a).unwrap();
    json["extra"] = serde_json::json!(42);
    json["serial_preferences"]["new"] = serde_json::json!("keep");
    fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    b.serial_preferences.append_crlf = true;
    second.save(&b).unwrap();
    let mut expected = a.clone();
    expected.serial_preferences.append_crlf = true;
    assert_eq!(ConfigFile::open_at(path.clone()).unwrap().0, expected);
    a.drag_transparent_enabled = false;
    first.save(&a).unwrap();
    expected.drag_transparent_enabled = false;
    assert_eq!(ConfigFile::open_at(path.clone()).unwrap().0, expected);
    b.appearance = Appearance::Dark;
    second.save(&b).unwrap();
    expected.appearance = Appearance::Dark;
    assert_eq!(ConfigFile::open_at(path.clone()).unwrap().0, expected);
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved["extra"], 42);
    assert_eq!(saved["serial_preferences"]["new"], "keep");
}

#[test]
fn file_safety_last_successful_save_wins_only_for_the_same_setting() {
    let root = protected_directory();
    let path = root.0.join(CONFIG_FILE);
    let (mut a, first) = ConfigFile::open_at(path.clone()).unwrap();
    let (mut b, second) = ConfigFile::open_at(path.clone()).unwrap();
    a.capture_preferences.segment_size_mib = 12;
    first.save(&a).unwrap();
    b.capture_preferences.segment_size_mib = 25;
    second.save(&b).unwrap();
    let saved = root.snapshot();
    first.save(&a).unwrap();
    assert_eq!(root.snapshot(), saved);
    a.capture_preferences.segment_duration_minutes = 5;
    first.save(&a).unwrap();
    let current = ConfigFile::open_at(path.clone()).unwrap().0;
    assert_eq!(current.capture_preferences.segment_size_mib, 25);
    assert_eq!(current.capture_preferences.segment_duration_minutes, 5);
    a.capture_preferences.segment_size_mib = 64;
    first.save(&a).unwrap();
    assert_eq!(ConfigFile::open_at(path).unwrap().0, a);
}

#[test]
fn file_safety_matching_edits_skip_rewrite_and_still_allow_reverting() {
    let root = TestDir::new();
    let path = root.0.join(CONFIG_FILE);
    let (mut a, first) = ConfigFile::open_at(path.clone()).unwrap();
    let (mut b, second) = ConfigFile::open_at(path.clone()).unwrap();
    a.serial_preferences.append_crlf = true;
    first.save(&a).unwrap();
    let saved = root.snapshot();
    b.serial_preferences.append_crlf = true;
    second.save(&b).unwrap();
    assert_eq!(root.snapshot(), saved);
    b.serial_preferences.append_crlf = false;
    second.save(&b).unwrap();
    assert_eq!(ConfigFile::open_at(path).unwrap().0, b);
}

#[test]
fn file_safety_retry_keeps_unsaved_changes_and_other_windows_edits() {
    let root = protected_directory();
    let path = root.0.join(CONFIG_FILE);
    let (mut a, first) = ConfigFile::open_at(path.clone()).unwrap();
    let (mut b, second) = ConfigFile::open_at(path.clone()).unwrap();
    a.serial_preferences.send_format = DisplayMode::Hex;
    let original = fs::read(&path).unwrap();
    fs::write(&path, b"{broken").unwrap();
    assert_eq!(first.save(&a).unwrap_err(), tr!(config.conflict));
    fs::write(&path, original).unwrap();
    b.serial_preferences.receive_format = DisplayMode::Hex;
    second.save(&b).unwrap();
    a.appearance = Appearance::Dark;
    first.save(&a).unwrap();
    let mut expected = a;
    expected.serial_preferences.receive_format = DisplayMode::Hex;
    assert_eq!(ConfigFile::open_at(path).unwrap().0, expected);
}

#[test]
fn file_safety_lock_contention_waits_for_the_previous_save() {
    let dir = TestDir::new();
    let path = dir.0.join(CONFIG_FILE);
    let (mut config, file) = ConfigFile::open_at(path.clone()).unwrap();
    config.serial_preferences.append_crlf = true;
    let lock = File::create(path.with_extension("json.lock")).unwrap();
    lock.try_lock().unwrap();
    let (tx, rx) = flume::bounded(1);
    let worker = std::thread::spawn(move || tx.send(file.save(&config)).unwrap());
    let premature = rx.recv_timeout(std::time::Duration::from_millis(60));
    let mut previous = AppConfig::default();
    previous.serial_preferences.auto_scroll = false;
    fs::write(&path, serde_json::to_vec(&previous).unwrap()).unwrap();
    drop(lock);
    worker.join().unwrap();
    assert_eq!(premature, Err(flume::RecvTimeoutError::Timeout));
    rx.recv().unwrap().unwrap();
    previous.serial_preferences.append_crlf = true;
    assert_eq!(ConfigFile::open_at(path).unwrap().0, previous);
}

#[test]
fn quoted_and_relative_capture_paths_resolve_from_program_directory() {
    let mut prefs = CapturePreferences {
        directory: " \" \" ".into(),
        ..Default::default()
    };
    assert!(prefs.uses_default_directory());
    prefs.directory = format!(" \"{}\" ", tr!(sample.folder));
    assert_eq!(
        prefs.prepare_directory().unwrap(),
        program_directory().unwrap().join(tr!(sample.folder))
    );
    let dir = TestDir::new();
    prefs.directory = format!("\"{}\"", dir.0.display());
    assert_eq!(prefs.prepare_directory().unwrap(), dir.0);
}

#[test]
fn file_safety_saving_keeps_unknown_fields_at_every_level() {
    let dir = TestDir::new();
    let path = dir.0.join(CONFIG_FILE);
    let mut original = serde_json::to_value(AppConfig::default()).unwrap();
    original["extra"] = serde_json::json!({"modes": [null, 3, false, "test"]});
    original["large_number"] = serde_json::from_str("123456789012345678901234567890").unwrap();
    original["capture_preferences"]["future"] = serde_json::json!({"nested": [1, 2]});
    original["serial_preferences"]["extra"] = serde_json::json!("custom");
    fs::write(&path, serde_json::to_vec(&original).unwrap()).unwrap();

    let (mut config, file) = ConfigFile::open_at(path.clone()).unwrap();
    config.serial_preferences.append_crlf = true;
    file.save(&config).unwrap();
    config.capture_preferences.segment_size_mib = 9;
    file.save(&config).unwrap();
    original["serial_preferences"]["append_crlf"] = true.into();
    original["capture_preferences"]["segment_size_mib"] = 9.into();
    let saved = fs::read_to_string(path).unwrap();
    assert!(saved.contains("123456789012345678901234567890"));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&saved).unwrap(),
        original
    );
}

#[test]
fn runtime_logging_defaults_to_off_in_existing_configurations() {
    let mut old = serde_json::to_value(AppConfig::default()).unwrap();
    old.as_object_mut().unwrap().remove("runtime_log_enabled");
    let config = AppConfig::from_saved_json(&serde_json::to_vec(&old).unwrap()).unwrap();
    assert!(!config.runtime_log_enabled);
}

fn protected_directory() -> TestDir {
    let root = TestDir::new();
    fs::write(
        root.0.join(CONFIG_FILE),
        serde_json::to_vec(&AppConfig::default()).unwrap(),
    )
    .unwrap();
    fs::write(root.0.join("xilink.json.lock"), b"existing lock content").unwrap();
    fs::write(
        root.0
            .join(format!(".xilink-{}-0.pending", std::process::id())),
        b"old pending",
    )
    .unwrap();
    fs::write(root.0.join("notes.txt"), b"user notes").unwrap();
    root
}

#[test]
fn file_safety_successful_save_only_changes_the_config() {
    let root = protected_directory();
    let path = root.0.join(CONFIG_FILE);
    let (mut config, file) = ConfigFile::open_at(path.clone()).unwrap();
    let mut before = root.snapshot();
    before.remove(Path::new(CONFIG_FILE));
    config.serial_preferences.show_timestamp = true;
    file.save(&config).unwrap();
    let saved = root.snapshot();
    assert_eq!(ConfigFile::open_at(path).unwrap().0, config);
    file.save(&config).unwrap();
    assert_eq!(
        root.snapshot(),
        saved,
        "the same settings should not be rewritten"
    );
    let mut after = saved;
    after.remove(Path::new(CONFIG_FILE));
    assert_eq!(after, before);
}

#[test]
fn file_safety_external_edits_and_moves_are_not_reverted() {
    let root = protected_directory();
    let path = root.0.join(CONFIG_FILE);
    let (mut config, file) = ConfigFile::open_at(path.clone()).unwrap();
    config.runtime_log_enabled = true;
    fs::write(&path, br#"{"other_program":true}"#).unwrap();
    let edited = root.snapshot();
    assert_eq!(file.save(&config).unwrap_err(), tr!(config.conflict));
    assert_eq!(root.snapshot(), edited);

    fs::rename(&path, root.0.join("moved.json")).unwrap();
    let moved = root.snapshot();
    assert_eq!(file.save(&config).unwrap_err(), tr!(config.conflict));
    assert_eq!(root.snapshot(), moved);
}

#[test]
fn file_safety_failed_saves_leave_all_files_intact() {
    let root = protected_directory();
    let path = root.0.join(CONFIG_FILE);
    let (mut config, file) = ConfigFile::open_at(path.clone()).unwrap();
    config.appearance = Appearance::Dark;
    let before = root.snapshot();
    let original = fs::metadata(&path).unwrap().permissions();
    let mut readonly = original.clone();
    readonly.set_readonly(true);
    fs::set_permissions(&path, readonly).unwrap();
    let protected = root.snapshot();
    let result = file.save(&config);
    let after = root.snapshot();
    fs::set_permissions(&path, original).unwrap();
    assert!(result
        .unwrap_err()
        .starts_with(&tr!(config.write_failed, error = "")));
    assert_eq!(after, protected);

    config.capture_preferences.directory = "x".repeat(MAX_CONFIG_BYTES as usize);
    assert_eq!(file.save(&config).unwrap_err(), tr!(config.save_too_large));
    assert_eq!(root.snapshot(), before);
}

#[test]
fn file_safety_failed_atomic_replace_only_removes_its_own_temporary_file() {
    let root = protected_directory();
    let occupied = root.0.join("occupied");
    fs::create_dir(&occupied).unwrap();
    fs::write(occupied.join("keep.txt"), b"unrelated data").unwrap();
    let before = root.snapshot();
    assert!(write_atomic(&occupied, b"replacement", None).is_err());
    assert_eq!(root.snapshot(), before);
}
