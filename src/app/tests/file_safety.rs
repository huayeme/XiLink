use super::*;
use crate::core::config::AppConfig;
use std::path::Path;
use std::time::{Duration, SystemTime};

fn run_connection(root: &TestDir) {
    let logs = root.0.join("logs");
    let (log, subscriber) = RuntimeLog::new(move || {
        fs::create_dir_all(&logs)?;
        Ok(logs.clone())
    });
    tracing::subscriber::with_default(subscriber, || {
        let (tx, rx) = NoticeInbox::new();
        let mut app =
            MyApp::from_config(tx.clone(), rx, config::open_at(root.0.join("xilink.json")));
        let capture = &app.config.get().capture_preferences;
        if capture.readable {
            assert_eq!(Path::new(&capture.directory), root.0.join("data"));
        }
        app.attach_runtime_log(log);
        tracing::info!("test-connection");
        app.terminal
            .run_mock_session(&tx, &app.config.get().capture_preferences, b"test-input");
        app.on_exit(None);
    });
}

#[test]
fn unchanged_settings_and_disabled_logs_leave_no_files() {
    let root = TestDir::new();
    run_connection(&root);
    assert!(root.snapshot().is_empty());
}

#[test]
fn only_enabled_logs_may_be_added_across_restarts() {
    for (runtime, capture) in [(false, false), (true, false), (false, true), (true, true)] {
        let root = TestDir::new();
        let settings = AppConfig {
            runtime_log_enabled: runtime,
            capture_preferences: CapturePreferences {
                readable: capture,
                directory: root.0.join("data").to_str().unwrap().to_owned(),
                ..Default::default()
            },
            ..Default::default()
        };
        fs::write(
            root.0.join("xilink.json"),
            serde_json::to_vec(&settings).unwrap(),
        )
        .unwrap();
        let expired = SystemTime::now() - Duration::from_secs(30 * 86400);
        for name in [
            "logs/xilink_20250403_121212_123_10.log",
            "logs/archive/device.log",
            "data/previous/20250403_121212_123.log",
            "data/previous/20250403_121212_124.log.partial",
            "data/previous/000001-rx.bin",
            "data/notes.txt",
            "unrelated.json",
        ] {
            let path = root.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, name).unwrap();
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(expired)
                .unwrap();
        }

        for _ in 0..2 {
            let before = root.snapshot();
            run_connection(&root);
            let mut added = root.snapshot();
            for (path, state) in before {
                assert_eq!(
                    added.remove(&path),
                    Some(state),
                    "changed or removed {path:?}"
                );
            }
            let mut paths = added.keys();
            if capture {
                let session = paths.next().unwrap();
                assert_eq!(session.parent(), Some(Path::new("data")));
                assert!(root.0.join(session).is_dir());
                let file = paths.next().unwrap();
                assert_eq!(file.parent(), Some(session.as_path()));
                assert_eq!(file.extension().unwrap(), "log");
                assert!(fs::read_to_string(root.0.join(file))
                    .unwrap()
                    .contains(" RX test-input"));
            }
            if runtime {
                let file = paths.next().unwrap();
                assert_eq!(file.parent(), Some(Path::new("logs")));
                assert!(file
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .starts_with("xilink_"));
                assert_eq!(file.extension().unwrap(), "log");
                assert!(fs::read_to_string(root.0.join(file))
                    .unwrap()
                    .contains("test-connection"));
            }
            assert_eq!(
                paths.next(),
                None,
                "unexpected write with runtime={runtime}, capture={capture}"
            );
        }
    }
}
