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
fn portable_names_preserve_existing_settings_after_an_edit() {
    let dir = TestDir::new();
    let mut original = AppConfig::default();
    original.serial_preferences.show_timestamp = true;
    fs::write(
        dir.0.join("XiLink.json"),
        serde_json::to_vec(&original).unwrap(),
    )
    .unwrap();
    let lock = File::create(dir.0.join("XiLink.json.lock")).unwrap();
    lock.try_lock().unwrap();

    let path = dir.0.join(CONFIG_FILE);
    let (mut config, file) = ConfigFile::open_at(path.clone()).unwrap();
    assert_eq!(config, original);
    config.serial_preferences.append_crlf = true;
    assert!(file
        .save(&config)
        .unwrap_err()
        .starts_with(&tr!(config.busy, error = "")));
    assert_eq!(ConfigFile::open_at(path.clone()).unwrap().0, original);
    drop(lock);
    file.save(&config).unwrap();
    file.save(&config).unwrap();
    assert_lowercase_files(&dir);
    assert_eq!(ConfigFile::open_at(path).unwrap().0, config);
}

#[test]
fn portable_names_leave_invalid_legacy_settings_untouched() {
    let dir = TestDir::new();
    let legacy = dir.0.join("XiLink.json");
    fs::write(&legacy, b"invalid").unwrap();
    assert!(ConfigFile::open_at(dir.0.join(CONFIG_FILE)).is_err());
    assert_eq!(dir.only_child(), legacy);
    assert_eq!(fs::read(legacy).unwrap(), b"invalid");
}

#[test]
fn first_launch_and_repeated_saves_round_trip_every_setting() {
    let dir = TestDir::new();
    let path = dir.0.join(CONFIG_FILE);
    let (mut config, file) = ConfigFile::open_at(path.clone()).unwrap();
    assert!(!path.exists());
    assert_eq!(config.appearance, Appearance::Light);
    assert!(config.drag_transparent_enabled);
    assert_eq!(config.serial_preferences, SerialPreferences::default());
    assert!(!config.capture_preferences.enabled());
    file.save(&config).unwrap();
    config.appearance = Appearance::Dark;
    config.drag_transparent_enabled = false;
    config.serial_preferences = SerialPreferences {
        receive_format: DisplayMode::Hex,
        send_format: DisplayMode::Hex,
        show_timestamp: true,
        auto_scroll: false,
        append_crlf: true,
    };
    config.capture_preferences = CapturePreferences {
        raw: true,
        readable: true,
        directory: tr!(sample.folder).into(),
        segment_size_mib: 32,
        segment_duration_minutes: 15,
    };
    file.save(&config).unwrap();
    let (saved, _) = ConfigFile::open_at(path).unwrap();
    assert_eq!(saved.appearance, Appearance::Dark);
    assert!(!saved.drag_transparent_enabled);
    assert_eq!(saved.serial_preferences, config.serial_preferences);
    assert_eq!(saved.capture_preferences, config.capture_preferences);
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 2); // JSON and its lock
}

#[test]
fn zero_rotation_limits_revert_to_safe_defaults_without_losing_other_settings() {
    let mut config = AppConfig::default();
    config.capture_preferences.raw = true;
    config.capture_preferences.segment_size_mib = 0;
    config.capture_preferences.segment_duration_minutes = 0;
    let bytes = serde_json::to_vec(&config).unwrap();
    let fixed = AppConfig::from_saved_json(&bytes).unwrap();
    assert_eq!(
        fixed.capture_preferences,
        CapturePreferences {
            raw: true,
            segment_size_mib: 64,
            segment_duration_minutes: 30,
            ..Default::default()
        }
    );
}

#[test]
fn damaged_and_oversized_files_are_rejected_without_overwrite() {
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
fn lock_contention_is_retryable_but_stale_windows_cannot_overwrite_changes() {
    let dir = TestDir::new();
    let path = dir.0.join(CONFIG_FILE);
    let (mut config, first) = ConfigFile::open_at(path.clone()).unwrap();
    let (_, second) = ConfigFile::open_at(path.clone()).unwrap();
    let lock = File::create(path.with_extension("json.lock")).unwrap();
    lock.try_lock().unwrap();
    assert!(first
        .save(&config)
        .unwrap_err()
        .starts_with(&tr!(config.busy, error = "")));
    drop(lock);
    first.save(&config).unwrap();
    config.drag_transparent_enabled = false;
    assert!(second
        .save(&config)
        .unwrap_err()
        .contains(tr!(config.conflict)));
    assert!(
        ConfigFile::open_at(path)
            .unwrap()
            .0
            .drag_transparent_enabled
    );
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
