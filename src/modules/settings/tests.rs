use super::*;
use xilink_i18n::tr;
use xilink_ui::Appearance;

impl SettingsModule {
    pub(crate) fn with_mock_default_path(path: PathBuf) -> Self {
        Self {
            default_capture_path: Some(path),
            ..Default::default()
        }
    }
}

fn state() -> ConfigStore {
    let mut cfg = ConfigStore::default();
    cfg.apply(Change::SegmentSize(16.try_into().unwrap()));
    cfg
}

fn select_directory(cfg: &mut ConfigStore, path: &Path) {
    let directory =
        crate::core::config::CheckedDirectory::validate(path.to_str().unwrap().into(), path)
            .unwrap();
    cfg.apply(Change::Directory(directory));
}

#[test]
fn picking_the_same_directory_retries_after_it_recovers() {
    let root = crate::core::TestDir::new();
    let path = root.0.join("capture");
    let input = path.to_str().unwrap().to_owned();
    std::fs::write(&path, b"keep").unwrap();
    let mut config = state();
    let mut module = SettingsModule::with_mock_default_path(root.0.clone());
    let (tx, notices) = crate::core::events::record_notices();
    module.edits.directory.replace(input.clone());
    assert!(matches!(
        module
            .edits
            .directory
            .update(None, &mut config, &root.0, Purpose::Commit),
        Some(Err(_))
    ));
    assert!(config.get().capture_preferences.directory.is_empty());
    std::fs::rename(&path, root.0.join("original")).unwrap();
    std::fs::create_dir(&path).unwrap();
    let (picker, rx) = flume::bounded(1);
    module.edits.pending_directory = Some(rx);
    picker.send(Ok(Some(input.clone()))).unwrap();
    module.poll_selection(&tx);
    assert_eq!(
        module
            .edits
            .directory
            .update(None, &mut config, &root.0, Purpose::Commit),
        Some(Ok(()))
    );
    assert_eq!(config.get().capture_preferences.directory, input);
    assert!(notices.is_empty());
}

#[test]
fn picked_directory_preserves_the_latest_capture_options() {
    let (tx, events) = crate::core::events::record_notices();
    let (picker, rx) = flume::bounded(1);
    let mut module = SettingsModule::default();
    module.edits.pending_directory = Some(rx);
    let mut state = state();
    module.poll_selection(&tx);
    assert!(module.edits.pending_directory.is_some());
    state.apply(Change::RecordLog(true));
    let root = crate::core::TestDir::new();
    let selected = root.0.join(tr!(sample.path)).to_str().unwrap().to_owned();
    picker.send(Ok(Some(selected.clone()))).unwrap();
    module.poll_selection(&tx);
    assert!(module.edits.pending_directory.is_none());
    let mut screen = crate::modules::test_ui::TestUi::new();
    let default_path = root.0.join("data");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while state.get().capture_preferences.directory != selected {
        screen.frame(vec![], |ui| {
            let theme = ThemeConfig::default();
            theme.apply(ui);
            capture_settings(
                ui,
                &theme,
                &mut state,
                &default_path,
                false,
                &mut module.edits,
            );
        });
        assert!(std::time::Instant::now() < deadline);
    }
    assert!(state.get().capture_preferences.readable);
    assert!(events.is_empty());
}

#[test]
fn a_late_picker_reply_cannot_replace_a_newer_manual_path() {
    let root = crate::core::TestDir::new();
    let default = root.0.join("data");
    let new = root.0.join("typed");
    let mut module = SettingsModule::with_mock_default_path(default.clone());
    module.category = Category::Capture;
    let mut config = state();
    let (tx, notices) = crate::core::events::record_notices();
    let mut screen = crate::modules::test_ui::TestUi::new();
    let mut draw = |ui: &mut egui::Ui| {
        ThemeConfig::default().apply(ui);
        module.show(ui.ctx(), &ThemeConfig::default(), &mut config, &tx);
    };
    screen.frame(vec![], &mut draw);
    screen.frame(vec![], draw);
    let (picker, rx) = flume::bounded(1);
    module.edits.pending_directory = Some(rx);
    let input = screen.replace(default.to_str().unwrap(), new.to_str().unwrap());
    screen.frame(vec![input], |ui| {
        ThemeConfig::default().apply(ui);
        module.show(ui.ctx(), &ThemeConfig::default(), &mut config, &tx);
    });
    let _ = picker.send(Ok(Some(root.0.join("stale").to_str().unwrap().to_owned())));
    module.poll_selection(&tx);
    assert!(module.finish_edits(None, &mut config, &tx));
    assert_eq!(
        config.get().capture_preferences.directory,
        new.to_str().unwrap()
    );
    assert!(notices.is_empty());
}

#[test]
fn cancellation_reselection_and_dialog_close_never_change_the_directory() {
    let (tx, events) = crate::core::events::record_notices();
    for (closed, selected) in [(false, None), (false, Some("old")), (true, Some("new"))] {
        let (picker, rx) = flume::bounded(1);
        let mut module = SettingsModule::default();
        module.edits.pending_directory = Some(rx);
        picker.send(Ok(selected.map(str::to_owned))).unwrap();
        if closed {
            module.close();
        }
        module.poll_selection(&tx);
        assert!(module.edits.pending_directory.is_none());
        assert_eq!(module.edits.directory.text("old"), "old");
        assert!(events.is_empty());
    }
}

#[test]
fn interrupted_picker_reports_once() {
    let (tx, events) = crate::core::events::record_notices();
    let mut module = SettingsModule::default();
    module.edits.pending_directory = Some(flume::bounded(1).1);
    module.poll_selection(&tx);
    module.poll_selection(&tx);
    assert_eq!(events.len(), 1);
    assert!(matches!(
        events.try_recv(),
        Ok(crate::core::events::Notice { is_error: true, .. })
    ));
}

#[test]
fn restoring_appearance_leaves_serial_and_capture_preferences_alone() {
    let (tx, events) = crate::core::events::record_notices();
    let mut cfg = state();
    cfg.apply(Change::Appearance(Appearance::Dark));
    cfg.apply(Change::TransparentDrag(false));
    cfg.apply(Change::AppendCrlf(true));
    SettingsModule::restore_defaults(&mut cfg, &tx);
    assert_eq!(cfg.get().appearance, Appearance::Light);
    assert!(cfg.get().drag_transparent_enabled);
    assert!(cfg.get().serial_preferences.append_crlf);
    assert_eq!(
        cfg.get().capture_preferences,
        state().get().capture_preferences
    );
    assert!(matches!(
        events.try_recv(),
        Ok(crate::core::events::Notice {
            is_error: false,
            ..
        })
    ));
    assert!(events.is_empty());
}

#[test]
fn settings_dialog_resizes_and_recenters_while_open() {
    let ctx = egui::Context::default();
    let theme = ThemeConfig::default();
    let mut module = SettingsModule::default();
    module.set_open(true);
    let mut cfg = state();
    let (tx, _events) = crate::core::events::record_notices();
    for (width, height, maximized, expected) in [
        (1312., 832., false, egui::vec2(800., 500.)),
        (1920., 1032., true, egui::vec2(960., 600.)),
        (2560., 1568., true, egui::vec2(960., 600.)),
        (3840., 2112., true, egui::vec2(960., 600.)),
        (1536., 816., true, egui::vec2(960., 600.)),
        (992., 632., false, egui::vec2(760., 480.)),
        (1280., 672., true, egui::vec2(800., 500.)),
        (2560., 720., true, egui::vec2(860., 540.)),
        (832., 592., false, egui::vec2(760., 480.)),
        (640., 480., false, egui::vec2(560., 410.)),
        (1312., 832., false, egui::vec2(800., 500.)),
    ] {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
        let mut input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .maximized = Some(maximized);
        for _ in 0..2 {
            ctx.run_ui(input.clone(), |ui| {
                theme.apply(ui);
                assert!(!module.show(ui.ctx(), &theme, &mut cfg, &tx));
            })
            .textures_delta
            .clear();
        }
        let dialog = ctx.memory(|mem| mem.area_rect(egui::Id::unique("settings-modal")).unwrap());
        assert_eq!(dialog.size(), expected, "{screen:?}");
        assert_eq!(dialog.center(), screen.center());
    }
}

#[test]
fn settings_modal_edits_one_configuration_across_all_pages() {
    let mut screen = crate::modules::test_ui::TestUi::new();
    let root = crate::core::TestDir::new();
    let mut module = SettingsModule::with_mock_default_path(root.0.join("data"));
    let mut cfg = state();
    let (tx, events) = crate::core::events::record_notices();
    select_directory(&mut cfg, &root.0.join("old"));
    let mut frame = |cfg: &mut ConfigStore, name: Option<&str>| {
        let input = name.map(|s| screen.click(s)).into_iter().collect();
        let mut closed = false;
        screen.frame(input, |ui| {
            let theme = ThemeConfig::for_appearance(cfg.get().appearance);
            theme.apply(ui);
            closed = module.show(ui.ctx(), &theme, cfg, &tx);
        });
        closed
    };
    frame(&mut cfg, None);
    frame(&mut cfg, None);
    frame(&mut cfg, Some(tr!(settings.dark)));
    assert_eq!(cfg.get().appearance, Appearance::Dark);
    frame(&mut cfg, Some(tr!(settings.transparent_drag)));
    assert!(!cfg.get().drag_transparent_enabled);
    assert!(!cfg.get().runtime_log_enabled);
    frame(&mut cfg, Some(tr!(settings.runtime_log)));
    assert!(cfg.get().runtime_log_enabled);
    assert!(!cfg.get().capture_preferences.readable);
    frame(&mut cfg, Some(tr!(settings.serial)));
    frame(&mut cfg, Some(tr!(settings.timestamp)));
    assert!(cfg.get().serial_preferences.show_timestamp);
    frame(&mut cfg, Some(tr!(settings.append_crlf)));
    assert!(cfg.get().serial_preferences.append_crlf);
    frame(&mut cfg, Some(tr!(settings.capture)));
    frame(&mut cfg, Some(tr!(settings.save_log)));
    assert!(cfg.get().capture_preferences.readable);
    frame(&mut cfg, Some(tr!(settings.restore)));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !cfg.get().capture_preferences.directory.is_empty() {
        frame(&mut cfg, None);
        assert!(std::time::Instant::now() < deadline);
    }
    assert!(cfg.get().capture_preferences.readable);
    assert!(frame(
        &mut cfg,
        Some(&tr!(window.close_panel, title = tr!(settings.title)))
    ));
    assert!(events.is_empty());
}

#[test]
fn existing_file_is_reported_in_the_capture_page_before_connecting() {
    let root = crate::core::TestDir::new();
    let file = root.0.join("not-a-folder");
    let mut state = state();
    select_directory(&mut state, &file);
    std::fs::write(&file, b"untouched").unwrap();
    let (tx, _events) = crate::core::events::record_notices();
    let mut module = SettingsModule {
        category: Category::Capture,
        default_capture_path: Some(root.0.clone()),
        ..Default::default()
    };
    let mut screen = crate::modules::test_ui::TestUi::new();
    let mut render = |state: &mut ConfigStore| {
        screen.frame(vec![], |ui| {
            ThemeConfig::default().apply(ui);
            module.show(ui.ctx(), &ThemeConfig::default(), state, &tx);
        });
        screen.node(tr!(directory.is_file)).is_some()
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while !render(&mut state) {
        assert!(
            std::time::Instant::now() < deadline,
            "missing directory warning"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    select_directory(&mut state, &root.0);
    assert!(!render(&mut state));
    assert_eq!(std::fs::read(&file).unwrap(), b"untouched");
}

#[test]
fn invalid_segment_limits_explain_why_the_value_is_not_saved() {
    let original = state();
    for (old, label) in [
        ("16", tr!(settings.size_limit)),
        ("30", tr!(settings.duration_limit)),
    ] {
        for bad in ["0", "-1", "abc", "", "1.5", "4294967296"] {
            let mut prefs = state();
            let mut screen = crate::modules::test_ui::TestUi::new();
            for replace in [false, true] {
                let events = if replace {
                    vec![screen.replace(old, bad)]
                } else {
                    vec![]
                };
                screen.frame(events, |ui| {
                    ThemeConfig::default().apply(ui);
                    capture_settings(
                        ui,
                        &ThemeConfig::default(),
                        &mut prefs,
                        Path::new("data"),
                        false,
                        &mut CaptureEdits::default(),
                    );
                });
            }
            assert_eq!(prefs.get(), original.get());
            assert!(
                screen
                    .node(&tr!(settings.positive_number, label = label))
                    .is_some(),
                "{label} {bad:?}"
            );
        }
    }
}

#[test]
fn capture_fields_accept_custom_paths_and_only_positive_segment_limits() {
    let mut screen = crate::modules::test_ui::TestUi::new();
    let mut prefs = state();
    let root = crate::core::TestDir::new();
    let mut edits = CaptureEdits::default();
    let old = root.0.join("old");
    select_directory(&mut prefs, &old);
    let mut frame = |prefs: &mut ConfigStore, replace: Option<(&str, &str)>| {
        let events = replace
            .map(|(old, new)| screen.replace(old, new))
            .into_iter()
            .collect();
        screen.frame(events, |ui| {
            ThemeConfig::default().apply(ui);
            assert!(!capture_settings(
                ui,
                &ThemeConfig::default(),
                prefs,
                Path::new("data"),
                false,
                &mut edits
            ));
        });
    };
    frame(&mut prefs, None);
    let path = root.0.join(tr!(sample.path)).to_str().unwrap().to_owned();
    frame(&mut prefs, Some((old.to_str().unwrap(), &path)));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while prefs.get().capture_preferences.directory != path {
        frame(&mut prefs, None);
        assert!(std::time::Instant::now() < deadline);
    }
    frame(&mut prefs, Some(("16", "0")));
    assert_eq!(prefs.get().capture_preferences.segment_size_mib, 16);
    frame(&mut prefs, None);
    frame(&mut prefs, Some(("16", "128")));
    frame(&mut prefs, Some(("30", "60")));
    assert_eq!(
        (
            prefs.get().capture_preferences.segment_size_mib,
            prefs.get().capture_preferences.segment_duration_minutes
        ),
        (128, 60)
    );
}
